import React, { useEffect, useState } from 'react';
import { open } from '@tauri-apps/plugin-dialog';
import type {
  AppConfig,
  ExportFormat,
  GpuTelemetry,
  ModelLifecycleState,
  PreflightReport,
} from '../types/ipc';
import { Icon } from './Icons';

interface StatusBarProps {
  config: AppConfig;
  gpu: GpuTelemetry;
  modelState: ModelLifecycleState;
  preflight: PreflightReport | null;
  onToggleMemory: () => void;
  onOpenHealth: () => void;
  onSaveConfig: (next: AppConfig) => void;
  onToast: (msg: string) => void;
}

export const StatusBar: React.FC<StatusBarProps> = ({
  config,
  gpu,
  modelState,
  preflight,
  onToggleMemory,
  onOpenHealth,
  onSaveConfig,
  onToast,
}) => {
  const [popPos, setPopPos] = useState<{ right: number; bottom: number } | null>(null);

  useEffect(() => {
    if (!popPos) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setPopPos(null);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [popPos]);

  const ready = modelState.status === 'ready';
  const loading = modelState.status === 'loading' || modelState.status === 'unloading' || modelState.status === 'downloading';

  const usedGb = gpu.available ? gpu.usedMb / 1024 : 0;
  const totalGb = gpu.available ? Math.max(0.1, gpu.totalMb / 1024) : 1;
  const memPct = gpu.available ? Math.min(100, Math.round((gpu.usedMb / Math.max(1, gpu.totalMb)) * 100)) : 0;

  const envOk = preflight ? preflight.allOk : true;
  const envLabel = !preflight
    ? '环境检测中…'
    : preflight.allOk
      ? preflight.models.ready
        ? `环境正常 (${preflight.passed}/${preflight.total})`
        : `环境正常 (${preflight.passed}/${preflight.total}) · 待下载模型`
      : `环境异常 (${preflight.passed}/${preflight.total}) · 点击修复`;

  const locLabel = config.saveMode === 'custom' ? '指定目录' : '原目录';
  const autoLabel = config.autoSave
    ? `自动保存：${locLabel} ${config.autoSaveFormats.map((f) => `.${f}`).join(' ')}`
    : '自动保存：已关闭';

  const toggleFormat = (fmt: ExportFormat) => {
    const exists = config.autoSaveFormats.includes(fmt);
    if (exists && config.autoSaveFormats.length === 1) {
      onToast('至少保留一种导出格式');
      return;
    }
    const next = exists
      ? config.autoSaveFormats.filter((f) => f !== fmt)
      : [...config.autoSaveFormats, fmt];
    onSaveConfig({ ...config, autoSaveFormats: next });
  };

  const pickOutputDir = async () => {
    const selected = await open({ directory: true, multiple: false, title: '选择默认保存目录' });
    if (typeof selected === 'string' && selected) {
      onSaveConfig({ ...config, saveMode: 'custom', outputDir: selected });
    }
  };

  return (
    <>
      <footer className="row statusbar">
        <span className="row">
          <i className={`dot${ready ? '' : loading ? ' warn' : modelState.status === 'error' ? ' fail' : ' off'}`} />
          {modelState.message}
        </span>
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
          {ready ? '释放显存' : modelState.status === 'loading' ? '加载中' : '加载模型'}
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
          type="button"
          className="outline"
          onClick={(e) => {
            const rect = e.currentTarget.getBoundingClientRect();
            setPopPos((prev) =>
              prev ? null : { right: Math.max(12, window.innerWidth - rect.right), bottom: window.innerHeight - rect.top + 8 },
            );
          }}
        >
          <Icon name="save" />
          {autoLabel}
          <Icon name="up" />
        </button>
      </footer>

      {popPos && (
        <div
          className="popup autosave-box"
          style={{ right: popPos.right, bottom: popPos.bottom }}
        >
          <div className="spaced">
            <strong>自动保存设置</strong>
            <button type="button" className="ico" style={{ minHeight: 24, width: 24 }} onClick={() => setPopPos(null)}>
              <Icon name="close" />
            </button>
          </div>

          <label className="row spaced small" style={{ cursor: 'pointer' }}>
            <span>完成后自动保存</span>
            <input
              type="checkbox"
              checked={config.autoSave}
              onChange={(e) => onSaveConfig({ ...config, autoSave: e.target.checked })}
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
                className={config.saveMode === 'source' ? 'active' : ''}
                onClick={() => onSaveConfig({ ...config, saveMode: 'source' })}
              >
                原视频同目录
              </button>
              <button
                type="button"
                disabled={!config.autoSave}
                className={config.saveMode === 'custom' ? 'active' : ''}
                onClick={() => onSaveConfig({ ...config, saveMode: 'custom' })}
              >
                指定目录
              </button>
            </div>
          </div>

          {config.autoSave && config.saveMode === 'custom' && (
            <div className="row" style={{ gap: 6 }}>
              <input
                type="text"
                className="grow small"
                value={config.outputDir}
                placeholder="未配置，请点击右侧选择目录"
                onChange={(e) => onSaveConfig({ ...config, outputDir: e.target.value })}
              />
              <button type="button" className="outline ico" title="选择保存目录" onClick={pickOutputDir}>
                <Icon name="folder" />
              </button>
            </div>
          )}
        </div>
      )}
    </>
  );
};
