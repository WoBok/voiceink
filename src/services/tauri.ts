import { invoke } from '@tauri-apps/api/core';
import type {
  AiControlStatus,
  AppConfig,
  ConfigLoadOutcome,
  ExportFormat,
  ModelLifecycleState,
  PreflightReport,
  ResumeStrategy,
  TaskDetail,
  TaskRecord,
} from '../types/ipc';

export const api = {
  getConfig: (forceReload = false) =>
    invoke<ConfigLoadOutcome>('get_config', { forceReload }),
  saveConfig: (next: AppConfig) =>
    invoke<AppConfig>('save_config', { next }),
  getConfigFilePath: () =>
    invoke<string>('get_config_file_path'),
  runPreflightCheck: (reloadConfig = true) =>
    invoke<PreflightReport>('run_preflight_check', { reloadConfig }),
  useDetectedModelCache: (dir: string) =>
    invoke<AppConfig>('use_detected_model_cache', { dir }),
  getModelState: () =>
    invoke<ModelLifecycleState>('get_model_state'),
  loadModel: () =>
    invoke<void>('load_model'),
  releaseVram: () =>
    invoke<void>('release_vram'),
  startModelDownload: (targetDir: string, modelIds: string[]) =>
    invoke<void>('start_model_download', { targetDir, modelIds }),
  pauseModelDownload: () =>
    invoke<void>('pause_model_download'),
  switchModel: (targetModelId: string, pauseDownload = false, autoLoad = false) =>
    invoke<string>('switch_model', { targetModelId, pauseDownload, autoLoad }),
  listTasks: (archived: boolean, query?: string) =>
    invoke<TaskRecord[]>('list_tasks', { archived, query: query ?? null }),
  getTaskDetail: (taskId: string) =>
    invoke<TaskDetail | null>('get_task_detail', { taskId }),
  enqueuePaths: (paths: string[]) =>
    invoke<TaskRecord[]>('enqueue_paths', { paths }),
  pauseOrResumeTask: (taskId: string) =>
    invoke<string>('pause_or_resume_task', { taskId }),
  resumeTaskWithStrategy: (taskId: string, strategy: ResumeStrategy) =>
    invoke<string>('resume_task_with_strategy', { taskId, strategy }),
  requeueTask: (taskId: string) =>
    invoke<{ reusedCache: boolean }>('requeue_task', { taskId }),
  cancelTask: (taskId: string) =>
    invoke<void>('cancel_task', { taskId }),
  startAllQueueTasks: () =>
    invoke<number>('start_all_queue_tasks'),
  cancelAllQueueTasks: () =>
    invoke<number>('cancel_all_queue_tasks'),
  clearStoppedQueueTasks: () =>
    invoke<string[]>('clear_stopped_queue_tasks'),
  clearQueue: () =>
    invoke<string[]>('clear_queue'),
  clearHistory: () =>
    invoke<string[]>('clear_history'),
  prioritizeTask: (taskId: string) =>
    invoke<void>('prioritize_task', { taskId }),
  reorderQueueTasks: (taskIds: string[]) =>
    invoke<number>('reorder_queue_tasks', { taskIds }),
  rerunWithHotwords: (parentTaskId: string, hotwords: string[]) =>
    invoke<TaskRecord>('rerun_with_hotwords', { parentTaskId, hotwords }),
  rerunWithCurrentModel: (parentTaskId: string) =>
    invoke<TaskRecord>('rerun_with_current_model', { parentTaskId }),
  archiveTask: (taskId: string, archived: boolean) =>
    invoke<void>('archive_task', { taskId, archived }),
  deleteTask: (taskId: string, removeCache = true) =>
    invoke<void>('delete_task', { taskId, removeCache }),
  updateSegmentText: (taskId: string, idx: number, newText: string) =>
    invoke<number>('update_segment_text', { taskId, idx, newText }),
  updateTaskHotwords: (taskId: string, hotwords: string[]) =>
    invoke<void>('update_task_hotwords', { taskId, hotwords }),
  getTaskPlainText: (taskId: string) =>
    invoke<string>('get_task_plain_text', { taskId }),
  exportTaskToPath: (taskId: string, format: ExportFormat, targetPath: string) =>
    invoke<string>('export_task_to_path', { taskId, format, targetPath }),
  openPathInShell: (path: string) =>
    invoke<void>('open_path_in_shell', { path }),
  hasActiveWork: () =>
    invoke<boolean>('has_active_work'),
  quitApp: () =>
    invoke<void>('quit_app'),
  getAiControlStatus: () =>
    invoke<AiControlStatus>('get_ai_control_status'),
  setAiControlEnabled: (enabled: boolean) =>
    invoke<AiControlStatus>('set_ai_control_enabled', { enabled }),
  resetAiControlToken: () =>
    invoke<AiControlStatus>('reset_ai_control_token'),
};
