import React, { useEffect, useRef, useState } from 'react';
import type { PreflightReport } from '../types/ipc';
import { copyText } from '../utils/clipboard';
import { Icon } from './Icons';

interface HealthModalProps {
  report: PreflightReport | null;
  checking: boolean;
  onRecheck: () => void;
  onOpenDownload: () => void;
  onClose: () => void;
  onToast: (msg: string) => void;
}

export const HealthModal: React.FC<HealthModalProps> = ({
  report,
  checking,
  onRecheck,
  onOpenDownload,
  onClose,
  onToast,
}) => {
  const [copied, setCopied] = useState(false);
  const copyTimer = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimer.current) window.clearTimeout(copyTimer.current);
    };
  }, []);

  const missing = report ? !report.allOk : false;
  const noticeText = checking
    ? '正在热重载配置并检测本地环境…'
    : !report
      ? '尚未获取环境检测结果'
      : report.allOk
        ? report.models.ready
          ? `${report.passed}/${report.total} 全部通过 · 本地环境与模型已就绪`
          : `${report.passed}/${report.total} 全部通过 · 首次转录前需配置或下载模型`
        : `${report.passed}/${report.total} 通过 · 需要修复 ${report.total - report.passed} 项依赖`;

  const handleCopyPrompt = async () => {
    if (!report?.agentPrompt) {
      onToast('暂无可复制的修复提示词');
      return;
    }
    try {
      await copyText(report.agentPrompt);
      setCopied(true);
      if (copyTimer.current) window.clearTimeout(copyTimer.current);
      copyTimer.current = window.setTimeout(() => setCopied(false), 2200);
      onToast('已复制完整修复提示词，可粘贴给本地 Agent');
    } catch (e) {
      onToast(`复制失败：${e instanceof Error ? e.message : String(e)}`);
    }
  };

  return (
    <div className="backdrop" onClick={onClose}>
      <div className="dialog-card" onClick={(e) => e.stopPropagation()}>
        <div className="row spaced dialog-top">
          <h2>环境体检</h2>
          <button type="button" className="ico" aria-label="关闭" onClick={onClose}>
            <Icon name="close" />
          </button>
        </div>

        <div className="od-stack dialog-body">
          <div className={`notice${checking ? '' : missing ? ' fail' : report?.allOk ? ' pass' : ''}`}>
            <Icon name={checking ? 'spin' : missing ? 'error' : 'ok'} />
            <strong className="grow">{noticeText}</strong>
          </div>

          <div className="checks">
            {(report?.checks ?? []).map((c) => (
              <div key={c.key} className="row">
                <span className={`dot${checking ? ' warn' : !c.ok ? ' fail' : c.warn ? ' warn' : ''}`} />
                <div className="od-field grow">
                  <b>{c.title}</b>
                  <small className={!c.ok && !checking ? 'bad' : ''}>
                    {checking ? '正在检查…' : c.detail}
                  </small>
                </div>
                {checking ? (
                  <span className="tag alert"><Icon name="spin" />检测中</span>
                ) : !c.ok ? (
                  <span className="tag err"><Icon name="error" />异常</span>
                ) : c.warn ? (
                  <span className="tag alert"><Icon name="ok" />全局</span>
                ) : (
                  <span className="tag ok"><Icon name="check" />通过</span>
                )}
              </div>
            ))}
          </div>

          {missing && !checking && report && (
            <div className="od-stack">
              <small>
                将修复提示词交给本地编程 Agent，修复完成后它会自动回写 config.json；回到这里点击「重新检测」即可闭环。
              </small>
              <button type="button" className="primary" onClick={handleCopyPrompt}>
                <Icon name={copied ? 'check' : 'copy'} />
                {copied ? '已复制修复提示词，可直接粘贴给 Agent' : '一键复制给 Agent 修复'}
              </button>
              <details>
                <summary>查看完整 Markdown 修复提示词</summary>
                <pre>{report.agentPrompt}</pre>
              </details>
            </div>
          )}

          {!missing && !checking && (
            <small>
              支持自动识别本机 Python 与 FFmpeg；模型权重和推理依赖全部保存在本机，未打入安装包。
            </small>
          )}
        </div>

        <div className="row dialog-foot">
          {!missing && !checking && report && (
            <button type="button" className="link-btn" onClick={onOpenDownload}>
              <Icon name="download" />
              {report.models.ready ? '管理 / 重新下载模型' : '前往首次模型下载'}
            </button>
          )}
          <div className="grow" />
          <button type="button" className="outline" disabled={checking} onClick={onRecheck}>
            <Icon name={checking ? 'spin' : 'redo'} />
            {checking ? '检测中…' : '重新检测'}
          </button>
          {!missing && !checking && report?.models.ready && (
            <button type="button" className="primary" onClick={onClose}>
              返回工作台
            </button>
          )}
        </div>
      </div>
    </div>
  );
};
