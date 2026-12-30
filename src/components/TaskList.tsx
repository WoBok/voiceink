import React, { useEffect, useRef, useState } from 'react';
import type { ModelLifecycleState, TaskRecord } from '../types/ipc';
import { AUDIO_EXTENSIONS } from '../constants/brand';
import { fileExt, formatBytes, formatClock, formatDateTime } from '../utils/format';
import { Equalizer, Icon } from './Icons';

interface TaskListProps {
  queueTasks: TaskRecord[];
  historyTasks: TaskRecord[];
  historyOn: boolean;
  selectedId: string | null;
  historyQuery: string;
  historyBump: boolean;
  audioProgressMap: Record<string, number>;
  modelState: ModelLifecycleState;
  onTabChange: (history: boolean) => void;
  onHistoryQueryChange: (q: string) => void;
  onSelect: (id: string) => void;
  onPrioritize: (task: TaskRecord) => void;
  onReorderQueue: (taskIds: string[]) => void;
  onPauseResume: (task: TaskRecord) => void;
  onRequeue: (task: TaskRecord) => void;
  onCancel: (task: TaskRecord) => void;
  onRerun: (task: TaskRecord) => void;
  onRerunModel: (task: TaskRecord) => void;
  onOpenFolder: (task: TaskRecord) => void;
  onArchive: (task: TaskRecord, archived: boolean) => void;
  onDelete: (task: TaskRecord) => void;
  onStartAll: () => void;
  onCancelAll: () => void;
  onClearStopped: () => void;
  onClearQueue: () => void;
  onClearHistory: () => void;
}

const isActive = (t: TaskRecord) => t.state === 'audio' || t.state === 'vad' || t.state === 'asr';

function taskPercent(t: TaskRecord, stageProgress = 0): number {
  if (t.state === 'done') return 100;
  if (t.state === 'asr' && t.totalSegments > 0) {
    return Math.min(99, Math.round((t.doneSegments / t.totalSegments) * 100));
  }
  if (t.state === 'vad') return stageProgress;
  if (t.state === 'audio') return stageProgress;
  return 0;
}

export type WaitingModelPhase = 'after_audio' | 'before_asr' | null;

export function getWaitingModelPhase(
  task: TaskRecord,
  stageProgress: number,
  modelState?: ModelLifecycleState,
): WaitingModelPhase {
  if (!modelState) return null;
  const modelBusy = modelState.status === 'loading' || modelState.status === 'unloading';
  if (task.state === 'audio' && stageProgress >= 100 && modelState.status !== 'ready') {
    return 'after_audio';
  }
  if (task.state === 'asr' && task.doneSegments === 0 && modelBusy) {
    return 'before_asr';
  }
  return null;
}

export function renderStateTag(t: TaskRecord, waitingPhase?: WaitingModelPhase): React.ReactNode {
  if (waitingPhase) {
    return <span className="tag alert"><Icon name="spin" />加载模型</span>;
  }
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
  historyBump,
  audioProgressMap,
  modelState,
  onTabChange,
  onHistoryQueryChange,
  onSelect,
  onPrioritize,
  onReorderQueue,
  onPauseResume,
  onRequeue,
  onCancel,
  onRerun,
  onRerunModel,
  onOpenFolder,
  onArchive,
  onDelete,
  onStartAll,
  onCancelAll,
  onClearStopped,
  onClearQueue,
  onClearHistory,
}) => {
  const [menuTask, setMenuTask] = useState<{ task: TaskRecord; x: number; y: number } | null>(null);
  const [manageMenu, setManageMenu] = useState<{ x: number; y: number } | null>(null);
  const [dragVisual, setDragVisual] = useState<{
    task: TaskRecord;
    id: string;
    fromIndex: number;
    dropGap: number;
    left: number;
    width: number;
    initialY: number;
    initialDx: number;
  } | null>(null);
  const cardRefs = useRef<Record<string, HTMLDivElement | null>>({});
  const ghostRef = useRef<HTMLDivElement | null>(null);
  const dragRef = useRef<{
    task: TaskRecord;
    id: string;
    fromIndex: number;
    startX: number;
    startY: number;
    left: number;
    width: number;
    height: number;
    offsetY: number;
    lastY: number;
    lastDx: number;
    started: boolean;
    dropGap: number;
  } | null>(null);
  const queueTasksRef = useRef<TaskRecord[]>(queueTasks);
  queueTasksRef.current = queueTasks;
  const onReorderRef = useRef(onReorderQueue);
  onReorderRef.current = onReorderQueue;
  const suppressClickRef = useRef(false);

  const handleCardPointerDown = (
    e: React.PointerEvent<HTMLDivElement>,
    task: TaskRecord,
    index: number,
  ) => {
    if (historyOn || queueTasks.length <= 1 || e.button !== 0) return;
    const target = e.target as HTMLElement | null;
    if (target?.closest('button, input, a, .quick, .more-btn')) return;

    const cardRect = e.currentTarget.getBoundingClientRect();
    const initialOffsetY = e.clientY - cardRect.top;

    dragRef.current = {
      task,
      id: task.id,
      fromIndex: index,
      startX: e.clientX,
      startY: e.clientY,
      left: cardRect.left,
      width: cardRect.width,
      height: cardRect.height,
      offsetY: initialOffsetY,
      lastY: cardRect.top,
      lastDx: 0,
      started: false,
      dropGap: index,
    };

    const onMove = (ev: PointerEvent) => {
      const state = dragRef.current;
      if (!state) return;
      const dx = Math.max(-14, Math.min(14, (ev.clientX - state.startX) * 0.25));
      const y = ev.clientY - state.offsetY;
      const ghostCenterY = y + state.height / 2;
      state.lastDx = dx;
      state.lastY = y;

      if (!state.started) {
        if (Math.abs(ev.clientY - state.startY) <= 6) return;
        state.started = true;
        suppressClickRef.current = true;
        setMenuTask(null);
        setManageMenu(null);
        document.body.classList.add('queue-reordering');
      }

      if (ghostRef.current) {
        ghostRef.current.style.transform = `translate3d(${dx}px, ${y}px, 0) rotate(1.6deg) scale(1.02)`;
      }

      const list = queueTasksRef.current;
      let gap = list.length;
      for (let i = 0; i < list.length; i += 1) {
        const el = cardRefs.current[list[i].id];
        if (!el) continue;
        const rect = el.getBoundingClientRect();
        if (ghostCenterY < rect.top + rect.height / 2) {
          gap = i;
          break;
        }
      }
      const prevGap = state.dropGap;
      state.dropGap = gap;
      if (gap !== prevGap || !ghostRef.current) {
        setDragVisual({
          task: state.task,
          id: state.id,
          fromIndex: state.fromIndex,
          dropGap: gap,
          left: state.left,
          width: state.width,
          initialY: y,
          initialDx: dx,
        });
      }
    };

    const finish = (commit: boolean) => {
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
      window.removeEventListener('pointercancel', onCancel);
      document.body.classList.remove('queue-reordering');
      const state = dragRef.current;
      dragRef.current = null;
      setDragVisual(null);
      if (state?.started) {
        window.setTimeout(() => {
          suppressClickRef.current = false;
        }, 0);
        const isNoop = state.dropGap === state.fromIndex || state.dropGap === state.fromIndex + 1;
        if (commit && !isNoop) {
          const targetIndex = state.dropGap > state.fromIndex ? state.dropGap - 1 : state.dropGap;
          const ids = queueTasksRef.current.map((t) => t.id);
          const [moved] = ids.splice(state.fromIndex, 1);
          if (moved) {
            ids.splice(targetIndex, 0, moved);
            onReorderRef.current(ids);
          }
        }
      }
    };

    const onUp = () => finish(true);
    const onCancel = () => finish(false);

    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
    window.addEventListener('pointercancel', onCancel);
  };

  useEffect(() => {
    return () => {
      document.body.classList.remove('queue-reordering');
    };
  }, []);

  useEffect(() => {
    if (!menuTask && !manageMenu) return;
    const close = () => {
      setMenuTask(null);
      setManageMenu(null);
    };
    window.addEventListener('click', close);
    window.addEventListener('keydown', close);
    return () => {
      window.removeEventListener('click', close);
      window.removeEventListener('keydown', close);
    };
  }, [menuTask, manageMenu]);

  const items = historyOn ? historyTasks : queueTasks;
  const startableCount = queueTasks.filter(
    (t) => t.state === 'paused' || t.state === 'cancel' || t.state === 'error',
  ).length;
  const cancellableCount = queueTasks.filter(
    (t) => isActive(t) || t.state === 'wait' || t.state === 'paused',
  ).length;
  const stoppedCount = queueTasks.filter(
    (t) => t.state === 'cancel' || t.state === 'error',
  ).length;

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
          <span className={`count${historyBump ? ' bump' : ''}`}>{historyTasks.length}</span>
        </button>
        {!historyOn && queueTasks.length > 0 && (
          <button
            type="button"
            className="tab-clear"
            aria-haspopup="menu"
            onClick={(e) => {
              e.stopPropagation();
              setMenuTask(null);
              const rect = e.currentTarget.getBoundingClientRect();
              setManageMenu((prev) =>
                prev
                  ? null
                  : {
                      x: Math.max(8, Math.min(rect.right - 200, window.innerWidth - 212)),
                      y: Math.min(rect.bottom + 4, window.innerHeight - 220),
                    },
              );
            }}
          >
            管理
            <span className="caret">
              <Icon name="down" />
            </span>
          </button>
        )}
        {historyOn && historyTasks.length > 0 && (
          <button
            type="button"
            className="tab-clear bad-hover"
            onClick={(e) => {
              e.stopPropagation();
              onClearHistory();
            }}
          >
            清空历史
          </button>
        )}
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
                <Icon name="video" />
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
          items.map((t, idx) => {
            const ext = fileExt(t.fileName);
            const isAudio = AUDIO_EXTENSIONS.includes(ext);
            const busy = isActive(t);
            const stageProg = audioProgressMap[t.id] ?? 0;
            const waitingPhase = getWaitingModelPhase(t, stageProg, modelState);
            const pct = taskPercent(t, stageProg);
            const isDragging = !historyOn && dragVisual?.id === t.id;
            const dropBefore =
              !historyOn &&
              dragVisual !== null &&
              dragVisual.dropGap < dragVisual.fromIndex &&
              idx === dragVisual.dropGap;
            const dropAfter =
              !historyOn &&
              dragVisual !== null &&
              dragVisual.dropGap > dragVisual.fromIndex + 1 &&
              idx === dragVisual.dropGap - 1;
            return (
              <div
                key={t.id}
                ref={(el) => {
                  cardRefs.current[t.id] = el;
                }}
                role="group"
                tabIndex={0}
                aria-label={t.fileName}
                className={`task${selectedId === t.id ? ' selected' : ''}${isDragging ? ' is-dragging' : ''}${dropBefore ? ' drop-before' : ''}${dropAfter ? ' drop-after' : ''}`}
                onPointerDown={(e) => handleCardPointerDown(e, t, idx)}
                onClick={() => {
                  if (suppressClickRef.current) return;
                  onSelect(t.id);
                }}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' || e.key === ' ') {
                    e.preventDefault();
                    onSelect(t.id);
                  }
                }}
              >
                <div className="row task-head">
                  {!historyOn && queueTasks.length > 1 && (
                    <span className="drag-handle" title="拖拽调整队列顺序" aria-hidden="true">
                      <Icon name="grip" />
                    </span>
                  )}
                  <span className={`file-badge ${isAudio ? 'audio' : ext}`}>
                    <Icon name={isAudio ? 'audio' : 'video'} />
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
                    {busy && (t.state !== 'audio' || waitingPhase === 'after_audio') && (
                      <span className="tag ok"><Icon name="check" />抽音</span>
                    )}
                    {busy && t.state === 'asr' && (
                      <span className="tag ok"><Icon name="check" />VAD</span>
                    )}
                    {renderStateTag(t, waitingPhase)}
                    <span className={`pct ${waitingPhase ? 'muted' : busy ? 'blue' : 'muted'}`}>
                      {waitingPhase
                        ? '等待就绪'
                        : busy
                          ? t.state === 'asr' && t.totalSegments > 0
                            ? `${t.doneSegments}/${t.totalSegments} 段 · ${pct}%`
                            : `${pct}%`
                          : t.state === 'done'
                            ? `${t.charCount.toLocaleString()} 字`
                            : t.state === 'wait'
                              ? '等待处理'
                              : t.state === 'paused'
                                ? t.totalSegments > 0
                                  ? `${t.doneSegments}/${t.totalSegments} 段`
                                  : `${pct}%`
                                : t.state === 'cancel'
                                  ? t.cacheDir
                                    ? '已保留缓存'
                                    : '可重新开始'
                                  : t.state === 'error'
                                    ? '点击重试'
                                    : ''}
                    </span>
                  </div>
                  {(busy || t.state === 'paused') && (
                    <div className="track" role="progressbar" aria-valuenow={pct} aria-valuemin={0} aria-valuemax={100}>
                      <span style={{ transform: `scaleX(${pct / 100})` }} />
                    </div>
                  )}
                </div>

                <div className="quick" onClick={(e) => e.stopPropagation()}>
                  {!historyOn && t.state === 'wait' && (
                    <>
                      <button type="button" title="置顶" aria-label="置顶" onClick={() => onPrioritize(t)}>
                        <Icon name="top" />
                      </button>
                      <button type="button" title="取消任务" aria-label="取消任务" onClick={() => onCancel(t)}>
                        <Icon name="close" />
                      </button>
                      <button type="button" className="bad" title="移出队列" aria-label="移出队列" onClick={() => onDelete(t)}>
                        <Icon name="bin" />
                      </button>
                    </>
                  )}
                  {!historyOn && busy && (
                    <>
                      <button type="button" title="暂停转录" aria-label="暂停转录" onClick={() => onPauseResume(t)}>
                        <Icon name="pause" />
                      </button>
                      <button type="button" title="取消任务" aria-label="取消任务" onClick={() => onCancel(t)}>
                        <Icon name="close" />
                      </button>
                    </>
                  )}
                  {!historyOn && t.state === 'paused' && (
                    <>
                      <button type="button" title="继续转录" aria-label="继续转录" onClick={() => onPauseResume(t)}>
                        <Icon name="start" />
                      </button>
                      <button type="button" title="取消任务" aria-label="取消任务" onClick={() => onCancel(t)}>
                        <Icon name="close" />
                      </button>
                      <button type="button" className="bad" title="删除任务" aria-label="删除任务" onClick={() => onDelete(t)}>
                        <Icon name="bin" />
                      </button>
                    </>
                  )}
                  {!historyOn && (t.state === 'cancel' || t.state === 'error') && (
                    <>
                      <button
                        type="button"
                        title={t.state === 'error' ? '重试任务' : '重新开始'}
                        aria-label={t.state === 'error' ? '重试任务' : '重新开始'}
                        onClick={() => onRequeue(t)}
                      >
                        <Icon name="redo" />
                      </button>
                      <button type="button" className="bad" title="移出队列" aria-label="移出队列" onClick={() => onDelete(t)}>
                        <Icon name="bin" />
                      </button>
                    </>
                  )}
                  {(historyOn || t.state === 'done') && (
                    <>
                      <button type="button" title="用当前模型重跑" aria-label="用当前模型重跑" onClick={() => onRerunModel(t)}>
                        <Icon name="bolt" />
                      </button>
                      <button type="button" title="热词重跑" aria-label="热词重跑" onClick={() => onRerun(t)}>
                        <Icon name="redo" />
                      </button>
                      <button type="button" title="打开目录" aria-label="打开目录" onClick={() => onOpenFolder(t)}>
                        <Icon name="folder" />
                      </button>
                      <button type="button" className="bad" title="删除记录" aria-label="删除记录" onClick={() => onDelete(t)}>
                        <Icon name="bin" />
                      </button>
                    </>
                  )}
                </div>
              </div>
            );
          })
        )}
      </section>

      {manageMenu && (
        <div
          className="popup menu"
          style={{ left: Math.max(8, manageMenu.x), top: Math.max(8, manageMenu.y) }}
          onClick={(e) => e.stopPropagation()}
        >
          <button
            type="button"
            disabled={startableCount === 0}
            onClick={() => { setManageMenu(null); onStartAll(); }}
          >
            <Icon name="start" />
            <span>全部开始</span>
            <span className="menu-num">{startableCount}</span>
          </button>
          <button
            type="button"
            disabled={cancellableCount === 0}
            onClick={() => { setManageMenu(null); onCancelAll(); }}
          >
            <Icon name="close" />
            <span>全部取消</span>
            <span className="menu-num">{cancellableCount}</span>
          </button>
          <div className="menu-sep" />
          <button
            type="button"
            disabled={stoppedCount === 0}
            onClick={() => { setManageMenu(null); onClearStopped(); }}
          >
            <Icon name="bin" />
            <span>清除已取消 / 失败</span>
            <span className="menu-num">{stoppedCount}</span>
          </button>
          <button
            type="button"
            className="bad"
            onClick={() => { setManageMenu(null); onClearQueue(); }}
          >
            <Icon name="bin" />
            <span>清空当前队列</span>
            <span className="menu-num">{queueTasks.length}</span>
          </button>
        </div>
      )}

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
          {!menuTask.task.isArchived && isActive(menuTask.task) && (
            <button type="button" onClick={() => { onPauseResume(menuTask.task); setMenuTask(null); }}>
              <Icon name="pause" />
              暂停转录
            </button>
          )}
          {!menuTask.task.isArchived && menuTask.task.state === 'paused' && (
            <button type="button" onClick={() => { onPauseResume(menuTask.task); setMenuTask(null); }}>
              <Icon name="start" />
              继续转录
            </button>
          )}
          {!menuTask.task.isArchived && (menuTask.task.state === 'cancel' || menuTask.task.state === 'error') && (
            <button type="button" onClick={() => { onRequeue(menuTask.task); setMenuTask(null); }}>
              <Icon name="redo" />
              {menuTask.task.state === 'error' ? '重试任务' : '重新开始'}
            </button>
          )}
          {!menuTask.task.isArchived && (isActive(menuTask.task) || menuTask.task.state === 'wait' || menuTask.task.state === 'paused') && (
            <button type="button" onClick={() => { onCancel(menuTask.task); setMenuTask(null); }}>
              <Icon name="close" />
              取消任务
            </button>
          )}
          {(menuTask.task.isArchived || menuTask.task.state === 'done') && (
            <>
              <button type="button" onClick={() => { onRerunModel(menuTask.task); setMenuTask(null); }}>
                <Icon name="bolt" />
                用当前模型重跑
              </button>
              <button type="button" onClick={() => { onRerun(menuTask.task); setMenuTask(null); }}>
                <Icon name="redo" />
                热词重跑
              </button>
            </>
          )}
          <button type="button" onClick={() => { onOpenFolder(menuTask.task); setMenuTask(null); }}>
            <Icon name="folder" />
            打开所在目录
          </button>
          {!menuTask.task.isArchived && menuTask.task.state === 'done' && (
            <button type="button" onClick={() => { onArchive(menuTask.task, true); setMenuTask(null); }}>
              <Icon name="save" />
              移入历史记录
            </button>
          )}
          {!isActive(menuTask.task) && (
            <>
              <div className="menu-sep" />
              <button
                type="button"
                className="bad"
                onClick={() => { onDelete(menuTask.task); setMenuTask(null); }}
              >
                <Icon name="bin" />
                {menuTask.task.isArchived || menuTask.task.state === 'done'
                  ? '删除记录'
                  : menuTask.task.state === 'paused'
                    ? '删除任务'
                    : '移出队列'}
              </button>
            </>
          )}
        </div>
      )}
      {!historyOn && dragVisual && (() => {
        const t = dragVisual.task;
        const ext = fileExt(t.fileName);
        const isAudio = AUDIO_EXTENSIONS.includes(ext);
        const busy = isActive(t);
        const stageProg = audioProgressMap[t.id] ?? 0;
        const waitingPhase = getWaitingModelPhase(t, stageProg, modelState);
        const pct = taskPercent(t, stageProg);
        return (
          <div
            ref={ghostRef}
            aria-hidden="true"
            className="task drag-ghost"
            style={{
              left: dragVisual.left,
              width: dragVisual.width,
              transform: `translate3d(${dragVisual.initialDx}px, ${dragVisual.initialY}px, 0) rotate(1.6deg) scale(1.02)`,
            }}
          >
            <div className="row task-head">
              <span className="drag-handle" aria-hidden="true">
                <Icon name="grip" />
              </span>
              <span className={`file-badge ${isAudio ? 'audio' : ext}`}>
                <Icon name={isAudio ? 'audio' : 'video'} />
              </span>
              <div className="od-field grow">
                <b className="od-truncate">{t.fileName}</b>
                <small>
                  {formatClock(t.durationMs)}
                  <span>·</span>
                  {formatBytes(t.fileSizeBytes)}
                </small>
              </div>
            </div>
            <div className="progress">
              <div className="stages">
                {busy && (t.state !== 'audio' || waitingPhase === 'after_audio') && (
                  <span className="tag ok"><Icon name="check" />抽音</span>
                )}
                {busy && t.state === 'asr' && (
                  <span className="tag ok"><Icon name="check" />VAD</span>
                )}
                {renderStateTag(t, waitingPhase)}
                <span className={`pct ${waitingPhase ? 'muted' : busy ? 'blue' : 'muted'}`}>
                  {waitingPhase
                    ? '等待就绪'
                    : busy
                      ? t.state === 'asr' && t.totalSegments > 0
                        ? `${t.doneSegments}/${t.totalSegments} 段 · ${pct}%`
                        : `${pct}%`
                      : t.state === 'done'
                        ? `${t.charCount.toLocaleString()} 字`
                        : t.state === 'wait'
                          ? '等待处理'
                          : t.state === 'paused'
                            ? t.totalSegments > 0
                              ? `${t.doneSegments}/${t.totalSegments} 段`
                              : `${pct}%`
                            : t.state === 'cancel'
                              ? t.cacheDir
                                ? '已保留缓存'
                                : '可重新开始'
                              : t.state === 'error'
                                ? '点击重试'
                                : ''}
                </span>
              </div>
              {(busy || t.state === 'paused') && (
                <div className="track" role="progressbar" aria-valuenow={pct} aria-valuemin={0} aria-valuemax={100}>
                  <span style={{ transform: `scaleX(${pct / 100})` }} />
                </div>
              )}
            </div>
          </div>
        );
      })()}
    </>
  );
};
