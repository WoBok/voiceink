import React, { useCallback, useEffect, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { api } from './services/tauri';
import type {
  AppConfig,
  DownloadProgressPayload,
  ExportFormat,
  GpuTelemetry,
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
import { ConfirmModal } from './components/ConfirmModal';
import { Icon } from './components/Icons';

const DEFAULT_CONFIG: AppConfig = {
  version: 1,
  loadPolicy: 'lazy',
  idleUnloadMinutes: 10,
  batchProfile: 'balanced',
  globalHotwords: '',
  autoSave: true,
  autoSaveFormats: ['txt'],
  saveMode: 'source',
  outputDir: '',
  theme: 'light',
  closeBehavior: 'quit',
  modelsDir: '',
  pythonPath: '',
  ffmpegPath: '',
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
  const [modal, setModal] = useState<'none' | 'health' | 'download' | 'settings' | 'quit'>('none');
  const [downloading, setDownloading] = useState(false);
  const [dlProgress, setDlProgress] = useState<[DownloadProgressPayload | null, DownloadProgressPayload | null]>([
    null,
    null,
  ]);
  const [toastMsg, setToastMsg] = useState('');
  const toastTimer = useRef<number | null>(null);

  const selectedIdRef = useRef<string | null>(null);
  selectedIdRef.current = selectedId;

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
      if (!selectedIdRef.current && q.length > 0) {
        setSelectedId(q[0].id);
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
    setChecking(true);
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
    }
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
      listen('task-updated', () => {
        refreshLists(historyQuery);
      }),
    );
    unlisteners.push(
      listen('task-deleted', (e) => {
        const deletedId = (e.payload as { taskId?: string })?.taskId;
        refreshLists(historyQuery);
        if (deletedId && selectedIdRef.current === deletedId) {
          setSelectedId(null);
          setSegments([]);
        }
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
      listen<{ taskId: string; items: SegmentRecord[]; doneSegments: number; oomFallback?: boolean }>(
        'task-asr-batch',
        (e) => {
          const { taskId, items, doneSegments, oomFallback } = e.payload;
          setQueueTasks((prev) =>
            prev.map((t) =>
              t.id === taskId ? { ...t, doneSegments, state: 'asr' } : t,
            ),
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
      listen<{ taskId: string; noSpeech?: boolean; savedPaths?: string[] }>('task-completed', (e) => {
        refreshLists(historyQuery);
        if (e.payload.noSpeech) {
          toast('已完成检测（未发现人声）');
        } else if (e.payload.savedPaths && e.payload.savedPaths.length > 0) {
          toast(`转录完成，已自动保存 ${e.payload.savedPaths.length} 个文件`);
        } else {
          toast('转录完成');
        }
      }),
    );
    unlisteners.push(
      listen<DownloadProgressPayload>('download-progress', (e) => {
        const p = e.payload;
        setDlProgress((prev) => {
          const next: [DownloadProgressPayload | null, DownloadProgressPayload | null] = [prev[0], prev[1]];
          next[p.repoIndex === 1 ? 1 : 0] = p;
          return next;
        });
      }),
    );
    unlisteners.push(
      listen<{ ok: boolean; cancelled?: boolean; message?: string }>('download-finished', (e) => {
        setDownloading(false);
        if (e.payload.ok) {
          toast('模型下载完成，已自动保存路径配置');
          runPreflight(true);
        } else if (e.payload.cancelled) {
          toast('模型下载已暂停');
        } else {
          toast(`模型下载失败：${e.payload.message ?? '请检查网络'}`);
        }
      }),
    );
    unlisteners.push(
      listen('request-quit-confirm', () => {
        setModal('quit');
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
      await api.releaseVram();
      toast('显存已释放');
      return;
    }
    const report = preflight ?? (await runPreflight(true));
    if (!report?.allOk) {
      setModal('health');
      return;
    }
    if (!report.models.ready) {
      setModal('download');
      return;
    }
    try {
      await api.loadModel();
      toast('Fun-ASR-Nano-2512 已加载 · CUDA 就绪');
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
            audioProgressMap={audioProgressMap}
            onTabChange={(h) => setHistoryOn(h)}
            onHistoryQueryChange={setHistoryQuery}
            onSelect={setSelectedId}
            onPrioritize={async (t) => {
              await api.prioritizeTask(t.id);
              toast('已置顶任务');
            }}
            onCancel={async (t) => {
              await api.cancelTask(t.id);
              toast('已取消任务');
            }}
            onRerun={async (t) => {
              const words = t.hotwords ?? [];
              await api.rerunWithHotwords(t.id, words);
              toast('已新建热词重跑任务');
            }}
            onOpenFolder={async (t) => {
              try {
                await api.openPathInShell(t.sourceDir);
              } catch (e) {
                toast(String(e));
              }
            }}
            onArchive={async (t, archived) => {
              await api.archiveTask(t.id, archived);
              toast(archived ? '已移入历史记录' : '已移回当前队列');
            }}
            onDelete={async (t) => {
              await api.deleteTask(t.id, true);
              toast('已删除记录');
            }}
          />
        </aside>

        <ResultPane
          task={currentTask}
          segments={segments}
          audioProgress={currentTask ? (audioProgressMap[currentTask.id] ?? 0) : 0}
          globalHotwords={config.globalHotwords}
          onUpdateSegment={async (idx, text) => {
            if (!currentTask) return;
            const newCount = await api.updateSegmentText(currentTask.id, idx, text);
            setSegments((prev) => prev.map((s) => (s.idx === idx ? { ...s, editedText: text } : s)));
            setQueueTasks((prev) => prev.map((t) => (t.id === currentTask.id ? { ...t, charCount: newCount } : t)));
            setHistoryTasks((prev) => prev.map((t) => (t.id === currentTask.id ? { ...t, charCount: newCount } : t)));
          }}
          onPauseResume={async (t) => {
            await api.pauseOrResumeTask(t.id);
          }}
          onRerunWithHotwords={async (t, words) => {
            await api.rerunWithHotwords(t.id, words);
            toast(`已应用 ${words.length} 个热词并新建重跑任务`);
          }}
          onExport={handleExport}
          onToast={toast}
        />
      </main>

      <StatusBar
        config={config}
        gpu={gpu}
        modelState={modelState}
        preflight={preflight}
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
          onOpenDownload={() => setModal('download')}
          onClose={() => setModal('none')}
          onToast={toast}
        />
      )}

      {modal === 'download' && (
        <DownloadModal
          report={preflight}
          initialDir={config.modelsDir}
          downloading={downloading}
          progress={dlProgress}
          onStartDownload={async (dir) => {
            setDownloading(true);
            setDlProgress([null, null]);
            try {
              await api.startModelDownload(dir);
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
          onSave={async (next) => {
            await handleSaveConfig(next);
            setModal('none');
            toast('设置已保存');
            runPreflight(false);
          }}
          onRedetect={() => {
            runPreflight(true).then((r) => {
              if (r) toast(`重新探测完成 · ${r.passed}/${r.total}`);
            });
          }}
          onCancel={() => setModal('none')}
        />
      )}

      {modal === 'quit' && (
        <ConfirmModal
          title="退出声印？"
          message="当前仍有进行中的任务或模型下载，退出后任务将暂停并自动释放显存。"
          confirmLabel="退出并释放显存"
          danger
          onConfirm={() => api.quitApp()}
          onCancel={() => setModal('none')}
        />
      )}

      {toastMsg && <div className="toast" role="status">{toastMsg}</div>}
    </div>
  );
};
