import React, { useCallback, useEffect, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { getModelSpec, repoDisplayName } from './constants/models';
import { api } from './services/tauri';
import type {
  AppConfig,
  DownloadProgressPayload,
  ExportFormat,
  GpuTelemetry,
  ModelId,
  ModelLifecycleState,
  PreflightReport,
  SegmentRecord,
  TaskRecord,
} from './types/ipc';
import { applyTheme } from './utils/format';
import { TitleBar } from './components/TitleBar';
import { DropZone } from './components/DropZone';
import { TaskList } from './components/TaskList';
import { ResultPane } from './components/ResultPane';
import { StatusBar } from './components/StatusBar';
import { HealthModal } from './components/HealthModal';
import { DownloadModal } from './components/DownloadModal';
import { SettingsDrawer } from './components/SettingsDrawer';
import { ConfirmModal, type ConfirmChoice } from './components/ConfirmModal';
import { Icon } from './components/Icons';

const DEFAULT_CONFIG: AppConfig = {
  version: 1,
  loadPolicy: 'lazy',
  idleUnloadMinutes: 10,
  batchProfile: 'balanced',
  modelId: 'fun-asr-nano',
  globalHotwords: '',
  fillerOn: true,
  fillerTiers: { modal: true, stutter: true, phrase: false },
  fillerWords: '',
  fillerRules: '',
  autoSave: true,
  autoSaveFormats: ['txt'],
  saveMode: 'source',
  outputDir: '',
  theme: 'light',
  closeBehavior: 'quit',
  modelsDir: '',
  pythonPath: '',
  ffmpegPath: '',
  aiControl: {
    enabled: false,
    allowHeadlessLaunch: true,
    headlessIdleExitMinutes: 15,
    headlessShowTray: true,
    allowDestructive: false,
    fixedPort: null,
    maxFilesPerDir: 100,
  },
};

const EMPTY_GPU: GpuTelemetry = {
  available: false,
  name: '检测中…',
  usedMb: 0,
  totalMb: 0,
  driverVersion: '',
  cudaVersion: '',
};

export const App: React.FC = () => {
  const [config, setConfig] = useState<AppConfig>(DEFAULT_CONFIG);
  const [gpu, setGpu] = useState<GpuTelemetry>(EMPTY_GPU);
  const [modelState, setModelState] = useState<ModelLifecycleState>({
    status: 'idle',
    message: '待机 · 显存已释放',
    vramAllocatedMb: 0,
    modelId: 'fun-asr-nano',
    downloadRepos: [],
  });
  const [preflight, setPreflight] = useState<PreflightReport | null>(null);
  const [checking, setChecking] = useState(false);

  const [queueTasks, setQueueTasks] = useState<TaskRecord[]>([]);
  const [historyTasks, setHistoryTasks] = useState<TaskRecord[]>([]);
  const [historyOn, setHistoryOn] = useState(false);
  const [historyQuery, setHistoryQuery] = useState('');
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [segments, setSegments] = useState<SegmentRecord[]>([]);
  const [audioProgressMap, setAudioProgressMap] = useState<Record<string, number>>({});

  const [maximized, setMaximized] = useState(false);
  const [dragging, setDragging] = useState(false);
  const [modal, setModal] = useState<'none' | 'health' | 'download' | 'settings'>('none');
  const [confirmDialog, setConfirmDialog] = useState<{
    title: string;
    message: string;
    confirmLabel?: string;
    danger?: boolean;
    choices?: ConfirmChoice[];
    onConfirm?: () => Promise<void> | void;
  } | null>(null);
  const [historyBump, setHistoryBump] = useState(false);
  const [downloading, setDownloading] = useState(false);
  const [dlTargetModelId, setDlTargetModelId] = useState<ModelId | null>(null);
  const [dlProgress, setDlProgress] = useState<Record<string, DownloadProgressPayload>>({});
  const [toastMsg, setToastMsg] = useState('');
  const toastTimer = useRef<number | null>(null);
  const bumpTimer = useRef<number | null>(null);

  const selectedIdRef = useRef<string | null>(null);
  selectedIdRef.current = selectedId;
  const historyOnRef = useRef<boolean>(false);
  historyOnRef.current = historyOn;
  const preflightInFlightRef = useRef<Promise<PreflightReport | null> | null>(null);

  const toast = useCallback((msg: string) => {
    setToastMsg(msg);
    if (toastTimer.current) window.clearTimeout(toastTimer.current);
    toastTimer.current = window.setTimeout(() => setToastMsg(''), 2800);
  }, []);

  const refreshLists = useCallback(async (query?: string) => {
    try {
      const [q, h] = await Promise.all([
        api.listTasks(false),
        api.listTasks(true, query ?? ''),
      ]);
      setQueueTasks(q);
      setHistoryTasks(h);
      const cur = selectedIdRef.current;
      const stillExists = cur !== null && (q.some((t) => t.id === cur) || h.some((t) => t.id === cur));
      if (!stillExists) {
        const activeList = historyOnRef.current ? h : q;
        const nextId = activeList[0]?.id ?? null;
        setSelectedId(nextId);
        if (!nextId) setSegments([]);
      }
    } catch {
      // ignore initial race
    }
  }, []);

  const refreshSelectedDetail = useCallback(async (id: string | null) => {
    if (!id) {
      setSegments([]);
      return;
    }
    try {
      const detail = await api.getTaskDetail(id);
      if (detail && detail.task.id === selectedIdRef.current) {
        setSegments(detail.segments);
      }
    } catch {
      // ignore
    }
  }, []);

  const runPreflight = useCallback(async (reload = true) => {
    if (preflightInFlightRef.current) {
      return preflightInFlightRef.current;
    }
    setChecking(true);
    const task = (async () => {
      try {
        const report = await api.runPreflightCheck(reload);
        setPreflight(report);
        setGpu(report.gpu);
        return report;
      } catch (e) {
        toast(`环境检测失败：${String(e)}`);
        return null;
      } finally {
        setChecking(false);
        preflightInFlightRef.current = null;
      }
    })();
    preflightInFlightRef.current = task;
    return task;
  }, [toast]);

  // Initial load
  useEffect(() => {
    let mounted = true;
    (async () => {
      try {
        const outcome = await api.getConfig(true);
        if (mounted) {
          setConfig(outcome.config);
          applyTheme(outcome.config.theme);
          if (outcome.error) toast(outcome.error);
        }
        const ms = await api.getModelState();
        if (mounted) setModelState(ms);
        await refreshLists('');
        const report = await runPreflight(false);
        if (mounted && report && !report.allOk) {
          // Non-blocking: bottom status bar highlights red; user can click to fix
        }
      } catch {
        // running outside tauri
      }
    })();
    return () => {
      mounted = false;
    };
  }, [refreshLists, runPreflight, toast]);

  // Reload task segments on selection change
  useEffect(() => {
    refreshSelectedDetail(selectedId);
  }, [selectedId, refreshSelectedDetail]);

  // Search history when query changes
  useEffect(() => {
    if (!historyOn) return;
    const t = window.setTimeout(() => {
      api.listTasks(true, historyQuery).then(setHistoryTasks).catch(() => {});
    }, 150);
    return () => window.clearTimeout(t);
  }, [historyOn, historyQuery]);

  // Watch system theme change when theme === 'system'
  useEffect(() => {
    if (config.theme !== 'system') return;
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const onChange = () => applyTheme('system');
    mq.addEventListener('change', onChange);
    return () => mq.removeEventListener('change', onChange);
  }, [config.theme]);

  // Suppress default browser right-click menu in desktop shell
  useEffect(() => {
    const onContextMenu = (e: MouseEvent) => {
      e.preventDefault();
    };
    window.addEventListener('contextmenu', onContextMenu);
    return () => window.removeEventListener('contextmenu', onContextMenu);
  }, []);

  // Tauri events & native OS drag-and-drop
  useEffect(() => {
    const unlisteners: Array<Promise<() => void>> = [];

    unlisteners.push(
      listen<AppConfig>('config-updated', (e) => {
        setConfig(e.payload);
        applyTheme(e.payload.theme);
      }),
    );
    unlisteners.push(
      listen<string>('config-error', (e) => {
        toast(e.payload);
      }),
    );
    unlisteners.push(
      listen<GpuTelemetry>('gpu-telemetry', (e) => {
        setGpu(e.payload);
      }),
    );
    unlisteners.push(
      listen<ModelLifecycleState>('model-state', (e) => {
        setModelState(e.payload);
      }),
    );
    unlisteners.push(
      listen<TaskRecord[]>('tasks-enqueued', (e) => {
        refreshLists(historyQuery);
        if (e.payload.length > 0) {
          setHistoryOn(false);
          setSelectedId(e.payload[0].id);
        }
      }),
    );
    unlisteners.push(
      listen<{ taskId: string; state?: string; progress?: number }>('task-progress', (e) => {
        const { taskId, progress } = e.payload;
        if (typeof progress === 'number') {
          setAudioProgressMap((prev) => ({
            ...prev,
            [taskId]: Math.max(0, Math.min(100, Math.round(progress))),
          }));
        }
      }),
    );
    unlisteners.push(
      listen<{ taskId?: string; state?: string; progress?: number; segmentsUpdated?: boolean }>('task-updated', (e) => {
        const { taskId, state, progress, segmentsUpdated } = e.payload ?? {};
        if (taskId && progress === 0 && (state === 'wait' || state === 'audio' || state === 'vad')) {
          setAudioProgressMap((prev) => ({ ...prev, [taskId]: 0 }));
        }
        if (segmentsUpdated && taskId && selectedIdRef.current === taskId) {
          refreshSelectedDetail(taskId);
        }
        refreshLists(historyQuery);
      }),
    );
    unlisteners.push(
      listen('task-deleted', (e) => {
        const deletedId = (e.payload as { taskId?: string })?.taskId;
        if (deletedId && selectedIdRef.current === deletedId) {
          setSelectedId(null);
          setSegments([]);
        }
        refreshLists(historyQuery);
      }),
    );
    unlisteners.push(
      listen<{ deletedIds?: string[] }>('tasks-cleared', (e) => {
        const ids = e.payload?.deletedIds ?? [];
        if (selectedIdRef.current && ids.includes(selectedIdRef.current)) {
          setSelectedId(null);
          setSegments([]);
        }
        refreshLists(historyQuery);
      }),
    );
    unlisteners.push(
      listen('task-vad-done', () => {
        refreshLists(historyQuery);
      }),
    );
    unlisteners.push(
      listen('task-waveform', () => {
        refreshLists(historyQuery);
      }),
    );
    unlisteners.push(
      listen<{ taskId: string; state?: string; items: SegmentRecord[]; doneSegments: number; oomFallback?: boolean }>(
        'task-asr-batch',
        (e) => {
          const { taskId, state: batchState, items, doneSegments, oomFallback } = e.payload;
          setQueueTasks((prev) =>
            prev.map((t) => {
              if (t.id !== taskId) return t;
              const keepState =
                t.state === 'paused' ||
                t.state === 'cancel' ||
                t.state === 'done' ||
                batchState === 'paused' ||
                batchState === 'cancel' ||
                batchState === 'done';
              return {
                ...t,
                doneSegments,
                state: keepState ? t.state : 'asr',
              };
            }),
          );
          if (selectedIdRef.current === taskId && items.length > 0) {
            setSegments((prev) => {
              const map = new Map<number, SegmentRecord>();
              for (const s of prev) map.set(s.idx, s);
              for (const s of items) map.set(s.idx, s);
              return Array.from(map.values()).sort((a, b) => a.idx - b.idx);
            });
          }
          if (oomFallback) {
            toast('显存紧张，已自动降级为单段推理继续');
          }
        },
      ),
    );
    unlisteners.push(
      listen<{ taskId: string; noSpeech?: boolean; archived?: boolean; savedPaths?: string[] }>('task-completed', (e) => {
        refreshLists(historyQuery);
        if (e.payload.archived) {
          setHistoryBump(false);
          if (bumpTimer.current) window.clearTimeout(bumpTimer.current);
          window.requestAnimationFrame(() => setHistoryBump(true));
          bumpTimer.current = window.setTimeout(() => setHistoryBump(false), 600);
        }
        if (e.payload.noSpeech) {
          toast('已完成检测，未发现人声，已移入历史记录');
        } else if (e.payload.savedPaths && e.payload.savedPaths.length > 0) {
          toast(`转录完成，已自动保存 ${e.payload.savedPaths.length} 个文件并移入历史记录`);
        } else {
          toast('转录完成，已自动移入历史记录');
        }
      }),
    );
    unlisteners.push(
      listen<DownloadProgressPayload>('download-progress', (e) => {
        const p = e.payload;
        setDlProgress((prev) => ({ ...prev, [p.repo]: p }));
      }),
    );
    unlisteners.push(
      listen<{ ok: boolean; cancelled?: boolean; message?: string; downloadedModelIds?: string[] }>(
        'download-finished',
        (e) => {
          setDownloading(false);
          if (e.payload.ok) {
            toast('模型下载完成，已自动保存路径配置');
            runPreflight(true);
          } else if (e.payload.cancelled) {
            toast('模型下载已暂停');
          } else {
            toast(`模型下载失败：${e.payload.message ?? '请检查网络'}`);
          }
        },
      ),
    );
    unlisteners.push(
      listen('request-quit-confirm', () => {
        setConfirmDialog({
          title: '退出声印？',
          message: '当前仍有进行中的任务或模型下载，退出后任务将暂停并自动释放显存。',
          confirmLabel: '退出并释放显存',
          danger: true,
          onConfirm: () => api.quitApp(),
        });
      }),
    );

    // Native drag & drop
    const unDrag = getCurrentWebview().onDragDropEvent(async (event) => {
      if (event.payload.type === 'enter' || event.payload.type === 'over') {
        setDragging(true);
      } else if (event.payload.type === 'leave') {
        setDragging(false);
      } else if (event.payload.type === 'drop') {
        setDragging(false);
        const paths = event.payload.paths;
        if (paths.length > 0) {
          try {
            const added = await api.enqueuePaths(paths);
            toast(`已加入 ${added.length} 个任务并自动开始识别`);
          } catch (err) {
            toast(String(err));
          }
        }
      }
    });
    unlisteners.push(unDrag);

    return () => {
      unlisteners.forEach((p) => p.then((fn) => fn()).catch(() => {}));
    };
  }, [historyQuery, refreshLists, runPreflight, toast]);

  const handleEnqueuePaths = async (paths: string[]) => {
    try {
      const added = await api.enqueuePaths(paths);
      toast(`已加入 ${added.length} 个任务`);
    } catch (e) {
      toast(String(e));
    }
  };

  const handleSaveConfig = async (next: AppConfig) => {
    try {
      const saved = await api.saveConfig(next);
      setConfig(saved);
      applyTheme(saved.theme);
    } catch (e) {
      toast(e instanceof Error ? e.message : String(e));
      throw e;
    }
  };

  const handleToggleMemory = async () => {
    if (modelState.status === 'ready') {
      setQueueTasks((prev) =>
        prev.map((t) =>
          t.state === 'audio' || t.state === 'vad' || t.state === 'asr'
            ? { ...t, state: 'paused' }
            : t,
        ),
      );
      await api.releaseVram();
      await refreshLists(historyQuery);
      toast('显存已释放');
      return;
    }
    const report = preflight ?? (await runPreflight(true));
    if (!report?.allOk) {
      setModal('health');
      return;
    }
    if (!report.models.ready) {
      setDlTargetModelId(null);
      setModal('download');
      return;
    }
    try {
      await api.loadModel();
      toast(`${getModelSpec(config.modelId).name} 已加载 · CUDA 就绪`);
    } catch (e) {
      toast(String(e));
    }
  };

  const openDownloadForModel = (modelId: ModelId | null) => {
    setDlTargetModelId(modelId);
    setModal('download');
  };

  const isModelReady = (id: ModelId) =>
    Boolean(preflight?.models.availableModels?.find((m) => m.id === id)?.ready);

  const performSwitchModel = async (
    targetId: ModelId,
    pauseDownload: boolean,
    modeHint: 'asr' | 'vad' | 'audio' | 'idle',
  ) => {
    const spec = getModelSpec(targetId);
    // Provide instant feedback instead of leaving stale green indicator during unload/swap
    if (modeHint === 'vad') {
      setModelState((prev) => ({
        ...prev,
        status: 'loading',
        message: `切片完成后将切换至 ${spec.name}…`,
      }));
    } else {
      setModelState((prev) => ({
        ...prev,
        status: 'unloading',
        message: `正在切换至 ${spec.name}…`,
      }));
    }
    // Only mark ASR tasks paused optimistically; audio/vad tasks continue seamlessly
    if (modeHint === 'asr') {
      setQueueTasks((prev) =>
        prev.map((t) => (t.state === 'asr' ? { ...t, state: 'paused' } : t)),
      );
    }
    try {
      const outcome = await api.switchModel(targetId, pauseDownload, pauseDownload);
      await refreshLists(historyQuery);
      if (outcome === 'deferred_audio') {
        toast(`已切换至 ${spec.name}，抽音完成后将使用新模型识别`);
      } else if (outcome === 'deferred_vad') {
        toast(`已切换至 ${spec.name}，切片完成后将自动切换并识别`);
      } else {
        toast(pauseDownload ? `已暂停下载并切换至 ${spec.name}` : `已切换至 ${spec.name}`);
      }
    } catch (e) {
      await refreshLists(historyQuery);
      toast(String(e));
    }
  };

  const requestSwitchModel = (targetId: ModelId) => {
    const spec = getModelSpec(targetId);
    if (!isModelReady(targetId)) {
      openDownloadForModel(targetId);
      return;
    }
    if (downloading) {
      const activeRepos = modelState.downloadRepos;
      const names = activeRepos.map(repoDisplayName).join('、') || '模型';
      const pct = activeRepos.length
        ? Math.round(
            activeRepos.reduce((acc, r) => acc + (dlProgress[r]?.percent ?? 0), 0) /
              activeRepos.length,
          )
        : 0;
      setConfirmDialog({
        title: '暂停模型下载',
        message: `正在下载 ${names}，当前进度 ${pct}%。切换至 ${spec.name} 将暂停下载，已下载部分支持断点续传。`,
        confirmLabel: '暂停下载并切换',
        onConfirm: async () => {
          setDownloading(false);
          await performSwitchModel(targetId, true, 'idle');
        },
      });
      return;
    }
    if (targetId === config.modelId) return;
    const activeAsr = queueTasks.some((t) => t.state === 'asr');
    if (activeAsr) {
      setConfirmDialog({
        title: '切换识别模型',
        message: `当前任务正在转录，切换至 ${spec.name} 将暂停该任务并重启推理进程以释放显存。已识别进度将保留，新模型加载完成后保持暂停。`,
        confirmLabel: '暂停并切换',
        onConfirm: () => performSwitchModel(targetId, false, 'asr'),
      });
      return;
    }
    const activeVad = queueTasks.some((t) => t.state === 'vad');
    const activeAudio = queueTasks.some((t) => t.state === 'audio');
    void performSwitchModel(targetId, false, activeVad ? 'vad' : activeAudio ? 'audio' : 'idle');
  };

  const handlePauseResume = async (t: TaskRecord) => {
    if (
      t.state === 'paused' &&
      t.doneSegments > 0 &&
      t.modelId &&
      t.modelId !== config.modelId
    ) {
      const orig = getModelSpec(t.modelId);
      const cur = getModelSpec(config.modelId);
      setConfirmDialog({
        title: '模型已变更',
        message: `该任务已有 ${t.doneSegments} / ${t.totalSegments} 段由 ${orig.name} 识别，当前模型为 ${cur.name}。`,
        choices: [
          {
            label: `用 ${cur.name} 从头重跑`,
            desc: '复用音频与 VAD 缓存，清空已识别内容，保证全文出自同一模型',
            primary: true,
            onClick: async () => {
              setConfirmDialog(null);
              try {
                setAudioProgressMap((prev) => ({ ...prev, [t.id]: 0 }));
                await api.resumeTaskWithStrategy(t.id, 'rerun_new');
                setSegments([]);
                await refreshLists(historyQuery);
                toast(`已复用缓存，用 ${cur.name} 从头重跑`);
              } catch (e) {
                toast(String(e));
              }
            },
          },
          {
            label: `用 ${cur.name} 续跑剩余段`,
            desc: `保留前 ${t.doneSegments} 段结果，使用当前模型识别剩余内容`,
            onClick: async () => {
              setConfirmDialog(null);
              try {
                await api.resumeTaskWithStrategy(t.id, 'continue_new');
                await refreshLists(historyQuery);
                toast(`继续用 ${cur.name} 识别剩余段`);
              } catch (e) {
                toast(String(e));
              }
            },
          },
          {
            label: `切回 ${orig.name} 继续`,
            desc: `加载原模型并从第 ${t.doneSegments} 段断点继续`,
            onClick: async () => {
              setConfirmDialog(null);
              if (!isModelReady(orig.id)) {
                openDownloadForModel(orig.id);
                return;
              }
              try {
                await api.resumeTaskWithStrategy(t.id, 'switch_back');
                await refreshLists(historyQuery);
                toast(`已切回 ${orig.name} 并继续转录`);
              } catch (e) {
                toast(String(e));
              }
            },
          },
        ],
      });
      return;
    }

    try {
      const next = await api.pauseOrResumeTask(t.id);
      await refreshLists(historyQuery);
      toast(next === 'paused' ? '转录已暂停，保留当前进度' : '继续从断点转录');
    } catch (e) {
      toast(String(e));
    }
  };

  const handleRerunWithCurrentModel = async (t: TaskRecord) => {
    try {
      await api.rerunWithCurrentModel(t.id);
      toast(`已复用音频与 VAD 缓存，使用 ${getModelSpec(config.modelId).name} 重新识别`);
    } catch (e) {
      toast(String(e));
    }
  };

  const handleOpenSettings = async () => {
    const outcome = await api.getConfig(true);
    setConfig(outcome.config);
    applyTheme(outcome.config.theme);
    if (outcome.error) toast(outcome.error);
    setModal('settings');
  };

  const handleExport = async (task: TaskRecord, format: ExportFormat, targetPath: string) => {
    try {
      await api.exportTaskToPath(task.id, format, targetPath);
      toast(`已导出：${targetPath}`);
    } catch (e) {
      toast(String(e));
    }
  };

  const handleRequeueTask = async (t: TaskRecord) => {
    try {
      setAudioProgressMap((prev) => ({ ...prev, [t.id]: 0 }));
      const res = await api.requeueTask(t.id);
      setHistoryOn(false);
      setSelectedId(t.id);
      setSegments([]);
      await refreshLists(historyQuery);
      toast(
        res.reusedCache
          ? '已复用音频/VAD 缓存，从第 0 段重新识别'
          : '已原地重新加入队首，等待开始识别',
      );
    } catch (e) {
      toast(String(e));
    }
  };

  const handleDeleteTask = async (t: TaskRecord) => {
    const needConfirm =
      t.isArchived ||
      t.state === 'done' ||
      (t.state === 'paused' && (t.doneSegments > 0 || t.charCount > 0));
    const exec = async () => {
      try {
        await api.deleteTask(t.id, true);
        toast(t.isArchived ? '已删除历史记录' : '已从队列移除');
      } catch (e) {
        toast(String(e));
      }
    };
    if (!needConfirm) {
      await exec();
      return;
    }
    setConfirmDialog({
      title: t.isArchived ? '删除历史记录？' : '删除已暂停的任务？',
      message: t.isArchived
        ? `确认删除「${t.fileName}」？仅删除软件内的转写记录与临时缓存，不会删除已导出到磁盘的文件。`
        : `「${t.fileName}」已识别部分文字，删除后进度将清空，且不会影响已导出到磁盘的文件。`,
      confirmLabel: '确认删除',
      danger: true,
      onConfirm: exec,
    });
  };

  const handleStartAll = async () => {
    try {
      const count = await api.startAllQueueTasks();
      if (count > 0) {
        await refreshLists(historyQuery);
        toast(`已将 ${count} 个任务加入队列并按顺序开始`);
      }
    } catch (e) {
      toast(String(e));
    }
  };

  const handleCancelAll = async () => {
    try {
      const count = await api.cancelAllQueueTasks();
      if (count > 0) {
        await refreshLists(historyQuery);
        toast(`已取消 ${count} 个任务，可随时点击「重新开始」`);
      }
    } catch (e) {
      toast(String(e));
    }
  };

  const handleClearStopped = async () => {
    try {
      const ids = await api.clearStoppedQueueTasks();
      if (ids.length > 0) {
        toast(`已清除 ${ids.length} 条已取消 / 失败任务`);
      }
    } catch (e) {
      toast(String(e));
    }
  };

  const handleClearQueue = () => {
    const activeOrWait = queueTasks.filter(
      (t) => t.state === 'audio' || t.state === 'vad' || t.state === 'asr' || t.state === 'wait',
    ).length;
    setConfirmDialog({
      title: '清空当前队列？',
      message: `将移除当前队列中的 ${queueTasks.length} 个任务${activeOrWait > 0 ? `，其中 ${activeOrWait} 个进行中或排队中任务将立即中止` : ''}。已归档到「历史记录」的完成结果与已导出到磁盘的文件不受影响。`,
      confirmLabel: '清空队列',
      danger: true,
      onConfirm: async () => {
        try {
          await api.clearQueue();
          toast('已清空当前队列');
        } catch (e) {
          toast(String(e));
        }
      },
    });
  };

  const handleClearHistory = () => {
    setConfirmDialog({
      title: '清空所有历史记录？',
      message: `将清空软件内的 ${historyTasks.length} 条历史转写记录。仅删除软件内记录与临时缓存，不会删除已自动保存或手动导出到磁盘的 .txt / .srt / .md 文件。`,
      confirmLabel: '清空历史',
      danger: true,
      onConfirm: async () => {
        try {
          await api.clearHistory();
          toast('已清空历史记录');
        } catch (e) {
          toast(String(e));
        }
      },
    });
  };

  const currentTask =
    (historyOn ? historyTasks : queueTasks).find((t) => t.id === selectedId) ??
    queueTasks.find((t) => t.id === selectedId) ??
    historyTasks.find((t) => t.id === selectedId) ??
    null;

  return (
    <div className={`window-shell${maximized ? ' maximized' : ''}`}>
      <TitleBar onOpenSettings={handleOpenSettings} onMaximizedChange={setMaximized} />

      <main className="work">
        <aside className="left-pane">
          <DropZone onPathsSelected={handleEnqueuePaths} />
          <TaskList
            queueTasks={queueTasks}
            historyTasks={historyTasks}
            historyOn={historyOn}
            selectedId={selectedId}
            historyQuery={historyQuery}
            historyBump={historyBump}
            audioProgressMap={audioProgressMap}
            modelState={modelState}
            onTabChange={(h) => setHistoryOn(h)}
            onHistoryQueryChange={setHistoryQuery}
            onSelect={setSelectedId}
            onPrioritize={async (t) => {
              await api.prioritizeTask(t.id);
              await refreshLists(historyQuery);
              toast('已置顶任务');
            }}
            onReorderQueue={async (taskIds) => {
              setQueueTasks((prev) => {
                const map = new Map(prev.map((t) => [t.id, t]));
                const ordered = taskIds.map((id) => map.get(id)).filter((x): x is TaskRecord => Boolean(x));
                const seen = new Set(ordered.map((x) => x.id));
                const rest = prev.filter((x) => !seen.has(x.id));
                return [...ordered, ...rest];
              });
              try {
                await api.reorderQueueTasks(taskIds);
                toast('已更新队列顺序');
              } catch (e) {
                await refreshLists(historyQuery);
                toast(`调整队列顺序失败：${String(e)}`);
              }
            }}
            onPauseResume={handlePauseResume}
            onRequeue={handleRequeueTask}
            onCancel={async (t) => {
              await api.cancelTask(t.id);
              await refreshLists(historyQuery);
              toast('已取消任务，可随时点击「重新开始」');
            }}
            onRerun={async (t) => {
              if (!getModelSpec(config.modelId).supportsHotwords) {
                toast(`当前模型 ${getModelSpec(config.modelId).name} 不支持热词`);
                return;
              }
              const words = t.hotwords ?? [];
              await api.rerunWithHotwords(t.id, words);
              toast('已新建热词重跑任务');
            }}
            onRerunModel={handleRerunWithCurrentModel}
            onOpenFolder={async (t) => {
              try {
                await api.openPathInShell(t.sourceDir);
              } catch (e) {
                toast(String(e));
              }
            }}
            onArchive={async (t, archived) => {
              await api.archiveTask(t.id, archived);
              await refreshLists(historyQuery);
              toast(archived ? '已移入历史记录' : '已移回当前队列');
            }}
            onDelete={handleDeleteTask}
            onStartAll={handleStartAll}
            onCancelAll={handleCancelAll}
            onClearStopped={handleClearStopped}
            onClearQueue={handleClearQueue}
            onClearHistory={handleClearHistory}
          />
        </aside>

        <ResultPane
          task={currentTask}
          segments={segments}
          audioProgress={currentTask ? (audioProgressMap[currentTask.id] ?? 0) : 0}
          modelState={modelState}
          config={config}
          onSaveConfig={handleSaveConfig}
          onUpdateTaskHotwords={async (t, words) => {
            await api.updateTaskHotwords(t.id, words);
            setQueueTasks((prev) => prev.map((x) => (x.id === t.id ? { ...x, hotwords: words } : x)));
            setHistoryTasks((prev) => prev.map((x) => (x.id === t.id ? { ...x, hotwords: words } : x)));
          }}
          onUpdateSegment={async (idx, text) => {
            if (!currentTask) return;
            const newCount = await api.updateSegmentText(currentTask.id, idx, text);
            setSegments((prev) => prev.map((s) => (s.idx === idx ? { ...s, editedText: text } : s)));
            setQueueTasks((prev) => prev.map((t) => (t.id === currentTask.id ? { ...t, charCount: newCount } : t)));
            setHistoryTasks((prev) => prev.map((t) => (t.id === currentTask.id ? { ...t, charCount: newCount } : t)));
          }}
          onPauseResume={handlePauseResume}
          onRequeue={handleRequeueTask}
          onCancel={async (t) => {
            await api.cancelTask(t.id);
            await refreshLists(historyQuery);
            toast('已取消任务，可随时点击「重新开始」');
          }}
          onDelete={handleDeleteTask}
          onPrioritize={async (t) => {
            await api.prioritizeTask(t.id);
            await refreshLists(historyQuery);
            toast('已置顶任务');
          }}
          onRerunWithHotwords={async (t, words) => {
            try {
              await api.rerunWithHotwords(t.id, words);
              toast(`已应用 ${words.length} 个热词并新建重跑任务`);
            } catch (e) {
              toast(String(e));
            }
          }}
          onSwitchModel={requestSwitchModel}
          onExport={handleExport}
          onToast={toast}
        />
      </main>

      <StatusBar
        config={config}
        gpu={gpu}
        modelState={modelState}
        preflight={preflight}
        downloading={downloading}
        dlProgress={dlProgress}
        onSwitchModel={requestSwitchModel}
        onDownloadModel={openDownloadForModel}
        onToggleMemory={handleToggleMemory}
        onOpenHealth={() => {
          setModal('health');
          runPreflight(true);
        }}
        onSaveConfig={handleSaveConfig}
        onToast={toast}
      />

      {dragging && (
        <div className="drag-mask">
          <Icon name="upload" />
          <h2>松开即可加入转录队列</h2>
          <span>支持多个音视频文件和文件夹</span>
        </div>
      )}

      {modal === 'health' && (
        <HealthModal
          report={preflight}
          checking={checking}
          onRecheck={() => {
            runPreflight(true).then((r) => {
              if (r?.allOk) toast(`环境检测完成 · ${r.passed}/${r.total} 全部通过`);
            });
          }}
          onOpenDownload={() => openDownloadForModel(null)}
          onClose={() => setModal('none')}
          onToast={toast}
        />
      )}

      {modal === 'download' && (
        <DownloadModal
          report={preflight}
          initialDir={config.modelsDir}
          initialTargetModelId={dlTargetModelId}
          downloading={downloading}
          progress={dlProgress}
          onStartDownload={async (dir, modelIds) => {
            setDownloading(true);
            setDlProgress({});
            try {
              await api.startModelDownload(dir, modelIds);
            } catch (e) {
              setDownloading(false);
              toast(String(e));
            }
          }}
          onPauseDownload={async () => {
            await api.pauseModelDownload();
            setDownloading(false);
          }}
          onUseCache={async (dir) => {
            try {
              const saved = await api.useDetectedModelCache(dir);
              setConfig(saved);
              toast('已直接复用本机 ModelScope 缓存');
              await runPreflight(false);
            } catch (e) {
              toast(String(e));
            }
          }}
          onOpenHealth={() => setModal('health')}
          onClose={() => setModal('none')}
        />
      )}

      {modal === 'settings' && (
        <SettingsDrawer
          config={config}
          preflight={preflight}
          checking={checking}
          downloading={downloading}
          downloadRepos={modelState.downloadRepos}
          dlProgress={dlProgress}
          onSave={async (next) => {
            const prevModel = config.modelId;
            await handleSaveConfig({ ...next, modelId: prevModel });
            setModal('none');
            toast('设置已保存');
            if (next.modelId !== prevModel) {
              requestSwitchModel(next.modelId);
            } else {
              runPreflight(false);
            }
          }}
          onDownloadModel={(modelId) => {
            openDownloadForModel(modelId);
          }}
          onRedetect={() => {
            runPreflight(true).then((r) => {
              if (r) toast(`重新探测完成 · ${r.passed}/${r.total}`);
            });
          }}
          onToast={toast}
          onCancel={() => setModal('none')}
        />
      )}

      {confirmDialog && (
        <ConfirmModal
          title={confirmDialog.title}
          message={confirmDialog.message}
          confirmLabel={confirmDialog.confirmLabel}
          danger={confirmDialog.danger}
          choices={confirmDialog.choices}
          onConfirm={async () => {
            const action = confirmDialog.onConfirm;
            setConfirmDialog(null);
            if (action) await action();
          }}
          onCancel={() => setConfirmDialog(null)}
        />
      )}

      {toastMsg && <div className="toast" role="status">{toastMsg}</div>}
    </div>
  );
};
