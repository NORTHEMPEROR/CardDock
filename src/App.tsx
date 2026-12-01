import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import {
  ArrowRightLeft,
  Camera,
  CheckCircle2,
  FileText,
  Film,
  FolderOpen,
  HardDrive,
  Image,
  Layers,
  Loader2,
  Play,
  Plus,
  RefreshCw,
  ShieldCheck,
  SkipForward,
  Sparkles,
  Square,
  Trash2,
  Usb,
  XCircle,
  Zap,
} from "lucide-react";
import type {
  FileRecord,
  FileStatus,
  HashAlgorithm,
  MountedVolume,
  ProxyPolicy,
  ScanPreview,
  SortOptions,
  TransferProgressEvent,
  TransferRequest,
  TransferSummary,
} from "./types";

function formatBytes(bytes: number): string {
  if (bytes === 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const idx = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const value = bytes / Math.pow(1024, idx);
  return `${value.toFixed(idx >= 2 ? 2 : 0)} ${units[idx]}`;
}

function StatusBadge({ status }: { status: FileStatus }) {
  switch (status) {
    case "Verified":
      return (
        <span className="inline-flex items-center gap-1 rounded-full bg-emerald-500/15 px-2.5 py-0.5 text-xs font-medium text-emerald-400 border border-emerald-500/30">
          <CheckCircle2 className="h-3.5 w-3.5" />
          Verified
        </span>
      );
    case "Skipped":
      return (
        <span className="inline-flex items-center gap-1 rounded-full bg-zinc-700/50 px-2.5 py-0.5 text-xs font-medium text-zinc-300 border border-zinc-600/50">
          <SkipForward className="h-3.5 w-3.5" />
          已跳过
        </span>
      );
    case "Verifying":
      return (
        <span className="inline-flex items-center gap-1 rounded-full bg-sky-500/15 px-2.5 py-0.5 text-xs font-medium text-sky-400 border border-sky-500/30">
          <Loader2 className="h-3.5 w-3.5 animate-spin" />
          回读校验中
        </span>
      );
    case "Copying":
      return (
        <span className="inline-flex items-center gap-1 rounded-full bg-amber-500/15 px-2.5 py-0.5 text-xs font-medium text-amber-400 border border-amber-500/30">
          <Loader2 className="h-3.5 w-3.5 animate-spin" />
          流式写入中
        </span>
      );
    case "Failed":
      return (
        <span className="inline-flex items-center gap-1 rounded-full bg-rose-500/15 px-2.5 py-0.5 text-xs font-medium text-rose-400 border border-rose-500/30">
          <XCircle className="h-3.5 w-3.5" />
          校验失败
        </span>
      );
    default:
      return (
        <span className="inline-flex items-center gap-1 rounded-full bg-zinc-800 px-2.5 py-0.5 text-xs font-medium text-zinc-400">
          等待中
        </span>
      );
  }
}

export default function App() {
  const [sourceDir, setSourceDir] = useState("");
  const [primaryDest, setPrimaryDest] = useState("");
  const [backupDests, setBackupDests] = useState<string[]>([""]);
  const [algorithm, setAlgorithm] = useState<HashAlgorithm>("blake3");
  const [relayMode, setRelayMode] = useState(true);
  const [generateReports, setGenerateReports] = useState(true);
  const [sortOptions, setSortOptions] = useState<SortOptions>({
    enableSmartSort: true,
    splitRawJpg: true,
    proxyPolicy: "flattenToProxy",
    filterJunkFiles: true,
  });

  const [scanPreview, setScanPreview] = useState<ScanPreview | null>(null);
  const [isScanning, setIsScanning] = useState(false);
  const [scanError, setScanError] = useState<string | null>(null);

  const [autoWake, setAutoWake] = useState(true);
  const [mountedVolumes, setMountedVolumes] = useState<MountedVolume[]>([]);
  const [cardNotice, setCardNotice] = useState<string | null>(null);

  const [isRunning, setIsRunning] = useState(false);
  const isRunningRef = useRef(false);
  useEffect(() => {
    isRunningRef.current = isRunning;
  }, [isRunning]);
  const [phase, setPhase] = useState("待命 · 请选择源目录与目标磁盘");
  const [currentFile, setCurrentFile] = useState("");
  const [completedBytes, setCompletedBytes] = useState(0);
  const [totalBytes, setTotalBytes] = useState(0);
  const [speedMbps, setSpeedMbps] = useState(0);
  const [completedFiles, setCompletedFiles] = useState(0);
  const [totalFiles, setTotalFiles] = useState(0);
  const [errorBanner, setErrorBanner] = useState<string | null>(null);
  const [summary, setSummary] = useState<TransferSummary | null>(null);
  const [records, setRecords] = useState<FileRecord[]>([]);

  const recordsMapRef = useRef<Map<string, FileRecord>>(new Map());

  useEffect(() => {
    const unlistenPromise = listen<TransferProgressEvent>("transfer-progress", (event) => {
      const p = event.payload;
      setPhase(p.phase);
      setCurrentFile(p.currentFile);
      setCompletedBytes(p.completedBytes);
      setTotalBytes(p.totalBytes);
      setSpeedMbps(p.speedMbps);
      setCompletedFiles(p.completedFiles);
      setTotalFiles(p.totalFiles);

      if (p.currentFile && p.currentTarget) {
        const key = `${p.currentTarget}::${p.currentFile}`;
        recordsMapRef.current.set(key, {
          key,
          file: p.currentFile,
          target: p.currentTarget,
          size: p.fileSize,
          status: p.fileStatus,
          hash: p.fileHash,
          error: p.errorMessage,
        });
        setRecords(Array.from(recordsMapRef.current.values()).reverse());
      }

      if (p.isFinished) {
        setIsRunning(false);
      }
    });

    return () => {
      unlistenPromise.then((unlisten) => unlisten());
    };
  }, []);

  // Load initial removable volumes & listen for plug-in events (Phase 3)
  async function refreshVolumes() {
    try {
      const vols = await invoke<MountedVolume[]>("list_removable_volumes");
      setMountedVolumes(vols);
    } catch {
      // ignore if outside Tauri
    }
  }

  useEffect(() => {
    refreshVolumes();

    const unlistenVols = listen<MountedVolume[]>("mounted-volumes-updated", (event) => {
      setMountedVolumes(event.payload);
    });

    const unlistenCard = listen<MountedVolume>("camera-card-detected", (event) => {
      const card = event.payload;
      const brandLabel = card.cameraBrand ?? "存储卡";
      setCardNotice(`检测到新接入的 ${brandLabel}（${card.name} · ${card.path}），已自动载入源路径`);
      if (!isRunningRef.current) {
        setSourceDir(card.path);
      }
    });

    return () => {
      unlistenVols.then((u) => u());
      unlistenCard.then((u) => u());
    };
  }, []);

  async function toggleAutoWake(enabled: boolean) {
    setAutoWake(enabled);
    try {
      await invoke("set_auto_wake", { enabled });
    } catch {
      // ignore
    }
  }

  // Auto-scan source directory whenever sourceDir or sortOptions change
  useEffect(() => {
    const trimmed = sourceDir.trim();
    if (!trimmed) {
      setScanPreview(null);
      setScanError(null);
      return;
    }

    let cancelled = false;
    const timer = setTimeout(async () => {
      setIsScanning(true);
      setScanError(null);
      try {
        const result = await invoke<ScanPreview>("scan_source", {
          sourceDir: trimmed,
          sortOptions,
        });
        if (!cancelled) {
          setScanPreview(result);
        }
      } catch (err) {
        if (!cancelled) {
          setScanPreview(null);
          setScanError(String(err));
        }
      } finally {
        if (!cancelled) {
          setIsScanning(false);
        }
      }
    }, 250);

    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [sourceDir, sortOptions]);

  const progressPct = useMemo(() => {
    if (totalBytes <= 0) return 0;
    return Math.min(100, (completedBytes / totalBytes) * 100);
  }, [completedBytes, totalBytes]);

  const progressSubtitle = useMemo(() => {
    if (currentFile) {
      return `当前文件: ${currentFile}`;
    }
    if (summary) {
      if (summary.cancelled) {
        return `任务已安全中止 · 已校验 ${summary.verifiedFiles} 个，跳过 ${summary.skippedFiles} 个，耗时 ${summary.elapsedSecs.toFixed(1)}s`;
      }
      return `${summary.cameraBrand} · 共处理 ${summary.totalFiles} 项（通过 ${summary.verifiedFiles} / 跳过 ${summary.skippedFiles} / 失败 ${summary.failedFiles}），平均速率 ${summary.avgSpeedMbps.toFixed(1)} MB/s`;
    }
    if (isRunning) {
      return "正在准备拷贝与校验队列...";
    }
    return "等待任务启动 · 选择源目录后将自动识别相机与素材";
  }, [currentFile, summary, isRunning]);

  async function pickDirectory(title: string): Promise<string | null> {
    try {
      const selected = await open({
        directory: true,
        multiple: false,
        title,
      });
      if (typeof selected === "string") {
        return selected;
      }
      return null;
    } catch (err) {
      setErrorBanner(`无法打开文件夹选择器: ${String(err)}`);
      return null;
    }
  }

  async function handleStart() {
    setErrorBanner(null);
    setSummary(null);

    if (!sourceDir.trim() || !primaryDest.trim()) {
      setErrorBanner("请先选择「源存储卡目录」和「主目标路径」。");
      return;
    }

    recordsMapRef.current.clear();
    setRecords([]);
    setCompletedBytes(0);
    setTotalBytes(0);
    setSpeedMbps(0);
    setCompletedFiles(0);
    setTotalFiles(0);
    setIsRunning(true);
    setPhase("正在扫描源目录并规划分拣路径...");

    const request: TransferRequest = {
      sourceDir: sourceDir.trim(),
      primaryDest: primaryDest.trim(),
      backupDests: backupDests.map((d) => d.trim()).filter(Boolean),
      algorithm,
      relayMode,
      sortOptions,
      generateReports,
    };

    try {
      const result = await invoke<TransferSummary>("start_transfer", { request });
      setSummary(result);
    } catch (err) {
      setErrorBanner(String(err));
    } finally {
      setIsRunning(false);
    }
  }

  async function handleCancel() {
    try {
      await invoke("cancel_transfer");
      setPhase("正在安全中止并清理临时文件...");
    } catch (err) {
      setErrorBanner(String(err));
    }
  }

  function updateBackup(index: number, value: string) {
    setBackupDests((prev) => prev.map((item, i) => (i === index ? value : item)));
  }

  function addBackupSlot() {
    setBackupDests((prev) => [...prev, ""]);
  }

  function removeBackupSlot(index: number) {
    setBackupDests((prev) => prev.filter((_, i) => i !== index));
  }

  return (
    <div className="min-h-screen bg-zinc-950 text-zinc-100 flex flex-col">
      {/* Top Bar */}
      <header className="border-b border-zinc-800/80 bg-zinc-950/90 backdrop-blur px-6 py-4 flex items-center justify-between">
        <div className="flex items-center gap-3">
          <div className="h-9 w-9 rounded-lg bg-amber-500/15 border border-amber-500/40 flex items-center justify-center text-amber-400">
            <ShieldCheck className="h-5 w-5" />
          </div>
          <div>
            <h1 className="text-lg font-semibold tracking-tight text-zinc-100 flex items-center gap-2">
              CardDock
              <span className="text-xs font-normal px-2 py-0.5 rounded bg-zinc-900 border border-zinc-800 text-amber-400/90">
                影像归仓 · v1.0
              </span>
            </h1>
            <p className="text-xs text-zinc-500">
              先拷后验 · 物理落盘回读校验与相机智能分拣引擎（Windows / macOS）
            </p>
          </div>
        </div>

        <div className="flex items-center gap-4">
          <label className="inline-flex items-center gap-2 rounded-lg bg-zinc-900 border border-zinc-800 px-3 py-1.5 text-xs text-zinc-300 cursor-pointer hover:border-zinc-700 transition">
            <Zap className={`h-3.5 w-3.5 ${autoWake ? "text-amber-400" : "text-zinc-600"}`} />
            <span>插卡自动唤起</span>
            <input
              type="checkbox"
              checked={autoWake}
              onChange={(e) => toggleAutoWake(e.target.checked)}
              className="h-3.5 w-3.5 accent-amber-500 cursor-pointer"
            />
          </label>
          <div className="hidden sm:flex items-center gap-2 text-xs text-zinc-400 font-mono">
            <span className="h-2 w-2 rounded-full bg-emerald-500" />
            Rust Native I/O
          </div>
        </div>
      </header>

      <main className="flex-1 max-w-6xl w-full mx-auto px-6 py-5 space-y-5">
        {cardNotice && (
          <div className="rounded-lg border border-amber-500/40 bg-amber-500/10 px-4 py-2.5 text-xs text-amber-200 flex items-center justify-between">
            <span className="flex items-center gap-2">
              <Zap className="h-4 w-4 text-amber-400 shrink-0" />
              {cardNotice}
            </span>
            <button
              type="button"
              onClick={() => setCardNotice(null)}
              className="text-amber-400 hover:text-amber-200 ml-4"
            >
              关闭
            </button>
          </div>
        )}

        {/* Mounted Removable Cards Quick-Select Bar */}
        <section className="rounded-xl border border-zinc-800/80 bg-zinc-900/40 px-4 py-3 flex flex-wrap items-center justify-between gap-3">
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-xs font-medium text-zinc-400 flex items-center gap-1.5 mr-1">
              <Usb className="h-3.5 w-3.5 text-amber-400" />
              已挂载存储卡:
            </span>
            {mountedVolumes.length === 0 ? (
              <span className="text-xs text-zinc-600">
                暂未检测到外部存储卡（插入读卡器后将自动识别）
              </span>
            ) : (
              mountedVolumes.map((vol) => {
                const selected = sourceDir.trim() === vol.path;
                return (
                  <button
                    key={vol.path}
                    type="button"
                    disabled={isRunning}
                    onClick={() => setSourceDir(vol.path)}
                    className={`inline-flex items-center gap-2 rounded-lg border px-2.5 py-1 text-xs transition cursor-pointer disabled:opacity-50 ${
                      selected
                        ? "bg-amber-500/15 border-amber-500/60 text-amber-200"
                        : "bg-zinc-950 border-zinc-800 text-zinc-300 hover:border-zinc-700"
                    }`}
                  >
                    <span className="font-mono font-medium">{vol.name}</span>
                    <span className="text-[11px] font-mono text-zinc-500">{vol.path}</span>
                    {vol.cameraBrand && (
                      <span className="rounded bg-amber-500/20 px-1.5 py-0.5 text-[10px] text-amber-300">
                        {vol.cameraBrand}
                      </span>
                    )}
                    <span className="text-[11px] font-mono text-zinc-500">
                      {formatBytes(vol.totalBytes)}
                    </span>
                  </button>
                );
              })
            )}
          </div>
          <button
            type="button"
            onClick={refreshVolumes}
            className="inline-flex items-center gap-1 text-xs text-zinc-400 hover:text-zinc-200 transition cursor-pointer"
            title="刷新已挂载存储卡"
          >
            <RefreshCw className="h-3.5 w-3.5" />
            刷新
          </button>
        </section>
        {errorBanner && (
          <div className="rounded-lg border border-rose-500/40 bg-rose-500/10 px-4 py-3 text-sm text-rose-300 flex items-center justify-between">
            <span>{errorBanner}</span>
            <button
              type="button"
              onClick={() => setErrorBanner(null)}
              className="text-xs text-rose-400 hover:text-rose-200 ml-4"
            >
              关闭
            </button>
          </div>
        )}

        {/* Config Grid */}
        <section className="grid grid-cols-1 lg:grid-cols-3 gap-5">
          {/* Paths Card */}
          <div className="lg:col-span-2 rounded-xl border border-zinc-800/90 bg-zinc-900/50 p-5 space-y-4">
            <h2 className="text-sm font-medium text-zinc-300 flex items-center gap-2">
              <HardDrive className="h-4 w-4 text-amber-400" />
              路径配置
            </h2>

            {/* Source */}
            <div className="space-y-1.5">
              <label className="text-xs text-zinc-400">源文件夹（存储卡 / 素材目录）</label>
              <div className="flex gap-2">
                <input
                  type="text"
                  value={sourceDir}
                  onChange={(e) => setSourceDir(e.target.value)}
                  disabled={isRunning}
                  placeholder="例如 D:\DCIM 或 /Volumes/CARD_A"
                  className="flex-1 rounded-lg bg-zinc-950 border border-zinc-800 px-3 py-2 text-sm font-mono text-zinc-100 placeholder:text-zinc-600 focus:outline-none focus:border-amber-500/60 disabled:opacity-50"
                />
                <button
                  type="button"
                  disabled={isRunning}
                  onClick={async () => {
                    const dir = await pickDirectory("选择源文件夹");
                    if (dir) setSourceDir(dir);
                  }}
                  className="inline-flex items-center gap-1.5 rounded-lg bg-zinc-800 hover:bg-zinc-700 border border-zinc-700 px-3.5 py-2 text-xs font-medium text-zinc-200 transition disabled:opacity-50"
                >
                  <FolderOpen className="h-4 w-4 text-amber-400" />
                  选择
                </button>
              </div>
            </div>

            {/* Primary Dest */}
            <div className="space-y-1.5">
              <label className="text-xs text-zinc-400">主目标路径（高速主盘 SSD）</label>
              <div className="flex gap-2">
                <input
                  type="text"
                  value={primaryDest}
                  onChange={(e) => setPrimaryDest(e.target.value)}
                  disabled={isRunning}
                  placeholder="例如 E:\Footage\Day01"
                  className="flex-1 rounded-lg bg-zinc-950 border border-zinc-800 px-3 py-2 text-sm font-mono text-zinc-100 placeholder:text-zinc-600 focus:outline-none focus:border-amber-500/60 disabled:opacity-50"
                />
                <button
                  type="button"
                  disabled={isRunning}
                  onClick={async () => {
                    const dir = await pickDirectory("选择主目标路径");
                    if (dir) setPrimaryDest(dir);
                  }}
                  className="inline-flex items-center gap-1.5 rounded-lg bg-zinc-800 hover:bg-zinc-700 border border-zinc-700 px-3.5 py-2 text-xs font-medium text-zinc-200 transition disabled:opacity-50"
                >
                  <FolderOpen className="h-4 w-4 text-amber-400" />
                  选择
                </button>
              </div>
            </div>

            {/* Backup Dests */}
            <div className="space-y-2">
              <div className="flex items-center justify-between">
                <label className="text-xs text-zinc-400">备份路径（可选，支持多个 HDD / NAS）</label>
                <button
                  type="button"
                  disabled={isRunning}
                  onClick={addBackupSlot}
                  className="inline-flex items-center gap-1 text-xs text-amber-400 hover:text-amber-300 disabled:opacity-50"
                >
                  <Plus className="h-3.5 w-3.5" />
                  添加备份盘
                </button>
              </div>
              {backupDests.map((dest, idx) => (
                <div key={idx} className="flex gap-2">
                  <input
                    type="text"
                    value={dest}
                    onChange={(e) => updateBackup(idx, e.target.value)}
                    disabled={isRunning}
                    placeholder={`备份目标 #${idx + 1}（留空则仅拷贝至主盘）`}
                    className="flex-1 rounded-lg bg-zinc-950 border border-zinc-800 px-3 py-2 text-sm font-mono text-zinc-100 placeholder:text-zinc-600 focus:outline-none focus:border-amber-500/60 disabled:opacity-50"
                  />
                  <button
                    type="button"
                    disabled={isRunning}
                    onClick={async () => {
                      const dir = await pickDirectory(`选择备份路径 #${idx + 1}`);
                      if (dir) updateBackup(idx, dir);
                    }}
                    className="inline-flex items-center gap-1.5 rounded-lg bg-zinc-800 hover:bg-zinc-700 border border-zinc-700 px-3 py-2 text-xs font-medium text-zinc-200 transition disabled:opacity-50"
                  >
                    <FolderOpen className="h-4 w-4 text-zinc-400" />
                    选择
                  </button>
                  {backupDests.length > 1 && (
                    <button
                      type="button"
                      disabled={isRunning}
                      onClick={() => removeBackupSlot(idx)}
                      className="rounded-lg bg-zinc-900 hover:bg-rose-500/20 border border-zinc-800 hover:border-rose-500/40 px-2.5 text-zinc-500 hover:text-rose-400 transition disabled:opacity-50"
                      title="移除此备份路径"
                    >
                      <Trash2 className="h-4 w-4" />
                    </button>
                  )}
                </div>
              ))}
            </div>
          </div>

          {/* Engine Options Card */}
          <div className="rounded-xl border border-zinc-800/90 bg-zinc-900/50 p-5 flex flex-col justify-between space-y-5">
            <div className="space-y-4">
              <h2 className="text-sm font-medium text-zinc-300 flex items-center gap-2">
                <ArrowRightLeft className="h-4 w-4 text-amber-400" />
                校验与接力策略
              </h2>

              {/* Hash Algorithm */}
              <div className="space-y-1.5">
                <label className="text-xs text-zinc-400">回读校验算法</label>
                <div className="grid grid-cols-3 gap-2">
                  {(
                    [
                      { id: "blake3", label: "BLAKE3" },
                      { id: "xxhash64", label: "xxHash64" },
                      { id: "sha256", label: "SHA-256" },
                    ] as const
                  ).map((alg) => (
                    <button
                      key={alg.id}
                      type="button"
                      disabled={isRunning}
                      onClick={() => setAlgorithm(alg.id)}
                      className={`rounded-lg py-2 text-xs font-mono font-medium border transition ${
                        algorithm === alg.id
                          ? "bg-amber-500/15 border-amber-500/60 text-amber-300"
                          : "bg-zinc-950 border-zinc-800 text-zinc-400 hover:border-zinc-700"
                      } disabled:opacity-50`}
                    >
                      {alg.label}
                    </button>
                  ))}
                </div>
              </div>

              {/* Relay Mode Toggle */}
              <div className="rounded-lg bg-zinc-950 border border-zinc-800 p-3 flex items-start justify-between gap-3">
                <div>
                  <div className="text-xs font-medium text-zinc-200">主盘接力模式</div>
                  <p className="text-[11px] text-zinc-500 mt-0.5 leading-relaxed">
                    先拷入高速主盘并回读校验通过，再由主盘分发至备份盘，避免重复读取存储卡。
                  </p>
                </div>
                <input
                  type="checkbox"
                  checked={relayMode}
                  disabled={isRunning}
                  onChange={(e) => setRelayMode(e.target.checked)}
                  className="mt-1 h-4 w-4 accent-amber-500 cursor-pointer"
                />
              </div>

              {/* Auto Export Reports Toggle */}
              <div className="rounded-lg bg-zinc-950 border border-zinc-800 p-3 flex items-start justify-between gap-3">
                <div>
                  <div className="text-xs font-medium text-zinc-200">自动导出归仓凭证</div>
                  <p className="text-[11px] text-zinc-500 mt-0.5 leading-relaxed">
                    完成后自动在各目标盘生成 MHL 1.1、分页 PDF、JSON、TXT 与哈希清单。
                  </p>
                </div>
                <input
                  type="checkbox"
                  checked={generateReports}
                  disabled={isRunning}
                  onChange={(e) => setGenerateReports(e.target.checked)}
                  className="mt-1 h-4 w-4 accent-amber-500 cursor-pointer"
                />
              </div>
            </div>

            {/* Action Buttons */}
            <div className="flex gap-2.5 pt-2">
              {!isRunning ? (
                <button
                  type="button"
                  onClick={handleStart}
                  className="flex-1 inline-flex items-center justify-center gap-2 rounded-lg bg-amber-500 hover:bg-amber-400 text-zinc-950 font-semibold py-2.5 px-4 text-sm transition cursor-pointer"
                >
                  <Play className="h-4 w-4 fill-current" />
                  开始归仓校验
                </button>
              ) : (
                <button
                  type="button"
                  onClick={handleCancel}
                  className="flex-1 inline-flex items-center justify-center gap-2 rounded-lg bg-rose-600 hover:bg-rose-500 text-white font-semibold py-2.5 px-4 text-sm transition cursor-pointer"
                >
                  <Square className="h-4 w-4 fill-current" />
                  取消任务
                </button>
              )}
            </div>
          </div>
        </section>

        {/* Phase 2: Camera Scan Preview & Smart Sorting Rules */}
        <section className="rounded-xl border border-zinc-800/90 bg-zinc-900/50 p-5 space-y-4">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="flex items-center gap-2.5">
              <Sparkles className="h-4 w-4 text-amber-400" />
              <h2 className="text-sm font-medium text-zinc-200">相机识别与智能分拣</h2>
              {isScanning && (
                <span className="inline-flex items-center gap-1 text-xs text-zinc-400">
                  <Loader2 className="h-3.5 w-3.5 animate-spin text-amber-400" />
                  扫描中...
                </span>
              )}
              {scanPreview && !isScanning && (
                <span className="inline-flex items-center gap-1.5 rounded-full bg-amber-500/15 border border-amber-500/40 px-2.5 py-0.5 text-xs font-medium text-amber-300">
                  <Camera className="h-3.5 w-3.5" />
                  {scanPreview.cameraBrand}
                </span>
              )}
            </div>

            <label className="inline-flex items-center gap-2 text-xs text-zinc-300 cursor-pointer">
              <input
                type="checkbox"
                checked={sortOptions.enableSmartSort}
                disabled={isRunning}
                onChange={(e) =>
                  setSortOptions((prev) => ({ ...prev, enableSmartSort: e.target.checked }))
                }
                className="h-3.5 w-3.5 accent-amber-500"
              />
              启用智能目录分拣
            </label>
          </div>

          {/* Sort Rules Controls */}
          <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
            <label className="rounded-lg bg-zinc-950 border border-zinc-800 px-3 py-2.5 flex items-center justify-between gap-2 cursor-pointer">
              <div>
                <div className="text-xs font-medium text-zinc-200">RAW / JPG 自动分离</div>
                <div className="text-[11px] text-zinc-500">
                  归入 Photos/RAW 与 Photos/JPG（全景/延时自动保护）
                </div>
              </div>
              <input
                type="checkbox"
                checked={sortOptions.splitRawJpg}
                disabled={isRunning || !sortOptions.enableSmartSort}
                onChange={(e) =>
                  setSortOptions((prev) => ({ ...prev, splitRawJpg: e.target.checked }))
                }
                className="h-4 w-4 accent-amber-500"
              />
            </label>

            <div className="rounded-lg bg-zinc-950 border border-zinc-800 px-3 py-2.5 space-y-1.5">
              <div className="text-xs font-medium text-zinc-200">代理视频 (.LRF / .LRV)</div>
              <div className="grid grid-cols-3 gap-1">
                {(
                  [
                    { id: "flattenToProxy", label: "集中 Proxy" },
                    { id: "keepOriginal", label: "保持原位" },
                    { id: "skip", label: "一键不拷" },
                  ] as { id: ProxyPolicy; label: string }[]
                ).map((opt) => (
                  <button
                    key={opt.id}
                    type="button"
                    disabled={isRunning}
                    onClick={() =>
                      setSortOptions((prev) => ({ ...prev, proxyPolicy: opt.id }))
                    }
                    className={`rounded py-1 text-[11px] font-medium border transition ${
                      sortOptions.proxyPolicy === opt.id
                        ? "bg-amber-500/15 border-amber-500/50 text-amber-300"
                        : "bg-zinc-900 border-zinc-800 text-zinc-400 hover:border-zinc-700"
                    } disabled:opacity-50`}
                  >
                    {opt.label}
                  </button>
                ))}
              </div>
            </div>

            <label className="rounded-lg bg-zinc-950 border border-zinc-800 px-3 py-2.5 flex items-center justify-between gap-2 cursor-pointer">
              <div>
                <div className="text-xs font-medium text-zinc-200">过滤缩略图与系统垃圾</div>
                <div className="text-[11px] text-zinc-500">
                  自动忽略 .THM、.DS_Store、._*、Thumbs.db
                </div>
              </div>
              <input
                type="checkbox"
                checked={sortOptions.filterJunkFiles}
                disabled={isRunning}
                onChange={(e) =>
                  setSortOptions((prev) => ({ ...prev, filterJunkFiles: e.target.checked }))
                }
                className="h-4 w-4 accent-amber-500"
              />
            </label>
          </div>

          {/* Scan Stats Preview */}
          {scanError && (
            <div className="text-xs text-rose-400 font-mono bg-rose-500/10 border border-rose-500/30 rounded-lg px-3 py-2">
              {scanError}
            </div>
          )}

          {scanPreview && (
            <div className="grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-6 gap-2.5 pt-1">
              <div className="rounded-lg bg-zinc-950/80 border border-zinc-800/80 px-3 py-2">
                <div className="text-[11px] text-zinc-500 flex items-center gap-1">
                  <Image className="h-3 w-3 text-amber-400" />
                  RAW / JPG
                </div>
                <div className="text-sm font-mono font-semibold text-zinc-100 mt-0.5">
                  {scanPreview.rawCount} <span className="text-zinc-600">/</span> {scanPreview.jpgCount}
                </div>
              </div>
              <div className="rounded-lg bg-zinc-950/80 border border-zinc-800/80 px-3 py-2">
                <div className="text-[11px] text-zinc-500 flex items-center gap-1">
                  <Film className="h-3 w-3 text-sky-400" />
                  主视频文件
                </div>
                <div className="text-sm font-mono font-semibold text-zinc-100 mt-0.5">
                  {scanPreview.videoCount}
                </div>
              </div>
              <div className="rounded-lg bg-zinc-950/80 border border-zinc-800/80 px-3 py-2">
                <div className="text-[11px] text-zinc-500 flex items-center gap-1">
                  <Layers className="h-3 w-3 text-emerald-400" />
                  全景 / 延时组
                </div>
                <div className="text-sm font-mono font-semibold text-zinc-100 mt-0.5">
                  {scanPreview.panoramaGroups} <span className="text-zinc-600">/</span>{" "}
                  {scanPreview.hyperlapseGroups}
                </div>
              </div>
              <div className="rounded-lg bg-zinc-950/80 border border-zinc-800/80 px-3 py-2">
                <div className="text-[11px] text-zinc-500">代理 (.LRF/.LRV)</div>
                <div className="text-sm font-mono font-semibold text-zinc-100 mt-0.5">
                  {scanPreview.proxyCount}
                </div>
              </div>
              <div className="rounded-lg bg-zinc-950/80 border border-zinc-800/80 px-3 py-2">
                <div className="text-[11px] text-zinc-500">已过滤垃圾</div>
                <div className="text-sm font-mono font-semibold text-zinc-400 mt-0.5">
                  {scanPreview.filteredJunkCount}
                </div>
              </div>
              <div className="rounded-lg bg-amber-500/10 border border-amber-500/30 px-3 py-2">
                <div className="text-[11px] text-amber-300/80">待归仓总计</div>
                <div className="text-sm font-mono font-semibold text-amber-300 mt-0.5">
                  {scanPreview.totalFiles} 项 · {formatBytes(scanPreview.totalBytes)}
                </div>
              </div>
            </div>
          )}
        </section>

        {/* Live Telemetry & Progress Bar */}
        <section className="rounded-xl border border-zinc-800/90 bg-zinc-900/50 p-5 space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="min-w-0 flex-1">
              <div className="text-sm font-medium text-zinc-200">{phase}</div>
              <div className="text-xs font-mono text-zinc-400 truncate max-w-2xl mt-0.5">
                {progressSubtitle}
              </div>
            </div>
            <div className="flex items-center gap-5 font-mono text-right">
              <div>
                <div className="text-[11px] text-zinc-500">实时速率</div>
                <div className="text-base font-semibold text-amber-400">
                  {speedMbps.toFixed(1)}{" "}
                  <span className="text-xs font-normal text-zinc-400">MB/s</span>
                </div>
              </div>
              <div>
                <div className="text-[11px] text-zinc-500">数据进度</div>
                <div className="text-sm text-zinc-200">
                  {formatBytes(completedBytes)} / {formatBytes(totalBytes)}
                </div>
              </div>
              <div>
                <div className="text-[11px] text-zinc-500">文件任务</div>
                <div className="text-sm text-zinc-200">
                  {completedFiles} / {totalFiles}
                </div>
              </div>
            </div>
          </div>

          <div className="h-2.5 w-full rounded-full bg-zinc-950 border border-zinc-800 overflow-hidden">
            <div
              className="h-full bg-gradient-to-r from-amber-600 to-amber-400 transition-all duration-150"
              style={{ width: `${progressPct}%` }}
            />
          </div>

          {summary && (
            <div className="pt-2 border-t border-zinc-800/80 flex flex-wrap items-center gap-4 text-xs font-mono">
              <span className={summary.cancelled ? "text-amber-400" : "text-emerald-400"}>
                {summary.cancelled ? "⚠ 任务已取消" : "✓ 全部流程完成"}
              </span>
              <span className="text-zinc-400">
                通过: <strong className="text-emerald-400">{summary.verifiedFiles}</strong>
              </span>
              <span className="text-zinc-400">
                跳过: <strong className="text-zinc-200">{summary.skippedFiles}</strong>
              </span>
              <span className="text-zinc-400">
                失败: <strong className="text-rose-400">{summary.failedFiles}</strong>
              </span>
              <span className="text-zinc-400">
                耗时: <strong className="text-zinc-200">{summary.elapsedSecs.toFixed(2)}s</strong>
              </span>
              <span className="text-zinc-400">
                均速:{" "}
                <strong className="text-amber-400">{summary.avgSpeedMbps.toFixed(1)} MB/s</strong>
              </span>
              {summary.reportDirs.length > 0 && (
                <button
                  type="button"
                  onClick={async () => {
                    try {
                      await invoke("open_folder", { path: summary.reportDirs[0] });
                    } catch (err) {
                      setErrorBanner(String(err));
                    }
                  }}
                  className="ml-auto inline-flex items-center gap-1.5 rounded-lg bg-emerald-500/15 hover:bg-emerald-500/25 border border-emerald-500/40 px-3 py-1 text-xs font-sans font-medium text-emerald-300 transition cursor-pointer"
                >
                  <FileText className="h-3.5 w-3.5" />
                  打开报告目录
                </button>
              )}
            </div>
          )}
        </section>

        {/* File Verification List */}
        <section className="rounded-xl border border-zinc-800/90 bg-zinc-900/50 overflow-hidden">
          <div className="px-5 py-3 border-b border-zinc-800/80 flex items-center justify-between">
            <h2 className="text-sm font-medium text-zinc-300">文件校验日志</h2>
            <span className="text-xs font-mono text-zinc-500">{records.length} 条记录</span>
          </div>

          <div className="max-h-72 overflow-y-auto divide-y divide-zinc-800/60">
            {records.length === 0 ? (
              <div className="px-5 py-10 text-center text-xs text-zinc-500">
                开始拷贝后，此处将实时显示每个文件的流式写入、落盘回读校验状态与哈希摘要。
              </div>
            ) : (
              records.map((rec) => (
                <div
                  key={rec.key}
                  className="px-5 py-2.5 flex items-center justify-between gap-4 hover:bg-zinc-800/30 transition text-xs"
                >
                  <div className="min-w-0 flex-1">
                    <div className="font-mono text-zinc-200 truncate">{rec.file}</div>
                    <div className="text-[11px] font-mono text-zinc-500 truncate mt-0.5">
                      → {rec.target} · {formatBytes(rec.size)}
                      {rec.hash ? ` · ${rec.hash.slice(0, 16)}…` : ""}
                    </div>
                    {rec.error && (
                      <div className="text-[11px] text-rose-400 mt-0.5">{rec.error}</div>
                    )}
                  </div>
                  <div className="shrink-0">
                    <StatusBadge status={rec.status} />
                  </div>
                </div>
              ))
            )}
          </div>
        </section>
      </main>
    </div>
  );
}
