use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum HashAlgorithm {
    Blake3,
    XxHash64,
    Sha256,
}

impl Default for HashAlgorithm {
    fn default() -> Self {
        Self::Blake3
    }
}

impl HashAlgorithm {
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Blake3 => "BLAKE3",
            Self::XxHash64 => "xxHash64",
            Self::Sha256 => "SHA-256",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ProxyPolicy {
    FlattenToProxy,
    KeepOriginal,
    Skip,
}

impl Default for ProxyPolicy {
    fn default() -> Self {
        Self::FlattenToProxy
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SortOptions {
    #[serde(default = "default_true")]
    pub enable_smart_sort: bool,
    #[serde(default = "default_true")]
    pub split_raw_jpg: bool,
    #[serde(default)]
    pub proxy_policy: ProxyPolicy,
    #[serde(default = "default_true")]
    pub filter_junk_files: bool,
}

impl Default for SortOptions {
    fn default() -> Self {
        Self {
            enable_smart_sort: true,
            split_raw_jpg: true,
            proxy_policy: ProxyPolicy::FlattenToProxy,
            filter_junk_files: true,
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanPreview {
    pub camera_brand: String,
    pub camera_code: String,
    pub detected_hints: Vec<String>,
    pub raw_count: usize,
    pub jpg_count: usize,
    pub video_count: usize,
    pub panorama_groups: usize,
    pub hyperlapse_groups: usize,
    pub proxy_count: usize,
    pub other_count: usize,
    pub filtered_junk_count: usize,
    pub total_files: usize,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferRequest {
    pub source_dir: String,
    pub primary_dest: String,
    #[serde(default)]
    pub backup_dests: Vec<String>,
    #[serde(default)]
    pub algorithm: HashAlgorithm,
    #[serde(default = "default_true")]
    pub relay_mode: bool,
    #[serde(default)]
    pub sort_options: SortOptions,
    #[serde(default = "default_true")]
    pub generate_reports: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
pub enum FileStatus {
    Pending,
    Copying,
    Verifying,
    Verified,
    Skipped,
    Failed,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferProgressEvent {
    pub phase: String,
    pub current_file: String,
    pub current_target: String,
    pub file_size: u64,
    pub completed_bytes: u64,
    pub total_bytes: u64,
    pub speed_mbps: f64,
    pub file_status: FileStatus,
    pub file_hash: Option<String>,
    pub error_message: Option<String>,
    pub completed_files: usize,
    pub total_files: usize,
    pub is_finished: bool,
    pub is_cancelled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MountedVolume {
    pub path: String,
    pub name: String,
    pub camera_brand: Option<String>,
    pub camera_code: Option<String>,
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub is_removable: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferSummary {
    pub total_files: usize,
    pub verified_files: usize,
    pub skipped_files: usize,
    pub failed_files: usize,
    pub total_bytes: u64,
    pub elapsed_secs: f64,
    pub avg_speed_mbps: f64,
    pub cancelled: bool,
    pub camera_brand: String,
    pub report_dirs: Vec<String>,
}
