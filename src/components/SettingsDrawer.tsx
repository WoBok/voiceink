import React, { useEffect, useState } from 'react';
import { open } from '@tauri-apps/plugin-dialog';
import { writeText } from '@tauri-apps/plugin-clipboard-manager';
import { MODEL_LIST, getModelSpec } from '../constants/models';
import { api } from '../services/tauri';
import type {
  AiControlStatus,
  AppConfig,
  BatchProfile,
  CloseBehavior,
  DownloadProgressPayload,
  ExportFormat,
  LoadPolicy,
  ModelId,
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
  downloading: boolean;
  downloadRepos: string[];
  dlProgress: Record<string, DownloadProgressPayload>;
  onSave: (next: AppConfig) => Promise<void>;
  onDownloadModel: (modelId: ModelId) => void;
  onRedetect: () => void;
  onToast: (msg: string) => void;
  onCancel: () => void;
}

const DEFAULT_AI_CONTROL = {
  enabled: false,
  allowHeadlessLaunch: true,
  headlessIdleExitMinutes: 15,
  headlessShowTray: true,
  allowDestructive: false,
  fixedPort: null,
  maxFilesPerDir: 100,
};

export const SettingsDrawer: React.FC<SettingsDrawerProps> = ({
  config,
  preflight,
  checking,
  downloading,
  downloadRepos,
  dlProgress,
  onSave,
  onDownloadModel,
  onRedetect,
  onToast,
  onCancel,
}) => {
  const [draft, setDraft] = useState<AppConfig>(() => ({
    ...config,
    fillerTiers: {
      modal: config.fillerTiers?.modal ?? true,
      stutter: config.fillerTiers?.stutter ?? true,
      phrase: config.fillerTiers?.phrase ?? false,
    },
    aiControl: {
      ...DEFAULT_AI_CONTROL,
      ...(config.aiControl ?? {}),
    },
  }));
  const [error, setError] = useState('');
  const [aiStatus, setAiStatus] = useState<AiControlStatus | null>(null);
  const [togglingAi, setTogglingAi] = useState(false);

  useEffect(() => {
    api.getAiControlStatus().then(setAiStatus).catch(() => {});
  }, [config.aiControl?.enabled]);

  const handleToggleAiEnabled = async (enabled: boolean) => {
    setTogglingAi(true);
    setError('');
    setDraft((prev) => ({
      ...prev,
      aiControl: {
        ...DEFAULT_AI_CONTROL,
        ...prev.aiControl,
        enabled,
      },
    }));
    try {
      const next = await api.setAiControlEnabled(enabled);
      setAiStatus(next);
      setDraft((prev) => ({
        ...prev,
        aiControl: {
          ...DEFAULT_AI_CONTROL,
          ...prev.aiControl,
          enabled: next.enabled,
        },
      }));
      onToast(
        next.enabled
          ? next.running
            ? `AI 控制接口已启动（端口 ${next.port}）`
            : 'AI 控制接口已开启'
          : 'AI 控制接口已关闭',
      );
    } catch (e) {
      setDraft((prev) => ({
        ...prev,
        aiControl: {
          ...DEFAULT_AI_CONTROL,
          ...prev.aiControl,
          enabled: !enabled,
        },
      }));
      setError(String(e));
    } finally {
      setTogglingAi(false);
    }
  };

  const updateAi = (patch: Partial<AppConfig['aiControl']>) => {
    setDraft((prev) => ({
      ...prev,
      aiControl: {
        ...DEFAULT_AI_CONTROL,
        ...prev.aiControl,
        ...patch,
      },
    }));
  };

  const handleCopyMcp = async () => {
    const mcpExe = aiStatus?.mcpPath ?? 'voiceink-mcp.exe';
    const snippet = JSON.stringify(
      {
        mcpServers: {
          voiceink: {
            command: mcpExe,
            args: [],
          },
        },
      },
      null,
      2,
    );
    await writeText(snippet);
    onToast('已复制 MCP 配置');
  };

  const handleCopyCli = async () => {
    const cliExe = aiStatus?.cliPath ?? 'voiceink-cli.exe';
    const guide = [
      'VoiceInk 本地命令行调用指引',
      `可执行文件: ${cliExe}`,
      '查询历史: voiceink-cli.exe tasks list --archived true --json',
      '搜索文稿: voiceink-cli.exe search 关键词 --json',
      '提交转写: voiceink-cli.exe transcribe 音视频绝对路径 --json',
      '读取文稿: voiceink-cli.exe transcript 任务ID --limit-chars 8000 --json',
    ].join('\n');
    await writeText(guide);
    onToast('已复制 CLI 指引');
  };

  const handleResetToken = async () => {
    try {
      const next = await api.resetAiControlToken();
      setAiStatus(next);
      onToast('访问密钥已重置');
    } catch (e) {
      setError(String(e));
    }
  };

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
        fillerWords: wordsFromText(draft.fillerWords).join('\n'),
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

  const draftModelSpec = getModelSpec(draft.modelId);
  const isModelReady = (id: string) =>
    Boolean(preflight?.models.availableModels?.find((m) => m.id === id)?.ready);

  const pyHint = draft.pythonPath.trim()
    ? { cls: 'muted', text: `当前手动指定：${draft.pythonPath.trim()}` }
    : preflight?.tools.pythonPath
      ? {
          cls: 'good',
          text: `已自动识别：${preflight.tools.pythonPath}${preflight.tools.pythonIsGlobal ? ' · 全局 Python' : ''}`,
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
            <div className="od-field" style={{ gap: 6 }}>
              <span>识别模型</span>
              <div className="model-list">
                {MODEL_LIST.map((m) => {
                  const isCur = draft.modelId === m.id;
                  const dl = isModelReady(m.id);
                  const isDownloadingThis = downloading && downloadRepos.includes(m.repoId);
                  const dlPct = Math.round(dlProgress[m.repoId]?.percent ?? 0);
                  return (
                    <div
                      key={m.id}
                      role="button"
                      tabIndex={0}
                      className={`model-card${isCur ? ' active' : ''}`}
                      aria-pressed={isCur}
                      onClick={() => {
                        if (dl) setDraft((prev) => ({ ...prev, modelId: m.id }));
                        else if (isDownloadingThis || !downloading) onDownloadModel(m.id);
                      }}
                      onKeyDown={(e) => {
                        if (e.key === 'Enter' || e.key === ' ') {
                          e.preventDefault();
                          if (dl) setDraft((prev) => ({ ...prev, modelId: m.id }));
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
                              已选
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
            </div>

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
            {!draftModelSpec.supportsHotwords && (
              <div className="hot-warn">
                <span>当前所选模型 {draftModelSpec.name} 不支持热词，全局热词仅对精准模型生效</span>
              </div>
            )}
            <label className="od-field" style={{ gap: 6 }}>
              <span>默认热词词库</span>
              <small>每行一个，新任务默认使用这份词库。</small>
              <textarea
                rows={4}
                spellCheck={false}
                value={draft.globalHotwords}
                placeholder="每行输入一个热词"
                onChange={(e) => setDraft({ ...draft, globalHotwords: e.target.value })}
              />
            </label>
          </fieldset>

          <fieldset>
            <h3>口水词过滤</h3>
            <label className="row" style={{ cursor: 'pointer' }}>
              <input
                type="checkbox"
                checked={draft.fillerOn}
                onChange={(e) => setDraft({ ...draft, fillerOn: e.target.checked })}
              />
              默认开启口水词过滤，自动保存也会同步生效
            </label>

            <div className="tier-list">
              <label>
                <input
                  type="checkbox"
                  checked={draft.fillerTiers.modal}
                  onChange={(e) =>
                    setDraft({ ...draft, fillerTiers: { ...draft.fillerTiers, modal: e.target.checked } })
                  }
                />
                <span>
                  <b>语气填充词</b>
                  <small>过滤呃、额、嗯、哎、唉、诶、唔以及英文 um、uh 等纯填充语气词</small>
                </span>
              </label>
              <label>
                <input
                  type="checkbox"
                  checked={draft.fillerTiers.stutter}
                  onChange={(e) =>
                    setDraft({ ...draft, fillerTiers: { ...draft.fillerTiers, stutter: e.target.checked } })
                  }
                />
                <span>
                  <b>卡顿叠词去重</b>
                  <small>合并它它它、几个几个等重复口吃，不影响慢慢、一层一层等正常叠词</small>
                </span>
              </label>
              <label>
                <input
                  type="checkbox"
                  checked={draft.fillerTiers.phrase}
                  onChange={(e) =>
                    setDraft({ ...draft, fillerTiers: { ...draft.fillerTiers, phrase: e.target.checked } })
                  }
                />
                <span>
                  <b>口语垫话</b>
                  <small>仅过滤停顿孤立处的那个、就是说、然后呢、怎么说呢</small>
                </span>
              </label>
            </div>

            <label className="od-field" style={{ gap: 6 }}>
              <span>默认自定义口头禅</span>
              <small>每行或逗号分隔，仅过滤停顿孤立位</small>
              <textarea
                rows={2}
                spellCheck={false}
                value={draft.fillerWords}
                placeholder="每行输入一个口头禅"
                onChange={(e) => setDraft({ ...draft, fillerWords: e.target.value })}
              />
            </label>

            <details className="rule-adv">
              <summary>高级：默认替换规则</summary>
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
                value={draft.fillerRules}
                placeholder="每行一条：查找模式 = 替换结果"
                onChange={(e) => setDraft({ ...draft, fillerRules: e.target.value })}
              />
            </details>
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
            <h3>AI 控制接口</h3>
            <label className="row" style={{ cursor: togglingAi ? 'wait' : 'pointer' }}>
              <input
                type="checkbox"
                checked={draft.aiControl.enabled}
                disabled={togglingAi}
                onChange={(e) => void handleToggleAiEnabled(e.target.checked)}
              />
              启用 AI 控制接口
            </label>
            <small className="muted">切换后立即生效，允许本地 CLI 或 MCP 客户端读取历史并提交转写</small>

            <div className="od-row">
              <span className="grow">当前服务状态</span>
              <span
                className={
                  togglingAi
                    ? 'blue'
                    : aiStatus?.running
                      ? 'good'
                      : 'muted'
                }
              >
                {togglingAi
                  ? draft.aiControl.enabled
                    ? '正在启动…'
                    : '正在关闭…'
                  : aiStatus?.running
                    ? aiStatus.mode === 'headless'
                      ? `后台模式运行中 · 端口 ${aiStatus.port}`
                      : `运行中 · 端口 ${aiStatus.port}`
                    : '未启用'}
              </span>
            </div>

            {aiStatus?.warning && <small className="warning">{aiStatus.warning}</small>}

            <label className="row" style={{ cursor: 'pointer' }}>
              <input
                type="checkbox"
                checked={draft.aiControl.allowHeadlessLaunch}
                onChange={(e) => updateAi({ allowHeadlessLaunch: e.target.checked })}
              />
              允许后台静默启动
            </label>
            <small className="muted">未打开软件时，由 Agent 按需启动无窗口后台服务</small>

            <div className="od-field" style={{ gap: 6 }}>
              <span>后台闲置自动退出</span>
              <div className="seg">
                {[5, 15, 30].map((min) => (
                  <button
                    key={min}
                    type="button"
                    className={draft.aiControl.headlessIdleExitMinutes === min ? 'active' : ''}
                    onClick={() => updateAi({ headlessIdleExitMinutes: min })}
                  >
                    {min} 分钟
                  </button>
                ))}
              </div>
            </div>

            <label className="row" style={{ cursor: 'pointer' }}>
              <input
                type="checkbox"
                checked={draft.aiControl.headlessShowTray}
                onChange={(e) => updateAi({ headlessShowTray: e.target.checked })}
              />
              后台模式显示托盘图标
            </label>
            <small className="muted">方便随时查看任务或手动退出</small>

            <label className="row" style={{ cursor: 'pointer' }}>
              <input
                type="checkbox"
                checked={draft.aiControl.allowDestructive}
                onChange={(e) => updateAi({ allowDestructive: e.target.checked })}
              />
              允许删除与覆盖操作
            </label>
            <small className="muted">开启后 AI 可删除历史记录或覆盖已有导出文件</small>

            <div className="row" style={{ gap: 8, flexWrap: 'wrap', marginTop: 4 }}>
              <button type="button" className="outline" onClick={handleCopyMcp}>
                复制 MCP 配置
              </button>
              <button type="button" className="outline" onClick={handleCopyCli}>
                复制 CLI 指引
              </button>
              <button
                type="button"
                className="outline"
                disabled={!aiStatus?.running}
                onClick={handleResetToken}
              >
                重置访问密钥
              </button>
            </div>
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
                  placeholder="自动识别，留空即可"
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
                  onClick={() => pickExe('pythonPath', '选择 Python 解释器')}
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
                  placeholder="自动识别，留空即可"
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
                  onClick={() => pickExe('ffmpegPath', '选择 FFmpeg 程序')}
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
