use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use sysinfo::Disks;
use tauri::{AppHandle, Emitter, Manager};

use crate::camera_rules::detect_camera_brand;
use crate::models::MountedVolume;

pub const MOUNTED_VOLUMES_EVENT: &str = "mounted-volumes-updated";
pub const CAMERA_CARD_DETECTED_EVENT: &str = "camera-card-detected";

fn has_camera_root_marker(path: &Path) -> bool {
    path.join("DCIM").is_dir()
        || path.join("PRIVATE").join("M4ROOT").is_dir()
        || path.join("M4ROOT").is_dir()
}

fn is_system_root(mount_str: &str) -> bool {
    #[cfg(target_os = "windows")]
    {
        let upper = mount_str.to_ascii_uppercase();
        upper.starts_with("C:\\") || upper == "C:"
    }
    #[cfg(target_os = "macos")]
    {
        !mount_str.starts_with("/Volumes/")
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        mount_str == "/" || mount_str.starts_with("/boot") || mount_str.starts_with("/snap")
    }
}

/// Lists mounted removable drives and external camera cards across Windows and macOS.
pub fn scan_removable_volumes() -> Vec<MountedVolume> {
    let disks = Disks::new_with_refreshed_list();
    let mut volumes = Vec::new();
    let mut seen_paths = HashSet::new();

    for disk in disks.list() {
        let mount_path = disk.mount_point();
        let path_str = mount_path.to_string_lossy().to_string();
        if path_str.is_empty() || is_system_root(&path_str) {
            continue;
        }
        if !seen_paths.insert(path_str.clone()) {
            continue;
        }

        let is_removable = disk.is_removable();
        let has_marker = has_camera_root_marker(mount_path);

        // Include all removable drives, plus non-system drives containing camera card folders
        // (many CFexpress / USB-C card readers report as non-removable Fixed disks on Windows).
        if !is_removable && !has_marker {
            continue;
        }

        let (brand, code, _) = detect_camera_brand(mount_path);
        let is_camera = code != "generic" || has_marker;

        let raw_name = disk.name().to_string_lossy().trim().to_string();
        let display_name = if raw_name.is_empty() {
            mount_path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| path_str.clone())
        } else {
            raw_name
        };

        volumes.push(MountedVolume {
            path: path_str,
            name: display_name,
            camera_brand: if is_camera { Some(brand) } else { None },
            camera_code: if is_camera { Some(code) } else { None },
            total_bytes: disk.total_space(),
            available_bytes: disk.available_space(),
            is_removable,
        });
    }

    // Sort camera cards first, then by path
    volumes.sort_by(|a, b| {
        b.camera_brand
            .is_some()
            .cmp(&a.camera_brand.is_some())
            .then_with(|| a.path.cmp(&b.path))
    });

    volumes
}

/// Spawns a lightweight background watcher that detects newly mounted camera cards,
/// emits UI updates, and optionally wakes/focuses the CardDock window.
pub fn start_device_watcher(app: AppHandle, auto_wake: Arc<AtomicBool>) {
    thread::spawn(move || {
        let mut prev_volumes = scan_removable_volumes();
        let mut prev_paths: HashSet<String> = prev_volumes.iter().map(|v| v.path.clone()).collect();

        loop {
            thread::sleep(Duration::from_secs(2));

            let current_volumes = scan_removable_volumes();
            let current_paths: HashSet<String> =
                current_volumes.iter().map(|v| v.path.clone()).collect();

            if current_volumes != prev_volumes {
                let _ = app.emit(MOUNTED_VOLUMES_EVENT, &current_volumes);
            }

            // Detect newly inserted camera cards
            for vol in &current_volumes {
                if !prev_paths.contains(&vol.path) && vol.camera_brand.is_some() {
                    let _ = app.emit(CAMERA_CARD_DETECTED_EVENT, vol);

                    if auto_wake.load(Ordering::Relaxed) {
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.unminimize();
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                }
            }

            prev_volumes = current_volumes;
            prev_paths = current_paths;
        }
    });
}
