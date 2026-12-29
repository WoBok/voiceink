import React, { useEffect, useMemo, useRef, useState } from 'react';
import { save } from '@tauri-apps/plugin-dialog';
import type { ExportFormat, SegmentRecord, TaskRecord } from '../types/ipc';
import { copyText } from '../utils/clipboard';
import { fileStem, formatClock, formatSrtStamp, wordsFromText } from '../utils/format';
import { Icon } from './Icons';
import { renderStateTag } from './TaskList';

interface ResultPaneProps {
  task: TaskRecord | null;
  segments: SegmentRecord[];
  audioProgress: number;
  globalHotwords: string;
  onUpdateSegment: (idx: number, text: string) => void;
  onPauseResume: (task: TaskRecord) => void;
  onRequeue: (task: TaskRecord) => void;
  onCancel: (task: TaskRecord) => void;
  onDelete: (task: TaskRecord) => void;
  onPrioritize: (task: TaskRecord) => void;
  onRerunWithHotwords: (task: TaskRecord, hotwords: string[]) => void;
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
  globalHotwords,
  onUpdateSegment,
  onPauseResume,
  onRequeue,
  onCancel,
  onDelete,
  onPrioritize,
  onRerunWithHotwords,
  onExport,
  onToast,
}) => {
  const [view, setView] = useState<'plain' | 'timeline'>('plain');
  const [query, setQuery] = useState('');
  const [titleExpanded, setTitleExpanded] = useState(false);
  const [hotOpen, setHotOpen] = useState<{ x: number; y: number } | null>(null);
  const [hotDraft, setHotDraft] = useState<string[]>([]);
  const [newWord, setNewWord] = useState('');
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

  const paragraphs = useMemo(() => {
    const groups = new Map<number, SegmentRecord[]>();
    for (const seg of segments) {
      const list = groups.get(seg.paragraphIdx) ?? [];
      list.push(seg);
      groups.set(seg.paragraphIdx, list);
    }
    return Array.from(groups.entries()).sort((a, b) => a[0] - b[0]);
  }, [segments]);

  const matchCount = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return 0;
    let total = 0;
    for (const seg of segments) {
      const t = seg.editedText.toLowerCase();
      let idx = 0;
      while ((idx = t.indexOf(q, idx)) !== -1) {
        total += 1;
        idx += q.length;
      }
    }
    return total;
  }, [segments, query]);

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
  const pct =
    task.state === 'done'
      ? 100
      : task.state === 'asr' && task.totalSegments > 0
        ? Math.round((task.doneSegments / task.totalSegments) * 100)
        : task.state === 'vad'
          ? 12
          : task.state === 'audio'
            ? audioProgress
            : 0;

  const plainFullText = paragraphs
    .map(([, list]) => list.map((s) => s.editedText.trim()).filter(Boolean).join(''))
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
    const seed = task.hotwords ?? wordsFromText(globalHotwords);
    setHotDraft([...seed]);
    setNewWord('');
    setExportOpen(null);
    setHotOpen({
      x: Math.max(12, Math.min(rect.right - 348, window.innerWidth - 364)),
      y: rect.bottom + 8,
    });
  };

  const addDraftWords = () => {
    const added = wordsFromText(newWord);
    if (!added.length) return;
    setHotDraft((prev) => Array.from(new Set([...prev, ...added])));
    setNewWord('');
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
          <div>{renderStateTag(task)}</div>
        </div>
        <div className="row meta">
          <span className="row"><Icon name="clock" />时长 {formatClock(task.durationMs)}</span>
          <i className="divider" />
          <span className="row"><Icon name="timer" />转写耗时 {formatClock(task.elapsedMs)}</span>
          <i className="divider" />
          <span className="row"><Icon name="type" />{charCount.toLocaleString()} 字</span>
          <i className="divider" />
          <span className="row"><Icon name="lang" />中英混合</span>
        </div>
      </header>

      <div className="row toolbar">
        <div className="seg">
          <button
            type="button"
            className={view === 'plain' ? 'active' : ''}
            onClick={() => setView('plain')}
          >
            <Icon name="text" />
            纯文本
          </button>
          <button
            type="button"
            className={view === 'timeline' ? 'active' : ''}
            onClick={() => setView('timeline')}
          >
            <Icon name="list" />
            时间轴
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
            <span className="tiny muted">{matchCount} 处</span>
          )}
        </label>

        <button type="button" className="outline" onClick={handleOpenHot}>
          <Icon name="fire" />
          热词
        </button>

        <button
          type="button"
          className="primary"
          disabled={segments.length === 0}
          onClick={handleCopyFull}
        >
          <Icon name={copiedFull ? 'check' : 'copy'} />
          {copiedFull ? '已复制' : '复制全文'}
        </button>

        <button
          type="button"
          className="outline"
          disabled={segments.length === 0}
          onClick={(e) => {
            const rect = e.currentTarget.getBoundingClientRect();
            setHotOpen(null);
            setExportOpen((prev) =>
              prev ? null : { x: Math.max(12, rect.right - 190), y: rect.bottom + 8 },
            );
          }}
        >
          <Icon name="download" />
          导出
          <Icon name="down" />
        </button>
      </div>

      <section className="od-scroll text-area" ref={bodyRef}>
        {segments.length === 0 ? (
          <div className="empty">
            <div
              className={`empty-emblem subtle${
                task.state === 'error' ? ' err' : task.state === 'paused' ? ' warn' : ''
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
          <div className="copy-body">
            {paragraphs.map(([pIdx, segs], gi) => (
              <p key={pIdx} className="paragraph">
                {segs.map((seg) => (
                  <span
                    key={seg.idx}
                    className="sentence"
                    contentEditable
                    suppressContentEditableWarning
                    onFocus={(e) => {
                      e.currentTarget.dataset.old = seg.editedText;
                    }}
                    onKeyDown={(e) => {
                      if (e.nativeEvent.isComposing) return;
                      if (e.key === 'Escape') {
                        e.currentTarget.textContent = e.currentTarget.dataset.old ?? seg.editedText;
                        e.currentTarget.blur();
                      }
                      if (e.key === 'Enter') {
                        e.preventDefault();
                        e.currentTarget.blur();
                      }
                    }}
                    onBlur={(e) => {
                      const next = e.currentTarget.textContent ?? '';
                      if (next !== seg.editedText) {
                        onUpdateSegment(seg.idx, next);
                        onToast('已保存修改');
                      }
                    }}
                  >
                    {highlightText(seg.editedText, query)}
                  </span>
                ))}
                {busy && gi === paragraphs.length - 1 && <span className="tail" />}
              </p>
            ))}
          </div>
        ) : (
          <div className="copy-body">
            {segments.map((seg) => (
              <div key={seg.idx} className="line">
                <time>{formatSrtStamp(seg.startMs)}</time>
                <span
                  className="sentence"
                  contentEditable
                  suppressContentEditableWarning
                  onFocus={(e) => {
                    e.currentTarget.dataset.old = seg.editedText;
                  }}
                  onKeyDown={(e) => {
                    if (e.nativeEvent.isComposing) return;
                    if (e.key === 'Escape') {
                      e.currentTarget.textContent = e.currentTarget.dataset.old ?? seg.editedText;
                      e.currentTarget.blur();
                    }
                    if (e.key === 'Enter') {
                      e.preventDefault();
                      e.currentTarget.blur();
                    }
                  }}
                  onBlur={(e) => {
                    const next = e.currentTarget.textContent ?? '';
                    if (next !== seg.editedText) {
                      onUpdateSegment(seg.idx, next);
                      onToast('已保存修改');
                    }
                  }}
                >
                  {highlightText(seg.editedText, query)}
                </span>
                <button
                  type="button"
                  className="ico"
                  title="复制本行"
                  aria-label="复制本行"
                  onClick={async () => {
                    try {
                      await copyText(seg.editedText);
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
                <b className={busy ? 'blue' : task.state === 'paused' ? 'warning' : 'good'}>
                  {task.state === 'paused'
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
                  {task.state === 'audio'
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

      {hotOpen && (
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
                    onClick={() => setHotDraft((prev) => prev.filter((_, idx) => idx !== i))}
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
            onClick={() => {
              const merged = Array.from(new Set([...hotDraft, ...wordsFromText(newWord)]));
              setHotOpen(null);
              onRerunWithHotwords(task, merged);
            }}
          >
            <Icon name="redo" />
            应用热词重跑
          </button>
        </div>
      )}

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
