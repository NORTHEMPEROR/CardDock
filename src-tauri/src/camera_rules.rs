use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use walkdir::WalkDir;

use crate::models::{ProxyPolicy, ScanPreview, SortOptions};

#[derive(Debug, Clone)]
pub struct PlannedFile {
    pub src_rel_path: PathBuf,
    pub dst_rel_path: PathBuf,
    pub dst_rel_display: String,
    pub size: u64,
}

const RAW_EXTS: &[&str] = &["arw", "cr2", "cr3", "dng", "nef", "raf", "orf", "rw2"];
const JPG_EXTS: &[&str] = &["jpg", "jpeg", "heif", "heic"];
const VIDEO_EXTS: &[&str] = &[
    "mp4", "mov", "mxf", "mts", "m2ts", "avi", "mkv", "insv", "r3d", "braw",
];
const PROXY_EXTS: &[&str] = &["lrf", "lrv"];

fn ext_lower(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

fn file_name_lower(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

pub fn is_junk_path(rel_path: &Path) -> bool {
    for comp in rel_path.components() {
        if let Component::Normal(os_str) = comp {
            let s = os_str.to_string_lossy().to_ascii_lowercase();
            if s == "system volume information"
                || s == "$recycle.bin"
                || s == ".spotlight-v100"
                || s == ".trashes"
                || s == ".fseventsd"
                || s == ".temporaryitems"
                || s == "__macosx"
            {
                return true;
            }
        }
    }

    let name = file_name_lower(rel_path);
    if name == ".ds_store"
        || name == "thumbs.db"
        || name == "desktop.ini"
        || name.starts_with("._")
    {
        return true;
    }

    let ext = ext_lower(rel_path);
    ext == "thm"
}

/// Checks whether a relative path belongs to a DJI PANORAMA or HYPERLAPSE sequence folder.
/// Returns `Some(("PANORAMA" | "HYPERLAPSE", group_key, sub_path_from_kind))` if matched.
fn detect_sequence_info(rel_path: &Path) -> Option<(&'static str, String, PathBuf)> {
    let comps: Vec<String> = rel_path
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().to_string()),
            _ => None,
        })
        .collect();

    for (i, comp) in comps.iter().enumerate() {
        let upper = comp.to_ascii_uppercase();
        if upper == "PANORAMA" || upper == "HYPERLAPSE" {
            let kind = if upper == "PANORAMA" {
                "PANORAMA"
            } else {
                "HYPERLAPSE"
            };
            // Group folder is the immediate child directory under PANORAMA / HYPERLAPSE (if present)
            let group_key = if i + 2 < comps.len() {
                format!("{}/{}", kind, comps[i + 1])
            } else {
                kind.to_string()
            };
            let mut sub = PathBuf::new();
            for part in &comps[i..] {
                sub.push(part);
            }
            return Some((kind, group_key, sub));
        }
    }
    None
}

/// Fast directory-structure check to identify camera brand from a mount point or source directory.
pub fn detect_camera_brand(root: &Path) -> (String, String, Vec<String>) {
    let mut hints = Vec::new();
    let mut is_dji = false;
    let mut is_sony = false;
    let mut is_canon = false;
    let mut is_gopro = false;
    let mut is_insta360 = false;

    // 1. Check well-known Sony structure: PRIVATE/M4ROOT/CLIP
    if root.join("PRIVATE").join("M4ROOT").exists()
        || root.join("M4ROOT").join("CLIP").exists()
    {
        is_sony = true;
        hints.push("PRIVATE/M4ROOT".to_string());
    }

    // 2. Inspect DCIM immediate subdirectories
    let dcim = root.join("DCIM");
    let scan_dirs: Vec<PathBuf> = if dcim.is_dir() {
        vec![dcim.clone(), root.to_path_buf()]
    } else {
        vec![root.to_path_buf()]
    };

    for base in &scan_dirs {
        if let Ok(read_dir) = std::fs::read_dir(base) {
            for entry in read_dir.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                let upper = name.to_ascii_uppercase();

                if upper.contains("MSDCF") {
                    is_sony = true;
                    hints.push(format!("DCIM/{name}"));
                } else if upper.contains("CANON") {
                    is_canon = true;
                    hints.push(format!("DCIM/{name}"));
                } else if upper.contains("GOPRO") {
                    is_gopro = true;
                    hints.push(format!("DCIM/{name}"));
                } else if upper.starts_with("CAMERA0") || upper == "CAMERA01" {
                    is_insta360 = true;
                    hints.push(format!("DCIM/{name}"));
                } else if upper.starts_with("DJI_")
                    || upper.ends_with("MEDIA")
                    || upper == "PANORAMA"
                    || upper == "HYPERLAPSE"
                {
                    is_dji = true;
                    hints.push(format!("DCIM/{name}"));
                }
            }
        }
    }

    // 3. Fallback: inspect top-level / shallow file extensions & prefixes (up to 3 levels, max 200 files)
    if !is_dji && !is_sony && !is_canon && !is_gopro && !is_insta360 {
        let mut checked = 0usize;
        for entry in WalkDir::new(root).max_depth(3).follow_links(false).into_iter().flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            checked += 1;
            if checked > 200 {
                break;
            }
            let p = entry.path();
            let ext = ext_lower(p);
            let fname_upper = file_name_lower(p).to_ascii_uppercase();

            if ext == "insv" || ext == "insp" {
                is_insta360 = true;
                hints.push(format!(".{ext}"));
                break;
            } else if ext == "lrf" || fname_upper.starts_with("DJI_") {
                is_dji = true;
                hints.push(if ext == "lrf" { ".LRF".into() } else { "DJI_*".into() });
                break;
            } else if ext == "lrv" || fname_upper.starts_with("GX0") || fname_upper.starts_with("GH0") {
                is_gopro = true;
                hints.push(if ext == "lrv" { ".LRV".into() } else { "GoPro MP4".into() });
                break;
            } else if ext == "arw" {
                is_sony = true;
                hints.push(".ARW".into());
                break;
            } else if ext == "cr2" || ext == "cr3" {
                is_canon = true;
                hints.push(format!(".{}", ext.to_ascii_uppercase()));
                break;
            }
        }
    }

    hints.sort();
    hints.dedup();

    if is_dji {
        ("大疆 DJI".to_string(), "dji".to_string(), hints)
    } else if is_sony {
        ("索尼 Sony".to_string(), "sony".to_string(), hints)
    } else if is_canon {
        ("佳能 Canon".to_string(), "canon".to_string(), hints)
    } else if is_gopro {
        ("GoPro".to_string(), "gopro".to_string(), hints)
    } else if is_insta360 {
        ("Insta360".to_string(), "insta360".to_string(), hints)
    } else {
        ("通用素材目录".to_string(), "generic".to_string(), hints)
    }
}

/// Scans `source_root` and builds both the `ScanPreview` stats and the full `Vec<PlannedFile>`
/// mapping each source file to its sorted destination relative path.
pub fn scan_and_plan(
    source_root: &Path,
    options: &SortOptions,
) -> Result<(ScanPreview, Vec<PlannedFile>), String> {
    if !source_root.exists() || !source_root.is_dir() {
        return Err(format!("源目录不存在或不是文件夹: {}", source_root.display()));
    }

    let (camera_brand, camera_code, detected_hints) = detect_camera_brand(source_root);

    let mut raw_count = 0usize;
    let mut jpg_count = 0usize;
    let mut video_count = 0usize;
    let mut proxy_count = 0usize;
    let mut other_count = 0usize;
    let mut filtered_junk_count = 0usize;
    let mut panorama_set: HashSet<String> = HashSet::new();
    let mut hyperlapse_set: HashSet<String> = HashSet::new();

    let mut planned = Vec::new();
    let mut used_dst_paths: HashMap<String, usize> = HashMap::new();
    let mut total_bytes = 0u64;

    for entry in WalkDir::new(source_root).follow_links(false) {
        let entry = entry.map_err(|e| format!("扫描源目录失败: {e}"))?;
        if !entry.file_type().is_file() {
            continue;
        }

        let rel_path = entry
            .path()
            .strip_prefix(source_root)
            .map_err(|e| format!("计算相对路径失败: {e}"))?
            .to_path_buf();

        // 1. Junk file filter
        if options.filter_junk_files && is_junk_path(&rel_path) {
            filtered_junk_count += 1;
            continue;
        }

        let meta = entry
            .metadata()
            .map_err(|e| format!("读取文件元数据失败: {e}"))?;
        let size = meta.len();
        let ext = ext_lower(&rel_path);

        // 2. Proxy files (.LRF / .LRV)
        if PROXY_EXTS.contains(&ext.as_str()) {
            proxy_count += 1;
            match options.proxy_policy {
                ProxyPolicy::Skip => continue,
                ProxyPolicy::KeepOriginal => {
                    let dst_rel = rel_path.clone();
                    let dst_display = dst_rel.to_string_lossy().replace('\\', "/");
                    total_bytes += size;
                    planned.push(PlannedFile {
                        src_rel_path: rel_path,
                        dst_rel_path: dst_rel,
                        dst_rel_display: dst_display,
                        size,
                    });
                }
                ProxyPolicy::FlattenToProxy => {
                    let base_name = rel_path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| "proxy.lrf".to_string());
                    let mut candidate = PathBuf::from("Proxy").join(&base_name);
                    let mut key = candidate.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
                    if let Some(count) = used_dst_paths.get_mut(&key) {
                        *count += 1;
                        let stem = rel_path
                            .file_stem()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_else(|| "proxy".to_string());
                        candidate = PathBuf::from("Proxy").join(format!("{stem}_{count}.{ext}"));
                        key = candidate.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
                    }
                    used_dst_paths.insert(key, 1);

                    let dst_display = candidate.to_string_lossy().replace('\\', "/");
                    total_bytes += size;
                    planned.push(PlannedFile {
                        src_rel_path: rel_path,
                        dst_rel_path: candidate,
                        dst_rel_display: dst_display,
                        size,
                    });
                }
            }
            continue;
        }

        // 3. DJI PANORAMA & HYPERLAPSE sequence protection (NEVER split into Photos/RAW or Photos/JPG)
        if let Some((kind, group_key, sub_path)) = detect_sequence_info(&rel_path) {
            if kind == "PANORAMA" {
                panorama_set.insert(group_key);
            } else {
                hyperlapse_set.insert(group_key);
            }

            let dst_rel = if options.enable_smart_sort {
                PathBuf::from("Sequences").join(sub_path)
            } else {
                rel_path.clone()
            };
            let dst_display = dst_rel.to_string_lossy().replace('\\', "/");
            total_bytes += size;
            planned.push(PlannedFile {
                src_rel_path: rel_path,
                dst_rel_path: dst_rel,
                dst_rel_display: dst_display,
                size,
            });
            continue;
        }

        // 4. Ordinary RAW / JPG / Video / Other categorization
        let is_raw = RAW_EXTS.contains(&ext.as_str());
        let is_jpg = JPG_EXTS.contains(&ext.as_str());
        let is_video = VIDEO_EXTS.contains(&ext.as_str());

        if is_raw {
            raw_count += 1;
        } else if is_jpg {
            jpg_count += 1;
        } else if is_video {
            video_count += 1;
        } else {
            other_count += 1;
        }

        let dst_rel = if options.enable_smart_sort {
            let file_name = rel_path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "file".to_string());

            if options.split_raw_jpg && is_raw {
                dedup_dst_path(PathBuf::from("Photos").join("RAW").join(&file_name), &mut used_dst_paths)
            } else if options.split_raw_jpg && is_jpg {
                dedup_dst_path(PathBuf::from("Photos").join("JPG").join(&file_name), &mut used_dst_paths)
            } else if is_video {
                dedup_dst_path(PathBuf::from("Videos").join(&file_name), &mut used_dst_paths)
            } else {
                rel_path.clone()
            }
        } else {
            rel_path.clone()
        };

        let dst_display = dst_rel.to_string_lossy().replace('\\', "/");
        total_bytes += size;
        planned.push(PlannedFile {
            src_rel_path: rel_path,
            dst_rel_path: dst_rel,
            dst_rel_display: dst_display,
            size,
        });
    }

    planned.sort_by(|a, b| a.dst_rel_display.cmp(&b.dst_rel_display));

    let preview = ScanPreview {
        camera_brand,
        camera_code,
        detected_hints,
        raw_count,
        jpg_count,
        video_count,
        panorama_groups: panorama_set.len(),
        hyperlapse_groups: hyperlapse_set.len(),
        proxy_count,
        other_count,
        filtered_junk_count,
        total_files: planned.len(),
        total_bytes,
    };

    Ok((preview, planned))
}

fn dedup_dst_path(mut candidate: PathBuf, used: &mut HashMap<String, usize>) -> PathBuf {
    let key = candidate
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    if let Some(count) = used.get_mut(&key) {
        *count += 1;
        let stem = candidate
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "file".to_string());
        let ext = candidate
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        if let Some(parent) = candidate.parent() {
            candidate = parent.join(format!("{stem}_{count}{ext}"));
        }
        let new_key = candidate
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();
        used.insert(new_key, 1);
    } else {
        used.insert(key, 1);
    }
    candidate
}
