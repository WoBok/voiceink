import React, { useEffect, useState } from 'react';
import type { TaskRecord } from '../types/ipc';
import { AUDIO_EXTENSIONS } from '../constants/brand';
import { fileExt, formatBytes, formatClock, formatDateTime } from '../utils/format';
import { Equalizer, Icon } from './Icons';

interface TaskListProps {
  queueTasks: TaskRecord[];
  historyTasks: TaskRecord[];
  historyOn: boolean;
  selectedId: string | null;
  historyQuery: string;
  audioProgressMap: Record<string, number>;
  onTabChange: (history: boolean) => void;
  onHistoryQueryChange: (q: string) => void;
  onSelect: (id: string) => void;
  onPrioritize: (task: TaskRecord) => void;
  onCancel: (task: TaskRecord) => void;
  onRerun: (task: TaskRecord) => void;
  onOpenFolder: (task: TaskRecord) => void;
  onArchive: (task: TaskRecord, archived: boolean) => void;
  onDelete: (task: TaskRecord) => void;
}

const isActive = (t: TaskRecord) => t.state === 'audio' || t.state === 'vad' || t.state === 'asr';

function taskPercent(t: TaskRecord, audioProgress = 0): number {
  if (t.state === 'done') return 100;
  if (t.state === 'asr' && t.totalSegments > 0) {
    return Math.min(99, Math.round((t.doneSegments / t.totalSegments) * 100));
  }
  if (t.state === 'vad') return 12;
  if (t.state === 'audio') return audioProgress;
  return 0;
}

export function renderStateTag(t: TaskRecord): React.ReactNode {
  switch (t.state) {
    case 'audio':
      return <span className="tag live"><Equalizer />抽音中</span>;
    case 'vad':
      return <span className="tag live"><Equalizer />切片中</span>;
    case 'asr':
      return <span className="tag live"><Equalizer />识别中</span>;
    case 'paused':
      return <span className="tag alert"><Icon name="pause" />已暂停</span>;
    case 'done':
      return <span className="tag ok"><Icon name="ok" />已完成</span>;
    case 'cancel':
      return <span className="tag"><Icon name="close" />已取消</span>;
    case 'error':
      return <span className="tag err"><Icon name="error" />失败</span>;
    default:
      return <span className="tag"><Icon name="clock" />排队中</span>;
  }
}

export const TaskList: React.FC<TaskListProps> = ({
  queueTasks,
  historyTasks,
  historyOn,
  selectedId,
  historyQuery,
  audioProgressMap,
  onTabChange,
  onHistoryQueryChange,
  onSelect,
  onPrioritize,
  onCancel,
  onRerun,
  onOpenFolder,
  onArchive,
  onDelete,
}) => {
  const [menuTask, setMenuTask] = useState<{ task: TaskRecord; x: number; y: number } | null>(null);

  useEffect(() => {
    if (!menuTask) return;
    const close = () => setMenuTask(null);
    window.addEventListener('click', close);
    window.addEventListener('keydown', close);
    return () => {
      window.removeEventListener('click', close);
      window.removeEventListener('keydown', close);
    };
  }, [menuTask]);

  const items = historyOn ? historyTasks : queueTasks;

  return (
    <>
      <div className="row tabs">
        <button
          type="button"
          className={!historyOn ? 'active' : ''}
          onClick={() => onTabChange(false)}
        >
          当前队列
          <span className="count">{queueTasks.length}</span>
        </button>
        <button
          type="button"
          className={historyOn ? 'active' : ''}
          onClick={() => onTabChange(true)}
        >
          历史记录
        </button>
      </div>

      {historyOn && (
        <label className="search hist-search">
          <Icon name="search" />
          <input
            type="search"
            value={historyQuery}
            onChange={(e) => onHistoryQueryChange(e.target.value)}
            placeholder="搜索历史文件名或转写内容"
            aria-label="搜索历史记录"
          />
        </label>
      )}

      <section className="od-scroll cards" aria-label="任务列表">
        {items.length === 0 ? (
          <div className="empty">
            <div className="empty-emblem subtle" aria-hidden="true">
              {historyOn ? (
                <svg width="26" height="26" viewBox="0 0 24 24" fill="none">
                  <circle cx="12" cy="12" r="8.5" stroke="currentColor" strokeWidth="1.8" />
                  <path d="M12 7.8v4.4l3 1.8" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
                </svg>
              ) : (
                <svg width="26" height="26" viewBox="0 0 24 24" fill="none">
                  <rect x="2.75" y="4.5" width="18.5" height="15" rx="4.5" stroke="currentColor" strokeWidth="1.8" />
                  <path d="M10.2 9.45c0-.66.72-1.06 1.28-.72l4.2 2.55c.54.33.54 1.11 0 1.44l-4.2 2.55c-.56.34-1.28-.06-1.28-.72v-5.1z" fill="currentColor" />
                </svg>
              )}
            </div>
            <p className="small">
              {historyOn
                ? historyQuery.trim()
                  ? '未找到匹配的历史记录'
                  : '暂无归档历史记录'
                : '拖入音视频文件即可自动开始转录'}
            </p>
          </div>
        ) : (
          items.map((t) => {
            const ext = fileExt(t.fileName);
            const isAudio = AUDIO_EXTENSIONS.includes(ext);
            const busy = isActive(t);
            const pct = taskPercent(t, audioProgressMap[t.id] ?? 0);
            return (
              <div
                key={t.id}
                role="group"
                tabIndex={0}
                aria-label={t.fileName}
                className={`task${selectedId === t.id ? ' selected' : ''}`}
                onClick={() => onSelect(t.id)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' || e.key === ' ') {
                    e.preventDefault();
                    onSelect(t.id);
                  }
                }}
              >
                <div className="row task-head">
                  <span className={`file-badge ${isAudio ? 'audio' : ext}`}>
                    <Icon name={isAudio ? 'audio' : 'file'} />
                  </span>
                  <div className="od-field grow">
                    <b className="od-truncate" title={t.fileName}>
                      {t.fileName}
                    </b>
                    <small>
                      {formatClock(t.durationMs)}
                      <span>·</span>
                      {historyOn ? formatDateTime(t.createdAt) : formatBytes(t.fileSizeBytes)}
                    </small>
                  </div>
                  <button
                    type="button"
                    className="ico more-btn"
                    title="更多操作"
                    aria-label="更多操作"
                    onClick={(e) => {
                      e.stopPropagation();
                      const rect = e.currentTarget.getBoundingClientRect();
                      setMenuTask({
                        task: t,
                        x: Math.min(rect.right - 180, window.innerWidth - 200),
                        y: Math.min(rect.bottom + 4, window.innerHeight - 220),
                      });
                    }}
                  >
                    <Icon name="more" />
                  </button>
                </div>

                <div className="progress">
                  <div className="stages">
                    {busy && t.state !== 'audio' && (
                      <span className="tag ok"><Icon name="check" />抽音</span>
                    )}
                    {busy && t.state === 'asr' && (
                      <span className="tag ok"><Icon name="check" />VAD</span>
                    )}
                    {renderStateTag(t)}
                    <span className={`pct ${busy ? 'blue' : 'muted'}`}>
                      {busy
                        ? t.state === 'asr' && t.totalSegments > 0
                          ? `${t.doneSegments}/${t.totalSegments} 段 · ${pct}%`
                          : `${pct}%`
                        : t.state === 'done'
                          ? `${t.charCount.toLocaleString()} 字`
                          : t.state === 'wait'
                            ? '等待处理'
                            : t.state === 'error'
                              ? t.errorMessage ?? '出错'
                              : ''}
                    </span>
                  </div>
                  {busy && (
                    <div className="track" role="progressbar" aria-valuenow={pct} aria-valuemin={0} aria-valuemax={100}>
                      <span style={{ transform: `scaleX(${pct / 100})` }} />
                    </div>
                  )}
                </div>

                <div className="quick" onClick={(e) => e.stopPropagation()}>
                  {!historyOn && t.state === 'wait' && (
                    <button type="button" title="置顶" aria-label="置顶" onClick={() => onPrioritize(t)}>
                      <Icon name="top" />
                    </button>
                  )}
                  {!historyOn && (busy || t.state === 'wait') && (
                    <button type="button" title="取消任务" aria-label="取消任务" onClick={() => onCancel(t)}>
                      <Icon name="close" />
                    </button>
                  )}
                  <button type="button" title="热词重跑" aria-label="热词重跑" onClick={() => onRerun(t)}>
                    <Icon name="redo" />
                  </button>
                  <button type="button" title="打开目录" aria-label="打开目录" onClick={() => onOpenFolder(t)}>
                    <Icon name="folder" />
                  </button>
                </div>
              </div>
            );
          })
        )}
      </section>

      {menuTask && (
        <div
          className="popup menu"
          style={{ left: Math.max(8, menuTask.x), top: Math.max(8, menuTask.y) }}
          onClick={(e) => e.stopPropagation()}
        >
          {!menuTask.task.isArchived && menuTask.task.state === 'wait' && (
            <button type="button" onClick={() => { onPrioritize(menuTask.task); setMenuTask(null); }}>
              <Icon name="top" />
              置顶队列
            </button>
          )}
          <button type="button" onClick={() => { onRerun(menuTask.task); setMenuTask(null); }}>
            <Icon name="redo" />
            热词重跑
          </button>
          <button type="button" onClick={() => { onOpenFolder(menuTask.task); setMenuTask(null); }}>
            <Icon name="folder" />
            打开所在目录
          </button>
          {!menuTask.task.isArchived && (menuTask.task.state === 'done' || menuTask.task.state === 'cancel' || menuTask.task.state === 'error') && (
            <button type="button" onClick={() => { onArchive(menuTask.task, true); setMenuTask(null); }}>
              <Icon name="save" />
              移入历史记录
            </button>
          )}
          {menuTask.task.isArchived && (
            <button type="button" onClick={() => { onArchive(menuTask.task, false); setMenuTask(null); }}>
              <Icon name="top" />
              移回当前队列
            </button>
          )}
          {!menuTask.task.isArchived && (isActive(menuTask.task) || menuTask.task.state === 'wait') && (
            <button type="button" onClick={() => { onCancel(menuTask.task); setMenuTask(null); }}>
              <Icon name="close" />
              取消任务
            </button>
          )}
          <button
            type="button"
            className="bad"
            onClick={() => { onDelete(menuTask.task); setMenuTask(null); }}
          >
            <Icon name="bin" />
            删除记录
          </button>
        </div>
      )}
    </>
  );
};
