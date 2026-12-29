import React, { useEffect, useMemo, useRef, useState } from 'react';
import { save } from '@tauri-apps/plugin-dialog';
import { getModelSpec } from '../constants/models';
import type {
  AppConfig,
  ExportFormat,
  ModelId,
  ModelLifecycleState,
  SegmentRecord,
  TaskRecord,
} from '../types/ipc';
import { copyText } from '../utils/clipboard';
import {
  cleanSentence,
  computeTaskFilterStats,
  fillerOptionsFromConfig,
} from '../utils/filler';
import { fileStem, formatClock, formatSrtStamp, wordsFromText } from '../utils/format';
import { Icon } from './Icons';
import { getWaitingModelPhase, renderStateTag } from './TaskList';

interface ResultPaneProps {
  task: TaskRecord | null;
  segments: SegmentRecord[];
  audioProgress: number;
  modelState: ModelLifecycleState;
  config: AppConfig;
  onSaveConfig: (next: AppConfig) => Promise<void>;
  onUpdateTaskHotwords: (task: TaskRecord, hotwords: string[]) => Promise<void>;
  onUpdateSegment: (idx: number, text: string) => void;
  onPauseResume: (task: TaskRecord) => void;
  onRequeue: (task: TaskRecord) => void;
  onCancel: (task: TaskRecord) => void;
  onDelete: (task: TaskRecord) => void;
  onPrioritize: (task: TaskRecord) => void;
  onRerunWithHotwords: (task: TaskRecord, hotwords: string[]) => void;
  onSwitchModel: (modelId: ModelId) => void;
  onExport: (task: TaskRecord, format: ExportFormat, targetPath: string) => void;
  onToast: (msg: string) => void;
}

function highlightText(text: string, query: string): React.ReactNode {
  const q = query.trim();
  if (!q) return text;
  const escaped = q.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const re = new RegExp(`(${escaped})`, 'gi');
  const parts = text.split(re);
  return parts.map((part, i) =>
    part.toLowerCase() === q.toLowerCase() ? <mark key={i}>{part}</mark> : <React.Fragment key={i}>{part}</React.Fragment>,
  );
}

export const ResultPane: React.FC<ResultPaneProps> = ({
  task,
  segments,
  audioProgress,
  modelState,
  config,
  onSaveConfig,
  onUpdateTaskHotwords,
  onUpdateSegment,
  onPauseResume,
  onRequeue,
  onCancel,
  onDelete,
  onPrioritize,
  onRerunWithHotwords,
  onSwitchModel,
  onExport,
  onToast,
}) => {
  const [view, setView] = useState<'plain' | 'timeline'>('plain');
  const [query, setQuery] = useState('');
  const [titleExpanded, setTitleExpanded] = useState(false);
  const [hotOpen, setHotOpen] = useState<{ x: number; y: number } | null>(null);
  const [hotDraft, setHotDraft] = useState<string[]>([]);
  const [newWord, setNewWord] = useState('');
  const [fillerOpen, setFillerOpen] = useState<{ x: number; y: number } | null>(null);
  const [newFillerWord, setNewFillerWord] = useState('');
  const [exportOpen, setExportOpen] = useState<{ x: number; y: number } | null>(null);
  const [matchCursor, setMatchCursor] = useState(0);
  const [copiedFull, setCopiedFull] = useState(false);
  const copyTimer = useRef<number | null>(null);
  const bodyRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    return () => {
      if (copyTimer.current) window.clearTimeout(copyTimer.current);
    };
  }, []);

  // Close popovers on outside click or Escape
  useEffect(() => {
    if (!hotOpen && !fillerOpen && !exportOpen) return;
    const onPointerDown = (e: MouseEvent) => {
      const target = e.target as HTMLElement | null;
      if (!target) return;
      if (target.closest('.popup') || target.closest('[data-pop-trigger]')) return;
      setHotOpen(null);
      setFillerOpen(null);
      setExportOpen(null);
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        setHotOpen(null);
        setFillerOpen(null);
        setExportOpen(null);
      }
    };
    window.addEventListener('mousedown', onPointerDown);
    window.addEventListener('keydown', onKeyDown);
    return () => {
      window.removeEventListener('mousedown', onPointerDown);
      window.removeEventListener('keydown', onKeyDown);
    };
  }, [hotOpen, fillerOpen, exportOpen]);

  // Ctrl+C on focused sentence without dragged selection copies the entire sentence
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey) || e.key.toLowerCase() !== 'c') return;
      const activeEl = document.activeElement as HTMLElement | null;
      if (!activeEl || !activeEl.matches('.sentence')) return;
      const sel = window.getSelection();
      if (sel && !sel.isCollapsed && sel.toString().trim()) return;
      const text = activeEl.textContent?.trim();
      if (!text) return;
      e.preventDefault();
      copyText(text)
        .then(() => onToast('已复制当前句'))
        .catch((err) => onToast(`复制失败：${err instanceof Error ? err.message : String(err)}`));
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [onToast]);

  const fillerOpts = useMemo(() => fillerOptionsFromConfig(config), [config]);

  const filterStats = useMemo(
    () => computeTaskFilterStats(segments, fillerOpts),
    [segments, fillerOpts],
  );

  const displayedSegments = useMemo(
    () =>
      segments
        .map((seg) => ({
          seg,
          displayText: cleanSentence(seg.editedText, fillerOpts).text,
        }))
        .filter((x) => x.displayText.length > 0),
    [segments, fillerOpts],
  );

  const paragraphs = useMemo(() => {
    const groups = new Map<number, Array<{ seg: SegmentRecord; displayText: string }>>();
    for (const item of displayedSegments) {
      const list = groups.get(item.seg.paragraphIdx) ?? [];
      list.push(item);
      groups.set(item.seg.paragraphIdx, list);
    }
    return Array.from(groups.entries()).sort((a, b) => a[0] - b[0]);
  }, [displayedSegments]);

  const matchCount = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return 0;
    let total = 0;
    for (const item of displayedSegments) {
      const t = item.displayText.toLowerCase();
      let idx = 0;
      while ((idx = t.indexOf(q, idx)) !== -1) {
        total += 1;
        idx += q.length;
      }
    }
    return total;
  }, [displayedSegments, query]);

  if (!task) {
    return (
      <article className="results-pane">
        <div className="empty empty-hero" style={{ gridRow: '1 / -1' }}>
          <div className="empty-emblem hero" aria-hidden="true">
            <svg width="32" height="32" viewBox="0 0 32 32" fill="none">
              <rect x="3" y="13" width="3.5" height="6" rx="1.75" fill="currentColor" opacity="0.55" />
              <rect x="9" y="8.5" width="3.5" height="15" rx="1.75" fill="currentColor" opacity="0.82" />
              <rect x="15" y="4.5" width="3.5" height="23" rx="1.75" fill="currentColor" />
              <rect x="21" y="10" width="3.5" height="12" rx="1.75" fill="currentColor" opacity="0.78" />
              <rect x="27" y="13.5" width="3.5" height="5" rx="1.75" fill="currentColor" opacity="0.48" />
            </svg>
          </div>
          <h2>等待转写任务</h2>
          <p className="small">将视频或音频拖入窗口任意位置，即可自动抽取音轨并开始本地识别。</p>
        </div>
      </article>
    );
  }

  const busy = task.state === 'audio' || task.state === 'vad' || task.state === 'asr';
  const waitingPhase = getWaitingModelPhase(task, audioProgress, modelState);
  const activeModelName = getModelSpec(modelState.modelId || config.modelId).name;
  const pct =
    task.state === 'done'
      ? 100
      : task.state === 'asr' && task.totalSegments > 0
        ? Math.round((task.doneSegments / task.totalSegments) * 100)
        : task.state === 'vad' || task.state === 'audio'
          ? audioProgress
          : 0;

  const plainFullText = paragraphs
    .map(([, list]) => list.map((x) => x.displayText.trim()).filter(Boolean).join(''))
    .join('\n\n');

  const charCount = [...plainFullText.replace(/\s/g, '')].length;

  const handleCopyFull = async () => {
    if (!plainFullText) return;
    try {
      await copyText(plainFullText);
      setCopiedFull(true);
      if (copyTimer.current) window.clearTimeout(copyTimer.current);
      copyTimer.current = window.setTimeout(() => setCopiedFull(false), 1800);
      onToast('已复制全文');
    } catch (e) {
      onToast(`复制失败：${e instanceof Error ? e.message : String(e)}`);
    }
  };

  const handleExportPick = async (format: ExportFormat) => {
    setExportOpen(null);
    const defaultName = `${fileStem(task.fileName)}.${format}`;
    const target = await save({
      defaultPath: defaultName,
      filters: [{ name: format.toUpperCase(), extensions: [format] }],
    });
    if (target) {
      onExport(task, format, target);
    }
  };

  const handleOpenHot = (e: React.MouseEvent<HTMLButtonElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    const seed = task.hotwords ?? wordsFromText(config.globalHotwords);
    setHotDraft([...seed]);
    setNewWord('');
    setExportOpen(null);
    setFillerOpen(null);
    setHotOpen((prev) =>
      prev
        ? null
        : {
            x: Math.max(12, Math.min(rect.right - 348, window.innerWidth - 364)),
            y: rect.bottom + 8,
          },
    );
  };

  const handleOpenFiller = (e: React.MouseEvent<HTMLButtonElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    setNewFillerWord('');
    setHotOpen(null);
    setExportOpen(null);
    setFillerOpen((prev) =>
      prev
        ? null
        : {
            x: Math.max(12, Math.min(rect.right - 380, window.innerWidth - 396)),
            y: rect.bottom + 8,
          },
    );
  };

  const persistHotwords = async (next: string[]) => {
    setHotDraft(next);
    try {
      await onUpdateTaskHotwords(task, next);
    } catch (e) {
      onToast(String(e));
    }
  };

  const addDraftWords = () => {
    const added = wordsFromText(newWord);
    if (!added.length) return;
    const next = Array.from(new Set([...hotDraft, ...added]));
    setNewWord('');
    void persistHotwords(next);
  };

  const fillerWordsList = wordsFromText(config.fillerWords || '');

  const patchFillerConfig = (partial: Partial<AppConfig>) => {
    const next: AppConfig = { ...config, ...partial };
    void onSaveConfig(next).catch(() => {});
  };

  const addFillerWord = () => {
    const added = wordsFromText(newFillerWord);
    if (!added.length) return;
    const next = Array.from(new Set([...fillerWordsList, ...added]));
    setNewFillerWord('');
    patchFillerConfig({ fillerWords: next.join('\n') });
  };

  const handleJumpMatch = () => {
    if (!bodyRef.current || matchCount === 0) return;
    const marks = Array.from(bodyRef.current.querySelectorAll('mark'));
    if (!marks.length) return;
    marks.forEach((m) => m.classList.remove('hit'));
    const next = matchCursor % marks.length;
    marks[next].classList.add('hit');
    marks[next].scrollIntoView({ block: 'center', behavior: 'smooth' });
    setMatchCursor((next + 1) % marks.length);
  };

  const waveBars = task.waveform.length === 150 ? task.waveform : null;
  let wavePath = '';
  for (let i = 0; i < 150; i += 1) {
    const amp = waveBars ? waveBars[i] : 0.16;
    const h = Math.max(2, Math.round(amp * 19));
    wavePath += `M${i * 4 + 2} ${22 - h}v${2 * h}`;
  }
  const clipX = (600 * pct) / 100;

  return (
    <article className="results-pane">
      <header className="result-head">
        <div className="spaced">
          <h1
            className={titleExpanded ? 'expanded' : ''}
            onClick={() => setTitleExpanded((v) => !v)}
            title="点击展开/收起完整文件名"
          >
            {task.fileName}
          </h1>
          <div>{renderStateTag(task, waitingPhase)}</div>
        </div>
        <div className="row meta">
          <span className="row"><Icon name="clock" />时长 {formatClock(task.durationMs)}</span>
          <i className="divider" />
          <span className="row"><Icon name="timer" />转写耗时 {formatClock(task.elapsedMs)}</span>
          <i className="divider" />
          <span className="row"><Icon name="type" />{charCount.toLocaleString()} 字</span>
          <i className="divider" />
          <span className="row"><Icon name="lang" />{getModelSpec(task.modelId || config.modelId).langs}</span>
          <i className="divider" />
          <span className="row"><Icon name="chip" />{getModelSpec(task.modelId || config.modelId).name}</span>
        </div>
      </header>

      <div className="row toolbar">
        <div className="seg">
          <button
            type="button"
            className={view === 'plain' ? 'active' : ''}
            title="纯文本视图"
            aria-label="纯文本视图"
            onClick={() => setView('plain')}
          >
            <Icon name="text" />
            <span className="hide-sm">纯文本</span>
          </button>
          <button
            type="button"
            className={view === 'timeline' ? 'active' : ''}
            title="时间轴视图"
            aria-label="时间轴视图"
            onClick={() => setView('timeline')}
          >
            <Icon name="list" />
            <span className="hide-sm">时间轴</span>
          </button>
        </div>

        <div className="grow" />

        <label className="search find-box">
          <Icon name="search" />
          <input
            type="search"
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setMatchCursor(0);
            }}
            onKeyDown={(e) => {
              if (e.key === 'Enter') handleJumpMatch();
            }}
            placeholder="搜索正文"
            aria-label="搜索正文，回车跳转下一处"
          />
          {query.trim() && (
            <span className="tiny find-count">{matchCount} 处</span>
          )}
        </label>

        <button
          type="button"
          data-pop-trigger="filler"
          className={`outline${config.fillerOn ? ' active-pill' : ''}`}
          title={
            config.fillerOn
              ? filterStats.removed > 0
                ? `口水词过滤 · 本篇已过滤 ${filterStats.removed} 处`
                : '口水词过滤 · 已开启'
              : '口水词过滤 · 已关闭'
          }
          aria-label="口水词过滤"
          onClick={handleOpenFiller}
        >
          <Icon name="filter" />
          <span className="hide-md">过滤</span>
          {config.fillerOn && filterStats.removed > 0 && (
            <span className="btn-badge">{filterStats.removed}</span>
          )}
        </button>

        <button
          type="button"
          data-pop-trigger="hot"
          className="outline"
          title="任务热词"
          aria-label="任务热词"
          onClick={handleOpenHot}
        >
          <Icon name="fire" />
          <span className="hide-md">热词</span>
        </button>

        <button
          type="button"
          className="primary"
          disabled={segments.length === 0}
          title={copiedFull ? '已复制' : '复制全文'}
          aria-label="复制全文"
          onClick={handleCopyFull}
        >
          <Icon name={copiedFull ? 'check' : 'copy'} />
          <span className="hide-sm">{copiedFull ? '已复制' : '复制全文'}</span>
        </button>

        <button
          type="button"
          data-pop-trigger="export"
          className="outline"
          disabled={segments.length === 0}
          title="导出文稿"
          aria-label="导出文稿"
          onClick={(e) => {
            const rect = e.currentTarget.getBoundingClientRect();
            setHotOpen(null);
            setFillerOpen(null);
            setExportOpen((prev) =>
              prev ? null : { x: Math.max(12, rect.right - 190), y: rect.bottom + 8 },
            );
          }}
        >
          <Icon name="download" />
          <span className="hide-md">导出</span>
          <Icon name="down" />
        </button>
      </div>

      <section className="od-scroll text-area" ref={bodyRef}>
        {segments.length === 0 ? (
          <div className="empty">
            <div
              className={`empty-emblem subtle${
                task.state === 'error'
                  ? ' err'
                  : task.state === 'paused' || waitingPhase
                    ? ' warn'
                    : ''
              }`}
              aria-hidden="true"
            >
              <Icon
                name={
                  task.state === 'error'
                    ? 'error'
                    : task.state === 'cancel'
                      ? 'close'
                      : task.state === 'paused'
                        ? 'pause'
                        : task.state === 'wait'
                          ? 'clock'
                          : busy
                            ? 'spin'
                            : 'video'
                }
              />
            </div>
            <strong>
              {task.state === 'error'
                ? '任务处理失败'
                : task.state === 'cancel'
                  ? '已取消'
                  : task.state === 'paused'
                    ? '已暂停'
                    : task.state === 'wait'
                      ? '排队中'
                      : waitingPhase === 'after_audio'
                        ? '音轨已提取，正在加载模型'
                        : waitingPhase === 'before_asr'
                          ? '切片已完成，正在加载模型'
                          : task.errorCode === 'NO_SPEECH_DETECTED'
                            ? '未发现有效人声'
                            : ''}
            </strong>
            <p className="small">
              {task.state === 'error'
                ? task.errorMessage || '任务处理失败，请检查日志或重试。'
                : task.state === 'cancel'
                  ? task.cacheDir
                    ? '重新开始将清空半截文字从第 0 段识别，并直接复用已提取的音频/VAD 缓存。'
                    : '重新开始将原地回到队列顶部，不产生重复卡片。'
                  : task.state === 'wait'
                    ? '上一项处理完成后将自动开始转录。'
                    : task.errorCode === 'NO_SPEECH_DETECTED'
                      ? '已完成检测，但未在音轨中发现有效人声。'
                      : waitingPhase === 'after_audio'
                        ? `正在加载 ${activeModelName}，就绪后自动开始切片`
                        : waitingPhase === 'before_asr'
                          ? `正在加载 ${activeModelName}，就绪后自动开始识别`
                          : busy
                            ? task.state === 'audio'
                              ? '正在使用 FFmpeg 提取 16kHz 单声道音轨…'
                              : task.state === 'vad'
                                ? '正在运行 fsmn-vad 检测人声片段…'
                                : '正在等待首批识别结果返回…'
                            : task.state === 'paused'
                              ? '任务已暂停，可从当前断点继续转录。'
                              : '暂无转写结果'}
            </p>
            {task.state === 'wait' && (
              <div className="empty-actions">
                <button type="button" className="outline" onClick={() => onPrioritize(task)}>
                  <Icon name="top" />
                  优先处理
                </button>
                <button type="button" className="outline" onClick={() => onDelete(task)}>
                  <Icon name="bin" />
                  移出队列
                </button>
              </div>
            )}
            {(task.state === 'cancel' || task.state === 'error') && (
              <div className="empty-actions">
                <button type="button" className="primary" onClick={() => onRequeue(task)}>
                  <Icon name="redo" />
                  {task.state === 'error' ? '重试任务' : '重新开始'}
                </button>
                <button type="button" className="outline" onClick={() => onDelete(task)}>
                  <Icon name="bin" />
                  移出队列
                </button>
              </div>
            )}
            {task.state === 'paused' && (
              <div className="empty-actions">
                <button type="button" className="primary" onClick={() => onPauseResume(task)}>
                  <Icon name="start" />
                  继续转录
                </button>
                <button type="button" className="outline" onClick={() => onCancel(task)}>
                  <Icon name="close" />
                  取消任务
                </button>
              </div>
            )}
          </div>
        ) : view === 'plain' ? (
          displayedSegments.length === 0 ? (
            <div className="empty">
              <p className="small">开启口水词过滤后，当前片段均为空白语气词</p>
            </div>
          ) : (
            <div className="copy-body">
              {paragraphs.map(([pIdx, items], gi) => (
                <p key={pIdx} className="paragraph">
                  {items.map(({ seg, displayText }) => (
                    <span
                      key={seg.idx}
                      className="sentence"
                      contentEditable
                      suppressContentEditableWarning
                      onFocus={(e) => {
                        e.currentTarget.dataset.old = displayText;
                      }}
                      onKeyDown={(e) => {
                        if (e.nativeEvent.isComposing) return;
                        if (e.key === 'Escape') {
                          e.currentTarget.textContent = e.currentTarget.dataset.old ?? displayText;
                          e.currentTarget.blur();
                        }
                        if (e.key === 'Enter') {
                          e.preventDefault();
                          e.currentTarget.blur();
                        }
                      }}
                      onBlur={(e) => {
                        const prev = e.currentTarget.dataset.old ?? displayText;
                        const next = e.currentTarget.textContent ?? '';
                        if (next !== prev) {
                          onUpdateSegment(seg.idx, next);
                          onToast('已保存修改');
                        }
                      }}
                    >
                      {highlightText(displayText, query)}
                    </span>
                  ))}
                  {busy && gi === paragraphs.length - 1 && <span className="tail" />}
                </p>
              ))}
            </div>
          )
        ) : displayedSegments.length === 0 ? (
          <div className="empty">
            <p className="small">开启口水词过滤后，当前片段均为空白语气词</p>
          </div>
        ) : (
          <div className="copy-body">
            {displayedSegments.map(({ seg, displayText }) => (
              <div key={seg.idx} className="line">
                <time>{formatSrtStamp(seg.startMs)}</time>
                <span
                  className="sentence"
                  contentEditable
                  suppressContentEditableWarning
                  onFocus={(e) => {
                    e.currentTarget.dataset.old = displayText;
                  }}
                  onKeyDown={(e) => {
                    if (e.nativeEvent.isComposing) return;
                    if (e.key === 'Escape') {
                      e.currentTarget.textContent = e.currentTarget.dataset.old ?? displayText;
                      e.currentTarget.blur();
                    }
                    if (e.key === 'Enter') {
                      e.preventDefault();
                      e.currentTarget.blur();
                    }
                  }}
                  onBlur={(e) => {
                    const prev = e.currentTarget.dataset.old ?? displayText;
                    const next = e.currentTarget.textContent ?? '';
                    if (next !== prev) {
                      onUpdateSegment(seg.idx, next);
                      onToast('已保存修改');
                    }
                  }}
                >
                  {highlightText(displayText, query)}
                </span>
                <button
                  type="button"
                  className="ico"
                  title="复制本行"
                  aria-label="复制本行"
                  onClick={async () => {
                    try {
                      await copyText(displayText);
                      onToast('已复制本行');
                    } catch (e) {
                      onToast(`复制失败：${e instanceof Error ? e.message : String(e)}`);
                    }
                  }}
                >
                  <Icon name="copy" />
                </button>
              </div>
            ))}
          </div>
        )}
      </section>

      {(busy || task.state === 'done' || task.state === 'paused' || ((task.state === 'cancel' || task.state === 'error') && segments.length > 0)) && (
        <div className="row stream-bar">
          {(task.state === 'cancel' || task.state === 'error') && segments.length > 0 ? (
            <>
              <div className="od-field" style={{ whiteSpace: 'nowrap' }}>
                <b className={task.state === 'error' ? 'bad' : 'muted'}>
                  {task.state === 'error' ? '任务已失败' : '任务已取消'}
                </b>
                <small>
                  {task.state === 'error'
                    ? task.errorMessage || '可点击重试重新识别'
                    : task.cacheDir
                      ? '保留音频/VAD 缓存，重新开始将从第 0 段识别'
                      : '重新开始将从第 0 段识别'}
                </small>
              </div>
              <div className="grow" />
              <button type="button" className="outline" onClick={() => onDelete(task)}>
                <Icon name="bin" />
                移出队列
              </button>
              <button type="button" className="primary" onClick={() => onRequeue(task)}>
                <Icon name="redo" />
                {task.state === 'error' ? '重试任务' : '重新开始'}
              </button>
            </>
          ) : (
            <>
              <div className="od-field" style={{ whiteSpace: 'nowrap' }}>
                <b className={waitingPhase ? 'warning' : busy ? 'blue' : task.state === 'paused' ? 'warning' : 'good'}>
                  {waitingPhase
                    ? '等待模型加载'
                    : task.state === 'paused'
                      ? '转录已暂停'
                      : task.state === 'audio'
                        ? 'FFmpeg 抽音中'
                        : task.state === 'vad'
                          ? 'VAD 切片中'
                          : task.state === 'asr'
                            ? '正在转录'
                            : '转录完成'}
                </b>
                <small>
                  {waitingPhase
                    ? `${activeModelName} 加载中`
                    : task.state === 'audio'
                      ? '提取音轨'
                      : task.state === 'vad'
                        ? '检测人声'
                        : `${task.doneSegments} / ${task.totalSegments} 段`}
                </small>
              </div>

              <svg className="wave-svg" viewBox="0 0 600 44" preserveAspectRatio="none" aria-label={`处理进度 ${pct}%`}>
                <defs>
                  <clipPath id="vi-wave-clip">
                    <rect width={clipX} height="44" />
                  </clipPath>
                </defs>
                <path d={wavePath} stroke="var(--track)" strokeWidth="2.5" strokeLinecap="round" />
                <path d={wavePath} stroke="var(--wave)" strokeWidth="2.5" strokeLinecap="round" clipPath="url(#vi-wave-clip)" />
                {busy && <path d={`M${clipX} 0v44`} stroke="var(--blue)" strokeWidth="1.6" />}
              </svg>

              <span className="num">{pct}%</span>

              {busy || task.state === 'paused' ? (
                <button
                  type="button"
                  className="outline ico action-round"
                  title={busy ? '暂停转录' : '继续转录'}
                  aria-label={busy ? '暂停转录' : '继续转录'}
                  onClick={() => onPauseResume(task)}
                >
                  <Icon name={busy ? 'pause' : 'start'} />
                </button>
              ) : (
                <Icon name="ok" className="good" />
              )}
            </>
          )}
        </div>
      )}

      {fillerOpen && (
        <div
          className="popup fillerbox"
          style={{ left: fillerOpen.x, top: fillerOpen.y }}
        >
          <div className="spaced">
            <strong>口水词过滤</strong>
            <button type="button" className="ico" style={{ minHeight: 24, width: 24 }} onClick={() => setFillerOpen(null)}>
              <Icon name="close" />
            </button>
          </div>
          <label className="row spaced switch-row">
            <span>启用口水词过滤</span>
            <input
              type="checkbox"
              checked={config.fillerOn}
              onChange={(e) => patchFillerConfig({ fillerOn: e.target.checked })}
            />
          </label>
          <div className="tier-list">
            <label className={config.fillerOn ? '' : 'disabled'}>
              <input
                type="checkbox"
                disabled={!config.fillerOn}
                checked={config.fillerTiers?.modal ?? true}
                onChange={(e) =>
                  patchFillerConfig({ fillerTiers: { ...config.fillerTiers, modal: e.target.checked } })
                }
              />
              <span>
                <b>语气填充词</b>
                <small>过滤呃、额、嗯、哎、唉、诶、唔以及英文 um、uh 等纯填充语气词</small>
              </span>
            </label>
            <label className={config.fillerOn ? '' : 'disabled'}>
              <input
                type="checkbox"
                disabled={!config.fillerOn}
                checked={config.fillerTiers?.stutter ?? true}
                onChange={(e) =>
                  patchFillerConfig({ fillerTiers: { ...config.fillerTiers, stutter: e.target.checked } })
                }
              />
              <span>
                <b>卡顿叠词去重</b>
                <small>合并它它它、几个几个等重复口吃，不影响慢慢、一层一层等正常叠词</small>
              </span>
            </label>
            <label className={config.fillerOn ? '' : 'disabled'}>
              <input
                type="checkbox"
                disabled={!config.fillerOn}
                checked={config.fillerTiers?.phrase ?? false}
                onChange={(e) =>
                  patchFillerConfig({ fillerTiers: { ...config.fillerTiers, phrase: e.target.checked } })
                }
              />
              <span>
                <b>口语垫话</b>
                <small>仅过滤停顿孤立处的那个、就是说、然后呢、怎么说呢</small>
              </span>
            </label>
          </div>
          <div className="od-stack small">
            <span>自定义口头禅</span>
            <div className="tokens">
              {fillerWordsList.length === 0 ? (
                <small>尚未添加自定义口头禅</small>
              ) : (
                fillerWordsList.map((w, i) => (
                  <span key={`${w}-${i}`} className="token">
                    {w}
                    <button
                      type="button"
                      disabled={!config.fillerOn}
                      aria-label={`移除 ${w}`}
                      onClick={() =>
                        patchFillerConfig({
                          fillerWords: fillerWordsList.filter((_, idx) => idx !== i).join('\n'),
                        })
                      }
                    >
                      <Icon name="close" />
                    </button>
                  </span>
                ))
              )}
            </div>
            <div className="row">
              <input
                type="text"
                className="grow"
                disabled={!config.fillerOn}
                value={newFillerWord}
                onChange={(e) => setNewFillerWord(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
                    e.preventDefault();
                    addFillerWord();
                  }
                }}
                placeholder="输入口头禅后回车，如：对吧"
              />
              <button type="button" className="outline" disabled={!config.fillerOn} onClick={addFillerWord}>
                <Icon name="plus" />
                添加
              </button>
            </div>
          </div>
          <details className="rule-adv">
            <summary>高级：自定义替换规则</summary>
            <div className="rule-help">
              <small>每行一条，格式为「查找模式 = 替换结果」，等号两侧各留一个空格，支持正则表达式与捕获组。</small>
              <div className="rule-examples">
                <div className="rule-ex"><span>固定错词纠正</span><code>马提斯 = 马蒂斯</code></div>
                <div className="rule-ex"><span>多种误识别归并</span><code>色制|设置 = 色质</code></div>
                <div className="rule-ex"><span>保留前标点删「其实吧」</span><code>{'([，。！？])其实吧[，]? = \\1'}</code></div>
              </div>
            </div>
            <textarea
              rows={3}
              spellCheck={false}
              disabled={!config.fillerOn}
              value={config.fillerRules}
              placeholder="每行一条：查找模式 = 替换结果"
              onChange={(e) => patchFillerConfig({ fillerRules: e.target.value })}
            />
          </details>
          <div className={`filler-stat${config.fillerOn ? '' : ' off'}`}>
            {config.fillerOn ? (
              <>
                <span>本篇已过滤 <strong>{filterStats.removed}</strong> 处</span>
                <span>{filterStats.rawChars.toLocaleString()} 字 → {filterStats.cleanChars.toLocaleString()} 字</span>
              </>
            ) : (
              <span>当前显示原始识别文本</span>
            )}
          </div>
        </div>
      )}

      {hotOpen && (() => {
        const curModelSpec = getModelSpec(config.modelId);
        return (
          <div
            className="popup hotbox"
            style={{ left: hotOpen.x, top: hotOpen.y }}
          >
            <div className="spaced">
              <strong>任务热词</strong>
              <button type="button" className="ico" style={{ minHeight: 24, width: 24 }} onClick={() => setHotOpen(null)}>
                <Icon name="close" />
              </button>
            </div>
            {!curModelSpec.supportsHotwords && (
              <div className="hot-warn">
                <span>当前模型 {curModelSpec.name} 不支持热词</span>
                <button
                  type="button"
                  className="link-btn"
                  onClick={() => {
                    setHotOpen(null);
                    onSwitchModel('fun-asr-nano');
                  }}
                >
                  切换至精准模型
                </button>
              </div>
            )}
            <div className="tokens">
              {hotDraft.length === 0 ? (
                <small>尚未添加热词</small>
              ) : (
                hotDraft.map((w, i) => (
                  <span key={`${w}-${i}`} className="token">
                    {w}
                    <button
                      type="button"
                      aria-label={`移除 ${w}`}
                      onClick={() => {
                        const next = hotDraft.filter((_, idx) => idx !== i);
                        void persistHotwords(next);
                      }}
                    >
                      <Icon name="close" />
                    </button>
                  </span>
                ))
              )}
            </div>
            <label className="od-stack small">
              添加热词
              <div className="row">
                <input
                  type="text"
                  className="grow"
                  value={newWord}
                  onChange={(e) => setNewWord(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
                      e.preventDefault();
                      addDraftWords();
                    }
                  }}
                  placeholder="输入词语，回车添加"
                />
                <button type="button" className="outline" onClick={addDraftWords}>
                  <Icon name="plus" />
                  添加
                </button>
              </div>
            </label>
            <small>重跑会新建任务并优先复用音频/VAD 缓存，保留原有结果。</small>
            <button
              type="button"
              className="primary"
              disabled={!curModelSpec.supportsHotwords}
              onClick={() => {
                const merged = Array.from(new Set([...hotDraft, ...wordsFromText(newWord)]));
                setHotOpen(null);
                void persistHotwords(merged);
                onRerunWithHotwords(task, merged);
              }}
            >
              <Icon name="redo" />
              应用热词重跑
            </button>
          </div>
        );
      })()}

      {exportOpen && (
        <div
          className="popup menu"
          style={{ left: exportOpen.x, top: exportOpen.y }}
        >
          <div className="menu-note small muted">
            导出{task.state === 'done' ? '完整结果' : '当前已识别部分'}
          </div>
          <button type="button" onClick={() => handleExportPick('txt')}>
            <Icon name="text" />纯文本 .txt
          </button>
          <button type="button" onClick={() => handleExportPick('md')}>
            <Icon name="file" />Markdown .md
          </button>
          <button type="button" onClick={() => handleExportPick('srt')}>
            <Icon name="list" />字幕 .srt
          </button>
        </div>
      )}
    </article>
  );
};
