import React, { useState } from 'react';
import { open } from '@tauri-apps/plugin-dialog';
import type {
  AppConfig,
  BatchProfile,
  CloseBehavior,
  ExportFormat,
  LoadPolicy,
  PreflightReport,
  SaveMode,
  ThemeMode,
} from '../types/ipc';
import { applyTheme, wordsFromText } from '../utils/format';
import { Icon } from './Icons';

interface SettingsDrawerProps {
  config: AppConfig;
  preflight: PreflightReport | null;
  checking: boolean;
  onSave: (next: AppConfig) => Promise<void>;
  onRedetect: () => void;
  onCancel: () => void;
}

export const SettingsDrawer: React.FC<SettingsDrawerProps> = ({
  config,
  preflight,
  checking,
  onSave,
  onRedetect,
  onCancel,
}) => {
  const [draft, setDraft] = useState<AppConfig>(() => ({ ...config }));
  const [error, setError] = useState('');

  const handleThemeSelect = (mode: ThemeMode) => {
    setDraft((prev) => ({ ...prev, theme: mode }));
    applyTheme(mode); // Live preview; reverted on Cancel
  };

  const handleCancel = () => {
    applyTheme(config.theme);
    onCancel();
  };

  const toggleFormat = (fmt: ExportFormat) => {
    setDraft((prev) => {
      const exists = prev.autoSaveFormats.includes(fmt);
      const next = exists
        ? prev.autoSaveFormats.filter((f) => f !== fmt)
        : [...prev.autoSaveFormats, fmt];
      return { ...prev, autoSaveFormats: next };
    });
    setError('');
  };

  const pickExe = async (field: 'pythonPath' | 'ffmpegPath', title: string) => {
    const selected = await open({
      multiple: false,
      directory: false,
      title,
      filters: [{ name: '可执行文件', extensions: ['exe'] }],
    });
    if (typeof selected === 'string' && selected) {
      setDraft((prev) => ({ ...prev, [field]: selected }));
    }
  };

  const pickDir = async (field: 'modelsDir' | 'outputDir', title: string) => {
    const selected = await open({ multiple: false, directory: true, title });
    if (typeof selected === 'string' && selected) {
      setDraft((prev) => ({ ...prev, [field]: selected }));
      setError('');
    }
  };

  const handleSave = async () => {
    if (draft.autoSave && draft.autoSaveFormats.length === 0) {
      setError('请至少选择一种导出格式，或关闭自动保存。');
      return;
    }
    if (draft.autoSave && draft.saveMode === 'custom' && !draft.outputDir.trim()) {
      setError('请先选择指定保存目录。');
      return;
    }
    try {
      const normalized: AppConfig = {
        ...draft,
        globalHotwords: wordsFromText(draft.globalHotwords).join('\n'),
        modelsDir: draft.modelsDir.trim(),
        pythonPath: draft.pythonPath.trim(),
        ffmpegPath: draft.ffmpegPath.trim(),
        outputDir: draft.outputDir.trim(),
      };
      await onSave(normalized);
    } catch (e) {
      setError(String(e));
    }
  };

  const pyHint = draft.pythonPath.trim()
    ? { cls: 'muted', text: `当前手动指定：${draft.pythonPath.trim()}` }
    : preflight?.tools.pythonPath
      ? {
          cls: 'good',
          text: `已自动识别：${preflight.tools.pythonPath}${preflight.tools.pythonIsGlobal ? '（全局环境）' : ''}`,
        }
      : { cls: 'muted', text: '未检测到，请在环境体检中修复或手动指定' };

  const ffHint = draft.ffmpegPath.trim()
    ? { cls: 'muted', text: `当前手动指定：${draft.ffmpegPath.trim()}` }
    : preflight?.tools.ffmpegPath
      ? { cls: 'good', text: `已自动识别：${preflight.tools.ffmpegPath}` }
      : { cls: 'muted', text: '未检测到，请在环境体检中修复或手动指定' };

  const modelsHint = draft.modelsDir.trim()
    ? preflight?.models.ready
      ? { cls: 'good', text: `模型就绪：${draft.modelsDir.trim()}` }
      : { cls: 'warning', text: '目录内尚未检测到完整模型权重' }
    : preflight?.models.detectedCacheDir
      ? { cls: 'blue', text: `已探测到完整缓存：${preflight.models.detectedCacheDir}` }
      : { cls: 'muted', text: '下载模型时选择存放目录，或点击右侧手动指定' };

  return (
    <div className="backdrop drawer-backdrop" onClick={handleCancel}>
      <div className="drawer-card" onClick={(e) => e.stopPropagation()}>
        <div className="row spaced dialog-top">
          <h2>设置</h2>
          <button type="button" className="ico" aria-label="关闭" onClick={handleCancel}>
            <Icon name="close" />
          </button>
        </div>

        <div className="dialog-body">
          <fieldset>
            <h3>模型与性能</h3>
            <label className="od-row">
              <span className="grow">模型加载策略</span>
              <select
                value={draft.loadPolicy}
                onChange={(e) => setDraft({ ...draft, loadPolicy: e.target.value as LoadPolicy })}
              >
                <option value="auto">启动后后台自动预加载</option>
                <option value="lazy">仅拖入文件时懒加载</option>
              </select>
            </label>

            <label className="od-row">
              <span className="grow">显存自动回收</span>
              <select
                value={draft.idleUnloadMinutes === null ? 'never' : String(draft.idleUnloadMinutes)}
                onChange={(e) =>
                  setDraft({
                    ...draft,
                    idleUnloadMinutes: e.target.value === 'never' ? null : Number(e.target.value),
                  })
                }
              >
                <option value="5">闲置 5 分钟后释放</option>
                <option value="10">闲置 10 分钟后释放</option>
                <option value="30">闲置 30 分钟后释放</option>
                <option value="never">不自动释放</option>
              </select>
            </label>

            <div className="od-field" style={{ gap: 6 }}>
              <span>性能批处理档位</span>
              <div className="seg">
                {(
                  [
                    ['eco', '省显存'],
                    ['balanced', '均衡'],
                    ['fast', '极速'],
                  ] as [BatchProfile, string][]
                ).map(([val, label]) => (
                  <button
                    key={val}
                    type="button"
                    className={draft.batchProfile === val ? 'active' : ''}
                    onClick={() => setDraft({ ...draft, batchProfile: val })}
                  >
                    {label}
                  </button>
                ))}
              </div>
            </div>
          </fieldset>

          <fieldset>
            <h3>全局热词</h3>
            <label className="od-field" style={{ gap: 6 }}>
              <span>默认热词词库</span>
              <small>每行一个，新任务默认使用这份词库。</small>
              <textarea
                rows={4}
                spellCheck={false}
                value={draft.globalHotwords}
                placeholder="每行输入一个热词（可选）"
                onChange={(e) => setDraft({ ...draft, globalHotwords: e.target.value })}
              />
            </label>
          </fieldset>

          <fieldset>
            <h3>自动导出</h3>
            <label className="row" style={{ cursor: 'pointer' }}>
              <input
                type="checkbox"
                checked={draft.autoSave}
                onChange={(e) => setDraft({ ...draft, autoSave: e.target.checked })}
              />
              完成后自动保存转写结果
            </label>

            <div className="row format">
              {(['txt', 'srt', 'md'] as ExportFormat[]).map((fmt) => (
                <label key={fmt} className="row" style={{ cursor: draft.autoSave ? 'pointer' : 'default' }}>
                  <input
                    type="checkbox"
                    disabled={!draft.autoSave}
                    checked={draft.autoSaveFormats.includes(fmt)}
                    onChange={() => toggleFormat(fmt)}
                  />
                  .{fmt}
                </label>
              ))}
            </div>

            <div className="od-field" style={{ gap: 6 }}>
              <span>保存位置</span>
              <div className="seg">
                {(
                  [
                    ['source', '原视频所在目录'],
                    ['custom', '指定保存目录'],
                  ] as [SaveMode, string][]
                ).map(([val, label]) => (
                  <button
                    key={val}
                    type="button"
                    disabled={!draft.autoSave}
                    className={draft.saveMode === val ? 'active' : ''}
                    onClick={() => {
                      setDraft({ ...draft, saveMode: val });
                      setError('');
                    }}
                  >
                    {label}
                  </button>
                ))}
              </div>
            </div>

            {draft.autoSave && draft.saveMode === 'custom' && (
              <div className="od-field" style={{ gap: 6 }}>
                <label>指定保存目录</label>
                <div className="row">
                  <input
                    type="text"
                    className="grow small"
                    value={draft.outputDir}
                    placeholder="未配置，请点击右侧选择目录"
                    onChange={(e) => setDraft({ ...draft, outputDir: e.target.value })}
                  />
                  <button type="button" className="outline ico" onClick={() => pickDir('outputDir', '选择保存目录')}>
                    <Icon name="folder" />
                  </button>
                </div>
              </div>
            )}
          </fieldset>

          <fieldset>
            <h3>外观与窗口</h3>
            <div className="od-field" style={{ gap: 6 }}>
              <span>界面主题</span>
              <div className="seg">
                {(
                  [
                    ['light', '浅色'],
                    ['dark', '深色'],
                    ['system', '跟随系统'],
                  ] as [ThemeMode, string][]
                ).map(([val, label]) => (
                  <button
                    key={val}
                    type="button"
                    className={draft.theme === val ? 'active' : ''}
                    onClick={() => handleThemeSelect(val)}
                  >
                    {label}
                  </button>
                ))}
              </div>
            </div>

            <label className="od-row">
              <span className="grow">关闭窗口时</span>
              <select
                value={draft.closeBehavior}
                onChange={(e) => setDraft({ ...draft, closeBehavior: e.target.value as CloseBehavior })}
              >
                <option value="quit">直接退出并释放显存</option>
                <option value="tray">最小化到系统托盘</option>
              </select>
            </label>
          </fieldset>

          <fieldset>
            <div className="spaced">
              <h3>本地工具路径</h3>
              <button type="button" className="link-btn" disabled={checking} onClick={onRedetect}>
                <Icon name={checking ? 'spin' : 'redo'} />
                重新探测
              </button>
            </div>

            <div className="od-field" style={{ gap: 6 }}>
              <label>模型存放目录</label>
              <div className="row">
                <input
                  type="text"
                  className="grow small"
                  value={draft.modelsDir}
                  placeholder="下载模型时选择，或点击右侧手动指定"
                  onChange={(e) => setDraft({ ...draft, modelsDir: e.target.value })}
                />
                {draft.modelsDir && (
                  <button
                    type="button"
                    className="ico"
                    title="恢复自动探测"
                    onClick={() => setDraft({ ...draft, modelsDir: '' })}
                  >
                    <Icon name="close" />
                  </button>
                )}
                <button
                  type="button"
                  className="outline ico"
                  title="选择模型目录"
                  onClick={() => pickDir('modelsDir', '选择模型存放目录')}
                >
                  <Icon name="folder" />
                </button>
              </div>
              <small className={modelsHint.cls}>{modelsHint.text}</small>
            </div>

            <div className="od-field" style={{ gap: 6 }}>
              <label>Python 解释器</label>
              <div className="row">
                <input
                  type="text"
                  className="grow small"
                  value={draft.pythonPath}
                  placeholder="自动识别（留空）· 或点击右侧手动指定"
                  onChange={(e) => setDraft({ ...draft, pythonPath: e.target.value })}
                />
                {draft.pythonPath && (
                  <button
                    type="button"
                    className="ico"
                    title="恢复自动识别"
                    onClick={() => setDraft({ ...draft, pythonPath: '' })}
                  >
                    <Icon name="close" />
                  </button>
                )}
                <button
                  type="button"
                  className="outline ico"
                  title="选择 python.exe"
                  onClick={() => pickExe('pythonPath', '选择 Python 解释器 (python.exe)')}
                >
                  <Icon name="folder" />
                </button>
              </div>
              <small className={pyHint.cls}>{pyHint.text}</small>
            </div>

            <div className="od-field" style={{ gap: 6 }}>
              <label>FFmpeg 路径</label>
              <div className="row">
                <input
                  type="text"
                  className="grow small"
                  value={draft.ffmpegPath}
                  placeholder="自动识别（留空）· 或点击右侧手动指定"
                  onChange={(e) => setDraft({ ...draft, ffmpegPath: e.target.value })}
                />
                {draft.ffmpegPath && (
                  <button
                    type="button"
                    className="ico"
                    title="恢复自动识别"
                    onClick={() => setDraft({ ...draft, ffmpegPath: '' })}
                  >
                    <Icon name="close" />
                  </button>
                )}
                <button
                  type="button"
                  className="outline ico"
                  title="选择 ffmpeg.exe"
                  onClick={() => pickExe('ffmpegPath', '选择 FFmpeg (ffmpeg.exe)')}
                >
                  <Icon name="folder" />
                </button>
              </div>
              <small className={ffHint.cls}>{ffHint.text}</small>
            </div>
          </fieldset>
        </div>

        <div className="row dialog-foot">
          {error && <small className="bad grow">{error}</small>}
          <button type="button" className="outline" onClick={handleCancel}>
            取消
          </button>
          <button type="button" className="primary" onClick={handleSave}>
            保存设置
          </button>
        </div>
      </div>
    </div>
  );
};
