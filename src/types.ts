export type HashAlgorithm = "blake3" | "xxhash64" | "sha256";

export type ProxyPolicy = "flattenToProxy" | "keepOriginal" | "skip";

export type FileStatus =
  | "Pending"
  | "Copying"
  | "Verifying"
  | "Verified"
  | "Skipped"
  | "Failed";

export interface SortOptions {
  enableSmartSort: boolean;
  splitRawJpg: boolean;
  proxyPolicy: ProxyPolicy;
  filterJunkFiles: boolean;
}

export interface ScanPreview {
  cameraBrand: string;
  cameraCode: string;
  detectedHints: string[];
  rawCount: number;
  jpgCount: number;
  videoCount: number;
  panoramaGroups: number;
  hyperlapseGroups: number;
  proxyCount: number;
  otherCount: number;
  filteredJunkCount: number;
  totalFiles: number;
  totalBytes: number;
}

export interface TransferRequest {
  sourceDir: string;
  primaryDest: string;
  backupDests: string[];
  algorithm: HashAlgorithm;
  relayMode: boolean;
  sortOptions: SortOptions;
  generateReports: boolean;
}

export interface TransferProgressEvent {
  phase: string;
  currentFile: string;
  currentTarget: string;
  fileSize: number;
  completedBytes: number;
  totalBytes: number;
  speedMbps: number;
  fileStatus: FileStatus;
  fileHash: string | null;
  errorMessage: string | null;
  completedFiles: number;
  totalFiles: number;
  isFinished: boolean;
  isCancelled: boolean;
}

export interface TransferSummary {
  totalFiles: number;
  verifiedFiles: number;
  skippedFiles: number;
  failedFiles: number;
  totalBytes: number;
  elapsedSecs: number;
  avgSpeedMbps: number;
  cancelled: boolean;
  cameraBrand: string;
  reportDirs: string[];
}

export interface MountedVolume {
  path: string;
  name: string;
  cameraBrand: string | null;
  cameraCode: string | null;
  totalBytes: number;
  availableBytes: number;
  isRemovable: boolean;
}

export interface FileRecord {
  key: string;
  file: string;
  target: string;
  size: number;
  status: FileStatus;
  hash: string | null;
  error: string | null;
}
