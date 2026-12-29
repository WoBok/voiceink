import React, { useMemo, useState } from 'react';
import { open } from '@tauri-apps/plugin-dialog';
import { MODEL_LIST, VAD_REPO_ID, getModelSpec } from '../constants/models';
import type { DownloadProgressPayload, ModelId, PreflightReport } from '../types/ipc';
import { formatBytes } from '../utils/format';
import { Icon } from './Icons';

interface DownloadModalProps {
  report: PreflightReport | null;
  initialDir: string;
  initialTargetModelId: ModelId | null;
  downloading: boolean;
  progress: Record<string, DownloadProgressPayload>;
  onStartDownload: (dir: string, modelIds: ModelId[]) => void;
  onPauseDownload: () => void;
  onUseCache: (dir: string) => void;
  onOpenHealth: () => void;
  onClose: () => void;
}

export const DownloadModal: React.FC<DownloadModalProps> = ({
  report,
  initialDir,
  initialTargetModelId,
  downloading,
  progress,
  onStartDownload,
  onPauseDownload,
  onUseCache,
  onOpenHealth,
  onClose,
}) => {
  const [targetDir, setTargetDir] = useState(initialDir);
  const [errorMsg, setErrorMsg] = useState('');
  const [picked, setPicked] = useState<Record<ModelId, boolean>>(() => {
    if (initialTargetModelId) {
      return {
        'fun-asr-nano': initialTargetModelId === 'fun-asr-nano',
        'sensevoice-small': initialTargetModelId === 'sensevoice-small',
      };
    }
    return {
      'fun-asr-nano': true,
      'sensevoice-small': false,
    };
  });

  const isSingleAddOn = Boolean(initialTargetModelId && report?.models.vadReady);
  const targetSpec = initialTargetModelId ? getModelSpec(initialTargetModelId) : null;

  const isRepoAlreadyReady = (repoId: string) => {
    if (repoId === VAD_REPO_ID) return Boolean(report?.models.vadReady);
    const entry = report?.models.availableModels?.find((m) => m.repoId === repoId);
    return Boolean(entry?.ready);
  };

  const selectedIds = useMemo(
    () => MODEL_LIST.filter((m) => picked[m.id]).map((m) => m.id),
    [picked],
  );

  const allSelectedDone = useMemo(() => {
    if (downloading) return false;
    if (isSingleAddOn && targetSpec) {
      return isRepoAlreadyReady(targetSpec.repoId) || progress[targetSpec.repoId]?.status === 'done';
    }
    if (!selectedIds.length) return false;
    const vadOk = isRepoAlreadyReady(VAD_REPO_ID) || progress[VAD_REPO_ID]?.status === 'done';
    const asrOk = selectedIds.every((id) => {
      const repo = getModelSpec(id).repoId;
      return isRepoAlreadyReady(repo) || progress[repo]?.status === 'done';
    });
    return vadOk && asrOk;
  }, [downloading, isSingleAddOn, targetSpec, selectedIds, report, progress]);

  const handleBrowse = async () => {
    const selected = await open({ directory: true, multiple: false, title: '选择模型保存目录' });
    if (typeof selected === 'string' && selected) {
      setTargetDir(selected);
      setErrorMsg('');
    }
  };

  const handleStart = () => {
    if (downloading) {
      onPauseDownload();
      return;
    }
    if (selectedIds.length === 0) {
      setErrorMsg('请至少选择一个识别模型');
      return;
    }
    if (!targetDir.trim()) {
      setErrorMsg('请先选择模型保存目录');
      return;
    }
    setErrorMsg('');
    onStartDownload(targetDir.trim(), selectedIds);
  };

  const renderProgressText = (repoId: string, selected: boolean) => {
    if (isRepoAlreadyReady(repoId)) return { text: '已就绪 · 共用', cls: 'good' };
    if (!selected) return { text: '未选择', cls: 'muted' };
    const p = progress[repoId];
    if (p?.status === 'done') return { text: '已完成', cls: 'good' };
    if (p?.status === 'downloading') {
      const pct = Math.round(p.percent ?? 0);
      return {
        text:
          p.totalBytes > 0
            ? `${formatBytes(p.downloadedBytes)} / ${formatBytes(p.totalBytes)} · ${pct}%`
            : `已下载 ${formatBytes(p.downloadedBytes)}`,
        cls: 'blue',
      };
    }
    return { text: downloading ? '准备中…' : '等待下载', cls: 'blue' };
  };

  const renderProgressPct = (repoId: string) => {
    if (isRepoAlreadyReady(repoId) || progress[repoId]?.status === 'done') return 100;
    return Math.round(progress[repoId]?.percent ?? 0);
  };

  const visibleModels = isSingleAddOn && targetSpec ? [targetSpec] : MODEL_LIST;

  return (
    <div className="backdrop" onClick={onClose}>
      <div className="dialog-card" onClick={(e) => e.stopPropagation()}>
        <div className="row spaced dialog-top">
          <h2>
            {allSelectedDone
              ? '模型下载完成'
              : isSingleAddOn && targetSpec
                ? `下载模型 · ${targetSpec.name}`
                : '首次模型下载'}
          </h2>
          <button type="button" className="ico" aria-label="关闭" onClick={onClose}>
            <Icon name="close" />
          </button>
        </div>

        <div className="od-stack dialog-body">
          <div className="notice pass">
            <Icon name="ok" />
            <strong className="grow">
              环境体检 {report?.passed ?? 5}/{report?.total ?? 5} 全部通过
            </strong>
            <button type="button" className="link-btn" onClick={onOpenHealth}>
              查看详情
            </button>
          </div>

          {!allSelectedDone && !isSingleAddOn && report?.models.detectedCacheDir && (
            <div className="notice" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
              <div className="od-field grow">
                <b>检测到本机已有 ModelScope 模型缓存</b>
                <small style={{ color: 'inherit', opacity: 0.85 }}>
                  {report.models.detectedCacheDir}
                </small>
              </div>
              <button
                type="button"
                className="primary compact"
                onClick={() => onUseCache(report.models.detectedCacheDir!)}
              >
                直接复用缓存
              </button>
            </div>
          )}

          <div className="od-stack" style={{ gap: 4 }}>
            <b>{allSelectedDone ? '所选模型均已就绪' : '从 ModelScope 下载模型'}</b>
            <small>
              {isSingleAddOn
                ? '共用 fsmn-vad，无需重复下载。'
                : '默认选择精准模型，也可切换极速模型或同时下载。'}
            </small>
          </div>

          <div className="checks">
            {visibleModels.map((m) => {
              const checked = isSingleAddOn ? true : Boolean(picked[m.id]);
              const disabled = downloading || isSingleAddOn || isRepoAlreadyReady(m.repoId);
              const status = renderProgressText(m.repoId, checked);
              const pct = renderProgressPct(m.repoId);
              return (
                <div key={m.id} className="od-stack download-row">
                  <div className="spaced">
                    {isSingleAddOn ? (
                      <div className="od-field grow">
                        <b>{m.name}</b>
                        <small>
                          {m.desc} · {m.sizeLabel}
                        </small>
                      </div>
                    ) : (
                      <label className={`dl-check-row${disabled ? ' disabled' : ''}`}>
                        <input
                          type="checkbox"
                          checked={checked}
                          disabled={disabled}
                          onChange={(e) => {
                            setPicked((prev) => ({ ...prev, [m.id]: e.target.checked }));
                            setErrorMsg('');
                          }}
                        />
                        <div className="od-field">
                          <b>{m.name}</b>
                          <small>
                            {m.desc} · {m.sizeLabel}
                          </small>
                        </div>
                      </label>
                    )}
                    <span className={`${status.cls} small`}>{status.text}</span>
                  </div>
                  <div className="track">
                    <span style={{ transform: `scaleX(${pct / 100})` }} />
                  </div>
                </div>
              );
            })}

            <div className="od-stack download-row">
              <div className="spaced">
                <div className="od-field grow">
                  <b>fsmn-vad</b>
                  <small>必需 · 共用语音活动检测与切片模型</small>
                </div>
                {(() => {
                  const st = renderProgressText(VAD_REPO_ID, true);
                  return <span className={`${st.cls} small`}>{st.text}</span>;
                })()}
              </div>
              <div className="track">
                <span style={{ transform: `scaleX(${renderProgressPct(VAD_REPO_ID) / 100})` }} />
              </div>
            </div>
          </div>

          <label className="od-field" style={{ gap: 6 }}>
            <b>模型保存路径</b>
            <div className="row">
              <input
                type="text"
                className="grow"
                value={targetDir}
                disabled={downloading || isSingleAddOn}
                placeholder="未配置，请点击右侧选择目录"
                onChange={(e) => {
                  setTargetDir(e.target.value);
                  setErrorMsg('');
                }}
              />
              <button
                type="button"
                className="outline"
                disabled={downloading || isSingleAddOn}
                onClick={handleBrowse}
              >
                <Icon name="folder" />
                选择目录
              </button>
            </div>
            {errorMsg && <small className="bad">{errorMsg}</small>}
            {downloading && !errorMsg && (
              <small className="muted">关闭弹窗后下载将在后台继续。</small>
            )}
          </label>
        </div>

        <div className="row dialog-foot">
          <button type="button" className="outline" onClick={onClose}>
            关闭
          </button>
          {allSelectedDone ? (
            <button type="button" className="primary" onClick={onClose}>
              <Icon name="check" />
              返回工作台
            </button>
          ) : (
            <button type="button" className="primary" onClick={handleStart}>
              <Icon name={downloading ? 'pause' : 'download'} />
              {downloading ? '暂停下载' : '开始下载'}
            </button>
          )}
        </div>
      </div>
    </div>
  );
};
