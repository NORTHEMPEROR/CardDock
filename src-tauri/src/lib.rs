mod camera_rules;
mod copier;
mod device_watcher;
mod hasher;
mod models;
mod reporter;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tauri::{AppHandle, State};

use crate::models::{MountedVolume, ScanPreview, SortOptions, TransferRequest, TransferSummary};

pub struct TransferControl {
    pub is_running: Arc<AtomicBool>,
    pub cancel_flag: Arc<AtomicBool>,
    pub auto_wake: Arc<AtomicBool>,
}

impl Default for TransferControl {
    fn default() -> Self {
        Self {
            is_running: Arc::new(AtomicBool::new(false)),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            auto_wake: Arc::new(AtomicBool::new(true)),
        }
    }
}

#[tauri::command]
async fn scan_source(
    source_dir: String,
    sort_options: SortOptions,
) -> Result<ScanPreview, String> {
    tokio::task::spawn_blocking(move || {
        let root = PathBuf::from(source_dir.trim());
        let (preview, _) = camera_rules::scan_and_plan(&root, &sort_options)?;
        Ok(preview)
    })
    .await
    .map_err(|e| format!("扫描线程异常: {e}"))?
}

#[tauri::command]
async fn list_removable_volumes() -> Result<Vec<MountedVolume>, String> {
    tokio::task::spawn_blocking(device_watcher::scan_removable_volumes)
        .await
        .map_err(|e| format!("读取存储卷失败: {e}"))
}

#[tauri::command]
fn set_auto_wake(state: State<'_, TransferControl>, enabled: bool) {
    state.auto_wake.store(enabled, Ordering::SeqCst);
}

#[tauri::command]
fn open_folder(path: String) -> Result<(), String> {
    let target = PathBuf::from(path.trim());
    if !target.exists() {
        return Err(format!("目录不存在: {}", target.display()));
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(&target)
            .spawn()
            .map_err(|e| format!("无法打开资源管理器: {e}"))?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&target)
            .spawn()
            .map_err(|e| format!("无法打开 Finder: {e}"))?;
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&target)
            .spawn()
            .map_err(|e| format!("无法打开目录: {e}"))?;
    }
    Ok(())
}

#[tauri::command]
async fn start_transfer(
    app: AppHandle,
    state: State<'_, TransferControl>,
    request: TransferRequest,
) -> Result<TransferSummary, String> {
    if state
        .is_running
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("当前已有正在运行的拷贝任务，请等待完成或先取消".to_string());
    }

    state.cancel_flag.store(false, Ordering::SeqCst);
    let cancel_flag = Arc::clone(&state.cancel_flag);
    let is_running = Arc::clone(&state.is_running);

    let result = tokio::task::spawn_blocking(move || {
        let res = copier::execute_transfer(app, request, cancel_flag);
        is_running.store(false, Ordering::SeqCst);
        res
    })
    .await
    .map_err(|e| format!("后台拷贝线程异常退出: {e}"))?;

    result
}

#[tauri::command]
fn cancel_transfer(state: State<'_, TransferControl>) -> bool {
    if state.is_running.load(Ordering::SeqCst) {
        state.cancel_flag.store(true, Ordering::SeqCst);
        true
    } else {
        false
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let control = TransferControl::default();
    let auto_wake_for_watcher = Arc::clone(&control.auto_wake);

    tauri::Builder::default()
        .manage(control)
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            device_watcher::start_device_watcher(app.handle().clone(), auto_wake_for_watcher);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            scan_source,
            list_removable_volumes,
            set_auto_wake,
            open_folder,
            start_transfer,
            cancel_transfer
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
