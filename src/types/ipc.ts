export type LoadPolicy = 'auto' | 'lazy';
export type BatchProfile = 'eco' | 'balanced' | 'fast';
export type ModelId = 'fun-asr-nano' | 'sensevoice-small';
export type ResumeStrategy = 'rerun_new' | 'continue_new' | 'switch_back';
export type SaveMode = 'source' | 'custom';
export type ThemeMode = 'light' | 'dark' | 'system';
export type CloseBehavior = 'quit' | 'tray';
export type ExportFormat = 'txt' | 'srt' | 'md';
export type TaskState = 'wait' | 'audio' | 'vad' | 'asr' | 'done' | 'paused' | 'cancel' | 'error';

export interface FillerTiers {
  modal: boolean;
  stutter: boolean;
  phrase: boolean;
}

export interface AiControlConfig {
  enabled: boolean;
  allowHeadlessLaunch: boolean;
  headlessIdleExitMinutes: number;
  headlessShowTray: boolean;
  allowDestructive: boolean;
  fixedPort: number | null;
  maxFilesPerDir: number;
}

export interface AiControlStatus {
  enabled: boolean;
  running: boolean;
  mode: string;
  ephemeral: boolean;
  port: number;
  host: string;
  runtimePath: string;
  allowDestructive: boolean;
  warning: string | null;
  cliPath: string | null;
  mcpPath: string | null;
}

export interface AppConfig {
  version: number;
  loadPolicy: LoadPolicy;
  idleUnloadMinutes: number | null;
  batchProfile: BatchProfile;
  modelId: ModelId;
  globalHotwords: string;
  fillerOn: boolean;
  fillerTiers: FillerTiers;
  fillerWords: string;
  fillerRules: string;
  autoSave: boolean;
  autoSaveFormats: ExportFormat[];
  saveMode: SaveMode;
  outputDir: string;
  theme: ThemeMode;
  closeBehavior: CloseBehavior;
  modelsDir: string;
  pythonPath: string;
  ffmpegPath: string;
  aiControl: AiControlConfig;
}

export interface ConfigLoadOutcome {
  config: AppConfig;
  changed: boolean;
  error: string | null;
  path: string;
}

export interface GpuTelemetry {
  available: boolean;
  name: string;
  usedMb: number;
  totalMb: number;
  driverVersion: string;
  cudaVersion: string;
}

export interface CheckItem {
  key: string;
  title: string;
  ok: boolean;
  warn: boolean;
  detail: string;
  code: string;
}

export interface ModelEntryStatus {
  id: string;
  name: string;
  repoId: string;
  ready: boolean;
  dir: string | null;
}

export interface ModelStatus {
  ready: boolean;
  anyReady: boolean;
  activeModelId: string;
  activeDir: string;
  asrDir: string | null;
  vadDir: string | null;
  vadReady: boolean;
  detectedCacheDir: string | null;
  availableModels: ModelEntryStatus[];
}

export interface ResolvedTools {
  pythonPath: string | null;
  pythonSource: 'manual' | 'auto' | 'none';
  ffmpegPath: string | null;
  ffmpegSource: 'manual' | 'auto' | 'none';
  modelsDir: string | null;
  modelsSource: 'manual' | 'cache' | 'none';
  pythonIsGlobal: boolean;
}

export interface PreflightReport {
  passed: number;
  total: number;
  allOk: boolean;
  checks: CheckItem[];
  gpu: GpuTelemetry;
  tools: ResolvedTools;
  models: ModelStatus;
  agentPrompt: string;
  checkedAt: number;
}

export interface ModelLifecycleState {
  status: 'idle' | 'loading' | 'ready' | 'downloading' | 'unloading' | 'error';
  message: string;
  vramAllocatedMb: number;
  modelId: string;
  downloadRepos: string[];
}

export interface DownloadProgressPayload {
  repo: string;
  repoIndex: number;
  repoCount: number;
  downloadedBytes: number;
  totalBytes: number;
  percent: number;
  status: 'downloading' | 'done' | 'paused' | 'error';
  message: string;
}

export interface SegmentRecord {
  idx: number;
  startMs: number;
  endMs: number;
  paragraphIdx: number;
  rawText: string;
  editedText: string;
}

export interface TaskRecord {
  id: string;
  parentTaskId: string | null;
  fileName: string;
  sourcePath: string;
  sourceDir: string;
  fileSizeBytes: number;
  durationMs: number;
  state: TaskState;
  errorCode: string | null;
  errorMessage: string | null;
  totalSegments: number;
  doneSegments: number;
  elapsedMs: number;
  modelId: string;
  hotwords: string[] | null;
  waveform: number[];
  savedPaths: string[];
  cacheDir: string | null;
  isArchived: boolean;
  createdAt: number;
  updatedAt: number;
  charCount: number;
}

export interface TaskDetail {
  task: TaskRecord;
  segments: SegmentRecord[];
}
