export type ModelId = 'fun-asr-nano' | 'sensevoice-small';

export interface ModelSpec {
  id: ModelId;
  name: string;
  repoId: string;
  badge: string;
  sizeLabel: string;
  langs: string;
  desc: string;
  supportsHotwords: boolean;
}

export const VAD_REPO_ID = 'iic/speech_fsmn_vad_zh-cn-16k-common-pytorch';

export const MODELS: Record<ModelId, ModelSpec> = {
  'fun-asr-nano': {
    id: 'fun-asr-nano',
    name: 'Fun-ASR-Nano-2512',
    repoId: 'FunAudioLLM/Fun-ASR-Nano-2512',
    badge: '精准',
    sizeLabel: '约 1.6 GB',
    langs: '中英混合',
    desc: '中英混讲准确度高，支持自定义热词',
    supportsHotwords: true,
  },
  'sensevoice-small': {
    id: 'sensevoice-small',
    name: 'SenseVoiceSmall',
    repoId: 'iic/SenseVoiceSmall',
    badge: '极速',
    sizeLabel: '约 900 MB',
    langs: '中英日韩粤',
    desc: '非自回归极速识别，显存占用低，仅输出纯文字，不支持热词',
    supportsHotwords: false,
  },
};

export const MODEL_LIST: ModelSpec[] = [
  MODELS['fun-asr-nano'],
  MODELS['sensevoice-small'],
];

export function getModelSpec(id?: string | null): ModelSpec {
  if (id === 'sensevoice-small') return MODELS['sensevoice-small'];
  return MODELS['fun-asr-nano'];
}

export function repoDisplayName(repoId: string): string {
  if (repoId === VAD_REPO_ID) return 'fsmn-vad';
  const match = MODEL_LIST.find((m) => m.repoId === repoId);
  return match ? match.name : repoId;
}
