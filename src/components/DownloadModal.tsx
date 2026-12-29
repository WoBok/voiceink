import React, { useState } from 'react';
import { open } from '@tauri-apps/plugin-dialog';
import { BRAND } from '../constants/brand';
import type { DownloadProgressPayload, PreflightReport } from '../types/ipc';
import { formatBytes } from '../utils/format';
import { Icon } from './Icons';

interface DownloadModalProps {
  report: PreflightReport | null;
  initialDir: string;
  downloading: boolean;
  progress: [DownloadProgressPayload | null, DownloadProgressPayload | null];
  onStartDownload: (dir: string) => void;
  onPauseDownload: () => void;
  onUseCache: (dir: string) => void;
  onOpenHealth: () => void;
  onClose: () => void;
}

export const DownloadModal: React.FC<DownloadModalProps> = ({
  report,
  initialDir,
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

  const allDone =
    (report?.models.ready && !downloading) ||
    (progress[0]?.status === 'done' && progress[1]?.status === 'done');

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
    if (!targetDir.trim()) {
      setErrorMsg('请先选择模型保存目录');
      return;
    }
    setErrorMsg('');
    onStartDownload(targetDir.trim());
  };

  const models = [
    { name: BRAND.asrRepo, desc: '中英混合语音识别（主模型，内置标点）', p: progress[0] },
    { name: BRAND.vadRepo, desc: '语音活动检测与切片（fsmn-vad）', p: progress[1] },
  ];

  return (
    <div className="backdrop" onClick={onClose}>
      <div className="dialog-card" onClick={(e) => e.stopPropagation()}>
        <div className="row spaced dialog-top">
          <h2>{allDone ? '模型已就绪' : '首次模型下载'}</h2>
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

          {!allDone && report?.models.detectedCacheDir && (
            <div className="notice" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
              <div className="od-field grow">
                <b>检测到本机已有完整 ModelScope 缓存</b>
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
            <b>{allDone ? '两项模型均已准备完毕' : '从魔搭社区（ModelScope）下载模型'}</b>
            <small>模型权重单独保存在您选择的目录中，下载完成后可完全离线转录。</small>
          </div>

          <div className="checks">
            {models.map((m) => {
              const pct = allDone ? 100 : Math.round(m.p?.percent ?? 0);
              const statusText = allDone
                ? '已完成'
                : m.p?.status === 'done'
                  ? '已完成'
                  : m.p?.status === 'downloading'
                    ? m.p.totalBytes > 0
                      ? `${formatBytes(m.p.downloadedBytes)} / ${formatBytes(m.p.totalBytes)} · ${pct}%`
                      : `已下载 ${formatBytes(m.p.downloadedBytes)}`
                    : downloading
                      ? '准备中…'
                      : '等待下载';
              return (
                <div key={m.name} className="od-stack download-row">
                  <div className="spaced">
                    <div className="od-field">
                      <b>{m.name}</b>
                      <small>{m.desc}</small>
                    </div>
                    <span className="blue small">{statusText}</span>
                  </div>
                  <div className="track">
                    <span style={{ transform: `scaleX(${pct / 100})` }} />
                  </div>
                </div>
              );
            })}
          </div>

          <label className="od-field" style={{ gap: 6 }}>
            <b>模型保存路径</b>
            <div className="row">
              <input
                type="text"
                className="grow"
                value={targetDir}
                disabled={downloading}
                placeholder="未配置，请点击右侧选择目录"
                onChange={(e) => {
                  setTargetDir(e.target.value);
                  setErrorMsg('');
                }}
              />
              <button type="button" className="outline" disabled={downloading} onClick={handleBrowse}>
                <Icon name="folder" />
                选择目录
              </button>
            </div>
            {errorMsg && <small className="bad">{errorMsg}</small>}
          </label>
        </div>

        <div className="row dialog-foot">
          <button type="button" className="outline" onClick={onClose}>
            关闭
          </button>
          {allDone ? (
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
