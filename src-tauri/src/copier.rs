use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter};

use crate::camera_rules::scan_and_plan;
use crate::hasher::{hash_file_from_disk, StreamingHasher, IO_BUFFER_SIZE};
use crate::models::{
    FileStatus, HashAlgorithm, TransferProgressEvent, TransferRequest, TransferSummary,
};
use crate::reporter::{
    generate_reports_for_target, now_timestamps, ReportFileEntry, TargetReportContext,
};

pub const TRANSFER_PROGRESS_EVENT: &str = "transfer-progress";
const EMIT_INTERVAL: Duration = Duration::from_millis(80);

struct SpeedTracker {
    window_start: Instant,
    window_bytes: u64,
    last_speed_mbps: f64,
}

impl SpeedTracker {
    fn new() -> Self {
        Self {
            window_start: Instant::now(),
            window_bytes: 0,
            last_speed_mbps: 0.0,
        }
    }

    fn record(&mut self, bytes: u64) -> f64 {
        self.window_bytes += bytes;
        let elapsed = self.window_start.elapsed().as_secs_f64();
        if elapsed >= 0.25 {
            let instant_speed = (self.window_bytes as f64 / (1024.0 * 1024.0)) / elapsed;
            if self.last_speed_mbps == 0.0 {
                self.last_speed_mbps = instant_speed;
            } else {
                self.last_speed_mbps = self.last_speed_mbps * 0.65 + instant_speed * 0.35;
            }
            self.window_start = Instant::now();
            self.window_bytes = 0;
        }
        self.last_speed_mbps
    }
}

fn make_temp_path(dst_path: &Path) -> PathBuf {
    let file_name = dst_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    dst_path.with_file_name(format!(".{file_name}.carddock.part"))
}

fn cleanup_temp_file(path: &Path) {
    let _ = fs::remove_file(path);
}

struct ProgressSink {
    app: AppHandle,
    records_by_target: RefCell<HashMap<String, Vec<ReportFileEntry>>>,
}

impl ProgressSink {
    fn new(app: AppHandle) -> Self {
        Self {
            app,
            records_by_target: RefCell::new(HashMap::new()),
        }
    }

    fn into_records(self) -> HashMap<String, Vec<ReportFileEntry>> {
        self.records_by_target.into_inner()
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_progress(
    sink: &ProgressSink,
    phase: &str,
    current_file: &str,
    current_target: &str,
    file_size: u64,
    completed_bytes: u64,
    total_bytes: u64,
    speed_mbps: f64,
    file_status: FileStatus,
    file_hash: Option<String>,
    error_message: Option<String>,
    completed_files: usize,
    total_files: usize,
    is_finished: bool,
    is_cancelled: bool,
) {
    if !is_finished
        && !current_file.is_empty()
        && !current_target.is_empty()
        && matches!(
            file_status,
            FileStatus::Verified | FileStatus::Skipped | FileStatus::Failed
        )
    {
        let (_, utc_now, _) = now_timestamps();
        sink.records_by_target
            .borrow_mut()
            .entry(current_target.to_string())
            .or_default()
            .push(ReportFileEntry {
                rel_path: current_file.to_string(),
                size: file_size,
                status: file_status,
                hash: file_hash.clone(),
                error: error_message.clone(),
                verified_at_utc: utc_now,
            });
    }

    let payload = TransferProgressEvent {
        phase: phase.to_string(),
        current_file: current_file.to_string(),
        current_target: current_target.to_string(),
        file_size,
        completed_bytes,
        total_bytes,
        speed_mbps,
        file_status,
        file_hash,
        error_message,
        completed_files,
        total_files,
        is_finished,
        is_cancelled,
    };
    let _ = sink.app.emit(TRANSFER_PROGRESS_EVENT, payload);
}

enum SingleCopyOutcome {
    Verified(String),
    Skipped(String),
    Cancelled,
}

#[allow(clippy::too_many_arguments)]
fn copy_and_verify_single(
    app: &ProgressSink,
    phase: &str,
    rel_display: &str,
    target_label: &str,
    src_path: &Path,
    dst_path: &Path,
    file_size: u64,
    algorithm: HashAlgorithm,
    known_src_hash: Option<&str>,
    cancel_flag: &AtomicBool,
    completed_bytes: &mut u64,
    total_bytes: u64,
    completed_files: usize,
    total_files: usize,
    speed_tracker: &mut SpeedTracker,
) -> Result<SingleCopyOutcome, String> {
    if cancel_flag.load(Ordering::Relaxed) {
        return Ok(SingleCopyOutcome::Cancelled);
    }

    if let Some(parent) = dst_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("创建目标目录失败 ({}): {e}", parent.display()))?;
    }

    // Resume / Anti-overwrite check
    if let Ok(dst_meta) = fs::metadata(dst_path) {
        if dst_meta.is_file() && dst_meta.len() == file_size {
            emit_progress(
                app,
                phase,
                rel_display,
                target_label,
                file_size,
                *completed_bytes,
                total_bytes,
                speed_tracker.last_speed_mbps,
                FileStatus::Verifying,
                None,
                None,
                completed_files,
                total_files,
                false,
                false,
            );

            let expected_hash = match known_src_hash {
                Some(h) => h.to_string(),
                None => match hash_file_from_disk(src_path, algorithm, cancel_flag, |_| {}) {
                    Ok(Some(h)) => h,
                    Ok(None) => return Ok(SingleCopyOutcome::Cancelled),
                    Err(e) => return Err(format!("读取源文件哈希失败: {e}")),
                },
            };

            let existing_dst_hash =
                match hash_file_from_disk(dst_path, algorithm, cancel_flag, |_| {}) {
                    Ok(Some(h)) => h,
                    Ok(None) => return Ok(SingleCopyOutcome::Cancelled),
                    Err(e) => return Err(format!("校验已有目标文件失败: {e}")),
                };

            if expected_hash == existing_dst_hash {
                *completed_bytes += file_size;
                return Ok(SingleCopyOutcome::Skipped(expected_hash));
            }
        }
    }

    let temp_path = make_temp_path(dst_path);
    cleanup_temp_file(&temp_path);

    emit_progress(
        app,
        phase,
        rel_display,
        target_label,
        file_size,
        *completed_bytes,
        total_bytes,
        speed_tracker.last_speed_mbps,
        FileStatus::Copying,
        None,
        None,
        completed_files,
        total_files,
        false,
        false,
    );

    let src_hash = {
        let mut src_file = File::open(src_path)
            .map_err(|e| format!("打开源文件失败 ({}): {e}", src_path.display()))?;
        let mut dst_file = File::create(&temp_path)
            .map_err(|e| format!("创建目标临时文件失败 ({}): {e}", temp_path.display()))?;

        let mut hasher = if known_src_hash.is_none() {
            Some(StreamingHasher::new(algorithm))
        } else {
            None
        };

        let mut buf = vec![0u8; IO_BUFFER_SIZE];
        let mut last_emit = Instant::now();

        loop {
            if cancel_flag.load(Ordering::Relaxed) {
                drop(dst_file);
                cleanup_temp_file(&temp_path);
                return Ok(SingleCopyOutcome::Cancelled);
            }

            let n = src_file
                .read(&mut buf)
                .map_err(|e| format!("读取源文件失败: {e}"))?;
            if n == 0 {
                break;
            }

            if let Err(e) = dst_file.write_all(&buf[..n]) {
                drop(dst_file);
                cleanup_temp_file(&temp_path);
                return Err(format!("写入目标文件失败: {e}"));
            }

            if let Some(ref mut h) = hasher {
                h.update(&buf[..n]);
            }

            *completed_bytes += n as u64;
            let speed = speed_tracker.record(n as u64);

            if last_emit.elapsed() >= EMIT_INTERVAL {
                emit_progress(
                    app,
                    phase,
                    rel_display,
                    target_label,
                    file_size,
                    *completed_bytes,
                    total_bytes,
                    speed,
                    FileStatus::Copying,
                    None,
                    None,
                    completed_files,
                    total_files,
                    false,
                    false,
                );
                last_emit = Instant::now();
            }
        }

        if let Err(e) = dst_file.flush().and_then(|_| dst_file.sync_all()) {
            drop(dst_file);
            cleanup_temp_file(&temp_path);
            return Err(format!("落盘同步 sync_all 失败: {e}"));
        }

        match hasher {
            Some(h) => h.finalize(),
            None => known_src_hash.unwrap().to_string(),
        }
    };

    // Re-open from target disk and compute full readback hash
    emit_progress(
        app,
        phase,
        rel_display,
        target_label,
        file_size,
        *completed_bytes,
        total_bytes,
        speed_tracker.last_speed_mbps,
        FileStatus::Verifying,
        None,
        None,
        completed_files,
        total_files,
        false,
        false,
    );

    let mut last_verify_emit = Instant::now();
    let dst_hash = match hash_file_from_disk(&temp_path, algorithm, cancel_flag, |chunk_bytes| {
        let speed = speed_tracker.record(chunk_bytes);
        if last_verify_emit.elapsed() >= EMIT_INTERVAL {
            emit_progress(
                app,
                phase,
                rel_display,
                target_label,
                file_size,
                *completed_bytes,
                total_bytes,
                speed,
                FileStatus::Verifying,
                None,
                None,
                completed_files,
                total_files,
                false,
                false,
            );
            last_verify_emit = Instant::now();
        }
    }) {
        Ok(Some(h)) => h,
        Ok(None) => {
            cleanup_temp_file(&temp_path);
            return Ok(SingleCopyOutcome::Cancelled);
        }
        Err(e) => {
            cleanup_temp_file(&temp_path);
            return Err(format!("回读目标文件失败: {e}"));
        }
    };

    if src_hash != dst_hash {
        cleanup_temp_file(&temp_path);
        return Err(format!(
            "回读校验失败 ({})：源哈希 {} != 目标哈希 {}",
            algorithm.display_name(),
            &src_hash[..src_hash.len().min(16)],
            &dst_hash[..dst_hash.len().min(16)]
        ));
    }

    if dst_path.exists() {
        let _ = fs::remove_file(dst_path);
    }
    fs::rename(&temp_path, dst_path).map_err(|e| {
        cleanup_temp_file(&temp_path);
        format!("重命名已校验文件失败: {e}")
    })?;

    Ok(SingleCopyOutcome::Verified(src_hash))
}

pub fn execute_transfer(
    app_handle: AppHandle,
    req: TransferRequest,
    cancel_flag: Arc<AtomicBool>,
) -> Result<TransferSummary, String> {
    let app = ProgressSink::new(app_handle);
    let start_time = Instant::now();
    let (start_local, start_utc, _) = now_timestamps();
    let source_root = PathBuf::from(req.source_dir.trim());
    let primary_root = PathBuf::from(req.primary_dest.trim());

    if req.primary_dest.trim().is_empty() {
        return Err("请先选择主目标路径".to_string());
    }

    let backup_roots: Vec<PathBuf> = req
        .backup_dests
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p != &primary_root)
        .collect();

    let (preview, entries) = scan_and_plan(&source_root, &req.sort_options)?;
    if entries.is_empty() {
        return Err("按当前分拣与过滤规则，源目录中未找到可拷贝文件".to_string());
    }

    let source_total_bytes: u64 = entries.iter().map(|e| e.size).sum();
    let total_targets = 1 + backup_roots.len();
    let total_file_ops = entries.len() * total_targets;
    let total_bytes = source_total_bytes * (total_targets as u64);

    let mut completed_bytes: u64 = 0;
    let mut completed_files: usize = 0;
    let mut verified_files: usize = 0;
    let mut skipped_files: usize = 0;
    let mut failed_files: usize = 0;
    let mut speed_tracker = SpeedTracker::new();

    // Keyed by dst_rel_path so Stage 2 relays directly from primary_root/dst_rel_path
    let mut verified_hashes: HashMap<PathBuf, String> = HashMap::with_capacity(entries.len());

    if req.relay_mode || backup_roots.is_empty() {
        let primary_label = primary_root.to_string_lossy().to_string();
        let stage1_phase = if backup_roots.is_empty() {
            format!("单盘归仓 · {} ({})", preview.camera_brand, req.algorithm.display_name())
        } else {
            format!("阶段 1/2 · 主盘归仓 ({})", req.algorithm.display_name())
        };

        for entry in &entries {
            if cancel_flag.load(Ordering::Relaxed) {
                break;
            }

            let src_path = source_root.join(&entry.src_rel_path);
            let dst_path = primary_root.join(&entry.dst_rel_path);

            match copy_and_verify_single(
                &app,
                &stage1_phase,
                &entry.dst_rel_display,
                &primary_label,
                &src_path,
                &dst_path,
                entry.size,
                req.algorithm,
                None,
                &cancel_flag,
                &mut completed_bytes,
                total_bytes,
                completed_files,
                total_file_ops,
                &mut speed_tracker,
            ) {
                Ok(SingleCopyOutcome::Verified(hash)) => {
                    verified_files += 1;
                    completed_files += 1;
                    verified_hashes.insert(entry.dst_rel_path.clone(), hash.clone());
                    emit_progress(
                        &app,
                        &stage1_phase,
                        &entry.dst_rel_display,
                        &primary_label,
                        entry.size,
                        completed_bytes,
                        total_bytes,
                        speed_tracker.last_speed_mbps,
                        FileStatus::Verified,
                        Some(hash),
                        None,
                        completed_files,
                        total_file_ops,
                        false,
                        false,
                    );
                }
                Ok(SingleCopyOutcome::Skipped(hash)) => {
                    skipped_files += 1;
                    completed_files += 1;
                    verified_hashes.insert(entry.dst_rel_path.clone(), hash.clone());
                    emit_progress(
                        &app,
                        &stage1_phase,
                        &entry.dst_rel_display,
                        &primary_label,
                        entry.size,
                        completed_bytes,
                        total_bytes,
                        speed_tracker.last_speed_mbps,
                        FileStatus::Skipped,
                        Some(hash),
                        None,
                        completed_files,
                        total_file_ops,
                        false,
                        false,
                    );
                }
                Ok(SingleCopyOutcome::Cancelled) => break,
                Err(err_msg) => {
                    failed_files += 1;
                    completed_files += 1;
                    emit_progress(
                        &app,
                        &stage1_phase,
                        &entry.dst_rel_display,
                        &primary_label,
                        entry.size,
                        completed_bytes,
                        total_bytes,
                        speed_tracker.last_speed_mbps,
                        FileStatus::Failed,
                        None,
                        Some(err_msg),
                        completed_files,
                        total_file_ops,
                        false,
                        false,
                    );
                }
            }
        }

        // Stage 2: Relay from primary SSD to backup targets
        for (idx, backup_root) in backup_roots.iter().enumerate() {
            if cancel_flag.load(Ordering::Relaxed) {
                break;
            }

            let backup_label = backup_root.to_string_lossy().to_string();
            let stage2_phase = format!(
                "阶段 2/2 · 主盘接力分发 {}/{} ({})",
                idx + 1,
                backup_roots.len(),
                req.algorithm.display_name()
            );

            for entry in &entries {
                if cancel_flag.load(Ordering::Relaxed) {
                    break;
                }

                let Some(known_hash) = verified_hashes.get(&entry.dst_rel_path) else {
                    failed_files += 1;
                    completed_files += 1;
                    emit_progress(
                        &app,
                        &stage2_phase,
                        &entry.dst_rel_display,
                        &backup_label,
                        entry.size,
                        completed_bytes,
                        total_bytes,
                        speed_tracker.last_speed_mbps,
                        FileStatus::Failed,
                        None,
                        Some("主盘校验未通过，跳过接力分发".to_string()),
                        completed_files,
                        total_file_ops,
                        false,
                        false,
                    );
                    continue;
                };

                let relay_src = primary_root.join(&entry.dst_rel_path);
                let backup_dst = backup_root.join(&entry.dst_rel_path);

                match copy_and_verify_single(
                    &app,
                    &stage2_phase,
                    &entry.dst_rel_display,
                    &backup_label,
                    &relay_src,
                    &backup_dst,
                    entry.size,
                    req.algorithm,
                    Some(known_hash.as_str()),
                    &cancel_flag,
                    &mut completed_bytes,
                    total_bytes,
                    completed_files,
                    total_file_ops,
                    &mut speed_tracker,
                ) {
                    Ok(SingleCopyOutcome::Verified(hash)) => {
                        verified_files += 1;
                        completed_files += 1;
                        emit_progress(
                            &app,
                            &stage2_phase,
                            &entry.dst_rel_display,
                            &backup_label,
                            entry.size,
                            completed_bytes,
                            total_bytes,
                            speed_tracker.last_speed_mbps,
                            FileStatus::Verified,
                            Some(hash),
                            None,
                            completed_files,
                            total_file_ops,
                            false,
                            false,
                        );
                    }
                    Ok(SingleCopyOutcome::Skipped(hash)) => {
                        skipped_files += 1;
                        completed_files += 1;
                        emit_progress(
                            &app,
                            &stage2_phase,
                            &entry.dst_rel_display,
                            &backup_label,
                            entry.size,
                            completed_bytes,
                            total_bytes,
                            speed_tracker.last_speed_mbps,
                            FileStatus::Skipped,
                            Some(hash),
                            None,
                            completed_files,
                            total_file_ops,
                            false,
                            false,
                        );
                    }
                    Ok(SingleCopyOutcome::Cancelled) => break,
                    Err(err_msg) => {
                        failed_files += 1;
                        completed_files += 1;
                        emit_progress(
                            &app,
                            &stage2_phase,
                            &entry.dst_rel_display,
                            &backup_label,
                            entry.size,
                            completed_bytes,
                            total_bytes,
                            speed_tracker.last_speed_mbps,
                            FileStatus::Failed,
                            None,
                            Some(err_msg),
                            completed_files,
                            total_file_ops,
                            false,
                            false,
                        );
                    }
                }
            }
        }
    } else {
        // Direct multi-target fan-out mode
        let mut all_targets = Vec::with_capacity(total_targets);
        all_targets.push(primary_root.clone());
        all_targets.extend(backup_roots.clone());

        let phase = format!(
            "直连多目标同步 ({} 个目标 · {})",
            all_targets.len(),
            req.algorithm.display_name()
        );

        for entry in &entries {
            if cancel_flag.load(Ordering::Relaxed) {
                break;
            }

            let src_path = source_root.join(&entry.src_rel_path);
            let mut active_targets: Vec<(PathBuf, PathBuf, String)> = Vec::new();
            let mut cached_src_hash: Option<String> = None;

            for target_root in &all_targets {
                let dst_path = target_root.join(&entry.dst_rel_path);
                let target_label = target_root.to_string_lossy().to_string();

                if let Some(parent) = dst_path.parent() {
                    if let Err(e) = fs::create_dir_all(parent) {
                        failed_files += 1;
                        completed_files += 1;
                        emit_progress(
                            &app,
                            &phase,
                            &entry.dst_rel_display,
                            &target_label,
                            entry.size,
                            completed_bytes,
                            total_bytes,
                            speed_tracker.last_speed_mbps,
                            FileStatus::Failed,
                            None,
                            Some(format!("创建目录失败: {e}")),
                            completed_files,
                            total_file_ops,
                            false,
                            false,
                        );
                        continue;
                    }
                }

                let mut skipped = false;
                if let Ok(meta) = fs::metadata(&dst_path) {
                    if meta.is_file() && meta.len() == entry.size {
                        if cached_src_hash.is_none() {
                            match hash_file_from_disk(&src_path, req.algorithm, &cancel_flag, |_| {}) {
                                Ok(Some(h)) => cached_src_hash = Some(h),
                                Ok(None) => break,
                                Err(_) => {}
                            }
                        }
                        if let Some(ref expected) = cached_src_hash {
                            if let Ok(Some(dst_h)) =
                                hash_file_from_disk(&dst_path, req.algorithm, &cancel_flag, |_| {})
                            {
                                if &dst_h == expected {
                                    completed_bytes += entry.size;
                                    skipped_files += 1;
                                    completed_files += 1;
                                    emit_progress(
                                        &app,
                                        &phase,
                                        &entry.dst_rel_display,
                                        &target_label,
                                        entry.size,
                                        completed_bytes,
                                        total_bytes,
                                        speed_tracker.last_speed_mbps,
                                        FileStatus::Skipped,
                                        Some(dst_h),
                                        None,
                                        completed_files,
                                        total_file_ops,
                                        false,
                                        false,
                                    );
                                    skipped = true;
                                }
                            }
                        }
                    }
                }

                if !skipped {
                    let temp_path = make_temp_path(&dst_path);
                    cleanup_temp_file(&temp_path);
                    active_targets.push((dst_path, temp_path, target_label));
                }
            }

            if cancel_flag.load(Ordering::Relaxed) || active_targets.is_empty() {
                continue;
            }

            let mut src_file = match File::open(&src_path) {
                Ok(f) => f,
                Err(e) => {
                    for (_, _, label) in &active_targets {
                        failed_files += 1;
                        completed_files += 1;
                        emit_progress(
                            &app,
                            &phase,
                            &entry.dst_rel_display,
                            label,
                            entry.size,
                            completed_bytes,
                            total_bytes,
                            speed_tracker.last_speed_mbps,
                            FileStatus::Failed,
                            None,
                            Some(format!("打开源文件失败: {e}")),
                            completed_files,
                            total_file_ops,
                            false,
                            false,
                        );
                    }
                    continue;
                }
            };

            let mut writers: Vec<(PathBuf, PathBuf, String, File)> = Vec::new();
            for (dst_path, temp_path, label) in active_targets {
                match File::create(&temp_path) {
                    Ok(f) => writers.push((dst_path, temp_path, label, f)),
                    Err(e) => {
                        failed_files += 1;
                        completed_files += 1;
                        emit_progress(
                            &app,
                            &phase,
                            &entry.dst_rel_display,
                            &label,
                            entry.size,
                            completed_bytes,
                            total_bytes,
                            speed_tracker.last_speed_mbps,
                            FileStatus::Failed,
                            None,
                            Some(format!("创建目标文件失败: {e}")),
                            completed_files,
                            total_file_ops,
                            false,
                            false,
                        );
                    }
                }
            }

            if writers.is_empty() {
                continue;
            }

            let mut hasher = StreamingHasher::new(req.algorithm);
            let mut buf = vec![0u8; IO_BUFFER_SIZE];
            let mut last_emit = Instant::now();
            let mut read_err: Option<io::Error> = None;

            loop {
                if cancel_flag.load(Ordering::Relaxed) {
                    break;
                }

                let n = match src_file.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) => {
                        read_err = Some(e);
                        break;
                    }
                };

                hasher.update(&buf[..n]);

                let mut i = 0;
                while i < writers.len() {
                    if let Err(e) = writers[i].3.write_all(&buf[..n]) {
                        let (_, temp_path, label, _) = writers.remove(i);
                        cleanup_temp_file(&temp_path);
                        failed_files += 1;
                        completed_files += 1;
                        emit_progress(
                            &app,
                            &phase,
                            &entry.dst_rel_display,
                            &label,
                            entry.size,
                            completed_bytes,
                            total_bytes,
                            speed_tracker.last_speed_mbps,
                            FileStatus::Failed,
                            None,
                            Some(format!("写入失败: {e}")),
                            completed_files,
                            total_file_ops,
                            false,
                            false,
                        );
                    } else {
                        completed_bytes += n as u64;
                        speed_tracker.record(n as u64);
                        i += 1;
                    }
                }

                if writers.is_empty() {
                    break;
                }

                if last_emit.elapsed() >= EMIT_INTERVAL {
                    let combined_label = writers
                        .iter()
                        .map(|w| w.2.as_str())
                        .collect::<Vec<_>>()
                        .join(" + ");
                    emit_progress(
                        &app,
                        &phase,
                        &entry.dst_rel_display,
                        &combined_label,
                        entry.size,
                        completed_bytes,
                        total_bytes,
                        speed_tracker.last_speed_mbps,
                        FileStatus::Copying,
                        None,
                        None,
                        completed_files,
                        total_file_ops,
                        false,
                        false,
                    );
                    last_emit = Instant::now();
                }
            }

            if cancel_flag.load(Ordering::Relaxed) || read_err.is_some() {
                for (_, temp_path, label, file) in writers {
                    drop(file);
                    cleanup_temp_file(&temp_path);
                    if let Some(ref e) = read_err {
                        failed_files += 1;
                        completed_files += 1;
                        emit_progress(
                            &app,
                            &phase,
                            &entry.dst_rel_display,
                            &label,
                            entry.size,
                            completed_bytes,
                            total_bytes,
                            speed_tracker.last_speed_mbps,
                            FileStatus::Failed,
                            None,
                            Some(format!("读取源文件失败: {e}")),
                            completed_files,
                            total_file_ops,
                            false,
                            false,
                        );
                    }
                }
                if cancel_flag.load(Ordering::Relaxed) {
                    break;
                }
                continue;
            }

            let src_hash = hasher.finalize();

            for (dst_path, temp_path, label, mut file) in writers {
                if cancel_flag.load(Ordering::Relaxed) {
                    drop(file);
                    cleanup_temp_file(&temp_path);
                    break;
                }

                if let Err(e) = file.flush().and_then(|_| file.sync_all()) {
                    drop(file);
                    cleanup_temp_file(&temp_path);
                    failed_files += 1;
                    completed_files += 1;
                    emit_progress(
                        &app,
                        &phase,
                        &entry.dst_rel_display,
                        &label,
                        entry.size,
                        completed_bytes,
                        total_bytes,
                        speed_tracker.last_speed_mbps,
                        FileStatus::Failed,
                        None,
                        Some(format!("落盘 sync_all 失败: {e}")),
                        completed_files,
                        total_file_ops,
                        false,
                        false,
                    );
                    continue;
                }
                drop(file);

                emit_progress(
                    &app,
                    &phase,
                    &entry.dst_rel_display,
                    &label,
                    entry.size,
                    completed_bytes,
                    total_bytes,
                    speed_tracker.last_speed_mbps,
                    FileStatus::Verifying,
                    None,
                    None,
                    completed_files,
                    total_file_ops,
                    false,
                    false,
                );

                match hash_file_from_disk(&temp_path, req.algorithm, &cancel_flag, |_| {}) {
                    Ok(Some(dst_hash)) if dst_hash == src_hash => {
                        if dst_path.exists() {
                            let _ = fs::remove_file(&dst_path);
                        }
                        if let Err(e) = fs::rename(&temp_path, &dst_path) {
                            cleanup_temp_file(&temp_path);
                            failed_files += 1;
                            completed_files += 1;
                            emit_progress(
                                &app,
                                &phase,
                                &entry.dst_rel_display,
                                &label,
                                entry.size,
                                completed_bytes,
                                total_bytes,
                                speed_tracker.last_speed_mbps,
                                FileStatus::Failed,
                                None,
                                Some(format!("重命名失败: {e}")),
                                completed_files,
                                total_file_ops,
                                false,
                                false,
                            );
                        } else {
                            verified_files += 1;
                            completed_files += 1;
                            emit_progress(
                                &app,
                                &phase,
                                &entry.dst_rel_display,
                                &label,
                                entry.size,
                                completed_bytes,
                                total_bytes,
                                speed_tracker.last_speed_mbps,
                                FileStatus::Verified,
                                Some(src_hash.clone()),
                                None,
                                completed_files,
                                total_file_ops,
                                false,
                                false,
                            );
                        }
                    }
                    Ok(Some(dst_hash)) => {
                        cleanup_temp_file(&temp_path);
                        failed_files += 1;
                        completed_files += 1;
                        emit_progress(
                            &app,
                            &phase,
                            &entry.dst_rel_display,
                            &label,
                            entry.size,
                            completed_bytes,
                            total_bytes,
                            speed_tracker.last_speed_mbps,
                            FileStatus::Failed,
                            None,
                            Some(format!(
                                "回读校验失败：源 {} != 目标 {}",
                                &src_hash[..src_hash.len().min(16)],
                                &dst_hash[..dst_hash.len().min(16)]
                            )),
                            completed_files,
                            total_file_ops,
                            false,
                            false,
                        );
                    }
                    Ok(None) => {
                        cleanup_temp_file(&temp_path);
                        break;
                    }
                    Err(e) => {
                        cleanup_temp_file(&temp_path);
                        failed_files += 1;
                        completed_files += 1;
                        emit_progress(
                            &app,
                            &phase,
                            &entry.dst_rel_display,
                            &label,
                            entry.size,
                            completed_bytes,
                            total_bytes,
                            speed_tracker.last_speed_mbps,
                            FileStatus::Failed,
                            None,
                            Some(format!("回读失败: {e}")),
                            completed_files,
                            total_file_ops,
                            false,
                            false,
                        );
                    }
                }
            }
        }
    }

    let cancelled = cancel_flag.load(Ordering::Relaxed);
    let elapsed_secs = start_time.elapsed().as_secs_f64().max(0.001);
    let avg_speed_mbps = (completed_bytes as f64 / (1024.0 * 1024.0)) / elapsed_secs;
    let (finish_local, finish_utc, ts_slug) = now_timestamps();

    emit_progress(
        &app,
        if cancelled { "任务已取消" } else { "归仓完成" },
        "",
        "",
        0,
        completed_bytes,
        total_bytes,
        avg_speed_mbps,
        if cancelled {
            FileStatus::Failed
        } else {
            FileStatus::Verified
        },
        None,
        None,
        completed_files,
        total_file_ops,
        true,
        cancelled,
    );

    let records_by_target = app.into_records();
    let mut report_dirs = Vec::new();
    if req.generate_reports && !cancelled {
        let mut target_roots = Vec::with_capacity(total_targets);
        target_roots.push(primary_root);
        target_roots.extend(backup_roots);

        for target_root in target_roots {
            let target_label = target_root.to_string_lossy().to_string();
            let files = records_by_target
                .get(&target_label)
                .cloned()
                .unwrap_or_default();
            let ctx = TargetReportContext {
                camera_brand: preview.camera_brand.clone(),
                source_dir: source_root.to_string_lossy().to_string(),
                target_dir: target_label,
                algorithm: req.algorithm,
                start_time_local: start_local.clone(),
                finish_time_local: finish_local.clone(),
                start_time_utc: start_utc.clone(),
                finish_time_utc: finish_utc.clone(),
                elapsed_secs,
                avg_speed_mbps,
                files,
            };
            if let Ok(dir) = generate_reports_for_target(&target_root, &ctx, &ts_slug) {
                report_dirs.push(dir.to_string_lossy().to_string());
            }
        }
    }

    Ok(TransferSummary {
        total_files: total_file_ops,
        verified_files,
        skipped_files,
        failed_files,
        total_bytes: completed_bytes,
        elapsed_secs,
        avg_speed_mbps,
        cancelled,
        camera_brand: preview.camera_brand,
        report_dirs,
    })
}
