import React, { useEffect, useRef, useState } from 'react';
import { open } from '@tauri-apps/plugin-dialog';
import { MODEL_LIST, VAD_REPO_ID, getModelSpec, repoDisplayName } from '../constants/models';
import type {
  AppConfig,
  DownloadProgressPayload,
  ExportFormat,
  GpuTelemetry,
  ModelId,
  ModelLifecycleState,
  PreflightReport,
} from '../types/ipc';
import { Icon } from './Icons';

interface StatusBarProps {
  config: AppConfig;
  gpu: GpuTelemetry;
  modelState: ModelLifecycleState;
  preflight: PreflightReport | null;
  downloading: boolean;
  dlProgress: Record<string, DownloadProgressPayload>;
  onSwitchModel: (modelId: ModelId) => void;
  onDownloadModel: (modelId: ModelId) => void;
  onToggleMemory: () => void;
  onOpenHealth: () => void;
  onSaveConfig: (next: AppConfig) => Promise<void>;
  onToast: (msg: string) => void;
}

export const StatusBar: React.FC<StatusBarProps> = ({
  config,
  gpu,
  modelState,
  preflight,
  downloading,
  dlProgress,
  onSwitchModel,
  onDownloadModel,
  onToggleMemory,
  onOpenHealth,
  onSaveConfig,
  onToast,
}) => {
  const [popPos, setPopPos] = useState<{ right: number; bottom: number } | null>(null);
  const [modelPopPos, setModelPopPos] = useState<{ left: number; bottom: number } | null>(null);
  const [localSaveMode, setLocalSaveMode] = useState<'source' | 'custom'>(config.saveMode);
  const [localOutputDir, setLocalOutputDir] = useState(config.outputDir);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const popoverRef = useRef<HTMLDivElement>(null);
  const modelTriggerRef = useRef<HTMLButtonElement>(null);
  const modelPopoverRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    setLocalSaveMode(config.saveMode);
    setLocalOutputDir(config.outputDir);
  }, [config.saveMode, config.outputDir, popPos !== null]);

  useEffect(() => {
    if (!popPos && !modelPopPos) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        setPopPos(null);
        setModelPopPos(null);
      }
    };
    const onMouseDown = (e: MouseEvent) => {
      const target = e.target as Node;
      if (
        popoverRef.current?.contains(target) ||
        triggerRef.current?.contains(target) ||
        modelPopoverRef.current?.contains(target) ||
        modelTriggerRef.current?.contains(target)
      ) {
        return;
      }
      setPopPos(null);
      setModelPopPos(null);
    };
    window.addEventListener('keydown', onKey);
    window.addEventListener('mousedown', onMouseDown);
    return () => {
      window.removeEventListener('keydown', onKey);
      window.removeEventListener('mousedown', onMouseDown);
    };
  }, [popPos, modelPopPos]);

  const ready = modelState.status === 'ready';
  const loading =
    modelState.status === 'loading' ||
    modelState.status === 'unloading' ||
    modelState.status === 'downloading';

  const activeSpec = getModelSpec(config.modelId);
  const isModelReady = (id: string) =>
    Boolean(preflight?.models.availableModels?.find((m) => m.id === id)?.ready);
  const vadReady = Boolean(preflight?.models.vadReady);

  let statusText = modelState.message;
  if (downloading) {
    const activeRepos = modelState.downloadRepos;
    const names = activeRepos.map(repoDisplayName).join('、') || '模型';
    const sumPct = activeRepos.length
      ? Math.round(
          activeRepos.reduce((acc, r) => acc + (dlProgress[r]?.percent ?? 0), 0) /
            activeRepos.length,
        )
      : 0;
    statusText = `正在下载 ${names} · ${sumPct}%`;
  } else if (modelState.status === 'idle') {
    statusText = `待机 · ${activeSpec.name} · 显存已释放`;
  } else if (modelState.status === 'ready') {
    statusText = `${getModelSpec(modelState.modelId || config.modelId).name} 就绪 · CUDA`;
  }

  const usedGb = gpu.available ? gpu.usedMb / 1024 : 0;
  const totalGb = gpu.available ? Math.max(0.1, gpu.totalMb / 1024) : 1;
  const memPct = gpu.available
    ? Math.min(100, Math.round((gpu.usedMb / Math.max(1, gpu.totalMb)) * 100))
    : 0;

  const envOk = preflight ? preflight.allOk : true;
  const envLabel = !preflight
    ? '环境检测中…'
    : preflight.allOk
      ? preflight.models.ready || preflight.models.anyReady
        ? `环境正常 ${preflight.passed}/${preflight.total}`
        : `环境正常 ${preflight.passed}/${preflight.total} · 待下载模型`
      : `环境异常 ${preflight.passed}/${preflight.total} · 点击修复`;

  const locLabel = config.saveMode === 'custom' ? '指定目录' : '原目录';
  const autoLabel = config.autoSave
    ? `自动保存：${locLabel} ${config.autoSaveFormats.map((f) => `.${f}`).join(' ')}`
    : '自动保存：已关闭';

  const safeSave = async (next: AppConfig) => {
    try {
      await onSaveConfig(next);
    } catch {
      // Toast already surfaced by handleSaveConfig
    }
  };

  const toggleFormat = (fmt: ExportFormat) => {
    const exists = config.autoSaveFormats.includes(fmt);
    if (exists && config.autoSaveFormats.length === 1) {
      onToast('至少保留一种导出格式');
      return;
    }
    const next = exists
      ? config.autoSaveFormats.filter((f) => f !== fmt)
      : [...config.autoSaveFormats, fmt];
    void safeSave({ ...config, autoSaveFormats: next });
  };

  const handleSelectSaveMode = (mode: 'source' | 'custom') => {
    setLocalSaveMode(mode);
    if (mode === 'source') {
      void safeSave({ ...config, saveMode: 'source' });
      return;
    }
    const trimmed = localOutputDir.trim();
    if (trimmed) {
      void safeSave({ ...config, saveMode: 'custom', outputDir: trimmed });
    }
  };

  const commitOutputDir = () => {
    const trimmed = localOutputDir.trim();
    if (trimmed && (config.saveMode !== 'custom' || config.outputDir !== trimmed)) {
      void safeSave({ ...config, saveMode: 'custom', outputDir: trimmed });
    }
  };

  const pickOutputDir = async () => {
    try {
      const selected = await open({ directory: true, multiple: false, title: '选择默认保存目录' });
      if (typeof selected === 'string' && selected.trim()) {
        const dir = selected.trim();
        setLocalSaveMode('custom');
        setLocalOutputDir(dir);
        await safeSave({ ...config, saveMode: 'custom', outputDir: dir });
      }
    } catch (e) {
      onToast(`选择目录失败：${e instanceof Error ? e.message : String(e)}`);
    }
  };

  return (
    <>
      <footer className="row statusbar">
        <button
          ref={modelTriggerRef}
          type="button"
          className="model-trigger"
          aria-haspopup="dialog"
          title="点击切换识别模型"
          onClick={(e) => {
            setPopPos(null);
            const rect = e.currentTarget.getBoundingClientRect();
            setModelPopPos((prev) =>
              prev
                ? null
                : {
                    left: Math.max(12, Math.min(rect.left, window.innerWidth - 404)),
                    bottom: window.innerHeight - rect.top + 8,
                  },
            );
          }}
        >
          <i className={`dot${ready ? '' : loading || downloading ? ' warn' : modelState.status === 'error' ? ' fail' : ' off'}`} />
          <span>{statusText}</span>
          <Icon name="up" />
        </button>

        <span className="divider" />
        <span className="row">
          <Icon name="chip" />
          {gpu.available ? gpu.name : '无 NVIDIA GPU'}
          {gpu.available && (
            <>
              <div className="track">
                <span style={{ transform: `scaleX(${memPct / 100})` }} />
              </div>
              <span>
                {usedGb.toFixed(1)} / {totalGb.toFixed(1)} GB
              </span>
            </>
          )}
        </span>

        <div className="grow" />

        <button
          type="button"
          className="outline"
          disabled={loading}
          onClick={onToggleMemory}
        >
          <Icon name={loading ? 'spin' : ready ? 'eject' : 'bolt'} />
          {ready
            ? '释放显存'
            : modelState.status === 'loading'
              ? '加载中'
              : modelState.status === 'unloading'
                ? '释放中'
                : modelState.status === 'downloading'
                  ? '下载中'
                  : '加载模型'}
        </button>

        <span className="divider" />

        <button
          type="button"
          className={envOk ? '' : 'bad outline'}
          onClick={onOpenHealth}
        >
          <i className={`dot${!preflight ? ' warn' : envOk ? '' : ' fail'}`} />
          {envLabel}
        </button>

        <span className="divider" />

        <button
          ref={triggerRef}
          type="button"
          className="outline"
          onClick={(e) => {
            setModelPopPos(null);
            const rect = e.currentTarget.getBoundingClientRect();
            setPopPos((prev) =>
              prev
                ? null
                : {
                    right: Math.max(12, window.innerWidth - rect.right),
                    bottom: window.innerHeight - rect.top + 8,
                  },
            );
          }}
        >
          <Icon name="save" />
          {autoLabel}
          <Icon name="up" />
        </button>
      </footer>

      {modelPopPos && (
        <div
          ref={modelPopoverRef}
          className="popup modelbox"
          style={{ left: modelPopPos.left, bottom: modelPopPos.bottom }}
        >
          <div className="spaced">
            <strong>切换识别模型</strong>
            <button
              type="button"
              className="ico"
              style={{ minHeight: 24, width: 24 }}
              aria-label="关闭"
              onClick={() => setModelPopPos(null)}
            >
              <Icon name="close" />
            </button>
          </div>

          <div className="model-list">
            {MODEL_LIST.map((m) => {
              const isCur = config.modelId === m.id;
              const dl = isModelReady(m.id);
              const isDownloadingThis = downloading && modelState.downloadRepos.includes(m.repoId);
              const dlPct = Math.round(dlProgress[m.repoId]?.percent ?? 0);
              return (
                <div
                  key={m.id}
                  role="button"
                  tabIndex={0}
                  className={`model-card${isCur ? ' active' : ''}`}
                  aria-pressed={isCur}
                  onClick={() => {
                    setModelPopPos(null);
                    if (dl) onSwitchModel(m.id);
                    else if (isDownloadingThis || !downloading) onDownloadModel(m.id);
                  }}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter' || e.key === ' ') {
                      e.preventDefault();
                      setModelPopPos(null);
                      if (dl) onSwitchModel(m.id);
                      else if (isDownloadingThis || !downloading) onDownloadModel(m.id);
                    }
                  }}
                >
                  <div className="model-card-body">
                    <div className="model-card-title">
                      {m.name}
                      <span className={`model-tag${m.id === 'sensevoice-small' ? ' fast' : ''}`}>
                        {m.badge}
                      </span>
                    </div>
                    <div className="model-card-desc">{m.desc}</div>
                    <div className="model-card-meta">
                      <span>{m.langs}</span>
                      <span>·</span>
                      <span>{m.sizeLabel}</span>
                    </div>
                    {isDownloadingThis && (
                      <div className="track model-card-track" role="progressbar" aria-valuenow={dlPct} aria-valuemin={0} aria-valuemax={100}>
                        <span style={{ transform: `scaleX(${dlPct / 100})` }} />
                      </div>
                    )}
                  </div>
                  <div className="model-card-side">
                    {dl ? (
                      isCur ? (
                        <span className="current-label">
                          <Icon name="check" />
                          当前使用
                        </span>
                      ) : (
                        <span>已下载</span>
                      )
                    ) : isDownloadingThis ? (
                      <button
                        type="button"
                        className="outline dl-progress-btn"
                        title="点击查看下载进度"
                        onClick={(e) => {
                          e.stopPropagation();
                          setModelPopPos(null);
                          onDownloadModel(m.id);
                        }}
                      >
                        <Icon name="spin" />
                        下载中 {dlPct}%
                      </button>
                    ) : (
                      <button
                        type="button"
                        className="outline dl-btn"
                        disabled={downloading}
                        onClick={(e) => {
                          e.stopPropagation();
                          setModelPopPos(null);
                          onDownloadModel(m.id);
                        }}
                      >
                        <Icon name="download" />
                        下载
                      </button>
                    )}
                  </div>
                </div>
              );
            })}
          </div>

          <div className="model-foot">
            <span>共用切片模型：fsmn-vad</span>
            {downloading && modelState.downloadRepos.includes(VAD_REPO_ID) ? (
              <span className="blue">下载中 {Math.round(dlProgress[VAD_REPO_ID]?.percent ?? 0)}%</span>
            ) : (
              <span className={vadReady ? 'good' : 'muted'}>{vadReady ? '已就绪' : '待下载'}</span>
            )}
          </div>
        </div>
      )}

      {popPos && (
        <div
          ref={popoverRef}
          className="popup autosave-box"
          style={{ right: popPos.right, bottom: popPos.bottom }}
        >
          <div className="spaced">
            <strong>自动保存设置</strong>
            <button
              type="button"
              className="ico"
              style={{ minHeight: 24, width: 24 }}
              aria-label="关闭"
              onClick={() => setPopPos(null)}
            >
              <Icon name="close" />
            </button>
          </div>

          <label className="row spaced small" style={{ cursor: 'pointer' }}>
            <span>完成后自动保存</span>
            <input
              type="checkbox"
              checked={config.autoSave}
              onChange={(e) => {
                const enabled = e.target.checked;
                if (enabled && localSaveMode === 'custom' && !localOutputDir.trim()) {
                  setLocalSaveMode('source');
                  void safeSave({ ...config, autoSave: true, saveMode: 'source' });
                } else {
                  void safeSave({ ...config, autoSave: enabled });
                }
              }}
            />
          </label>

          <div className="od-field" style={{ gap: 6 }}>
            <span className="small muted">导出格式</span>
            <div className="format">
              {(['txt', 'srt', 'md'] as ExportFormat[]).map((fmt) => (
                <label key={fmt} className={config.autoSave ? '' : 'disabled'}>
                  <input
                    type="checkbox"
                    disabled={!config.autoSave}
                    checked={config.autoSaveFormats.includes(fmt)}
                    onChange={() => toggleFormat(fmt)}
                  />
                  .{fmt}
                </label>
              ))}
            </div>
          </div>

          <div className="od-field" style={{ gap: 6 }}>
            <span className="small muted">保存位置</span>
            <div className="seg">
              <button
                type="button"
                disabled={!config.autoSave}
                className={localSaveMode === 'source' ? 'active' : ''}
                aria-pressed={localSaveMode === 'source'}
                onClick={() => handleSelectSaveMode('source')}
              >
                原视频同目录
              </button>
              <button
                type="button"
                disabled={!config.autoSave}
                className={localSaveMode === 'custom' ? 'active' : ''}
                aria-pressed={localSaveMode === 'custom'}
                onClick={() => handleSelectSaveMode('custom')}
              >
                指定目录
              </button>
            </div>
          </div>

          {config.autoSave && localSaveMode === 'custom' && (
            <div className="od-field" style={{ gap: 6 }}>
              <div className="row" style={{ gap: 6 }}>
                <input
                  type="text"
                  className="grow small"
                  value={localOutputDir}
                  placeholder="请选择或输入保存目录"
                  aria-label="指定保存目录"
                  onChange={(e) => setLocalOutputDir(e.target.value)}
                  onBlur={commitOutputDir}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') {
                      e.preventDefault();
                      commitOutputDir();
                    }
                  }}
                />
                <button
                  type="button"
                  className="outline ico"
                  title="选择保存目录"
                  aria-label="选择保存目录"
                  onClick={pickOutputDir}
                >
                  <Icon name="folder" />
                </button>
              </div>
              {!localOutputDir.trim() && (
                <small className="tiny muted">请选择保存目录，选择后自动生效</small>
              )}
            </div>
          )}
        </div>
      )}
    </>
  );
};
