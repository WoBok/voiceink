export const BRAND = {
  nameZh: '声印',
  nameEn: 'VoiceInk',
  title: '声印 · VoiceInk',
  id: 'com.voiceink.desktop',
  asrRepo: 'FunAudioLLM/Fun-ASR-Nano-2512',
  vadRepo: 'iic/speech_fsmn_vad_zh-cn-16k-common-pytorch',
} as const;

export const MEDIA_EXTENSIONS = [
  'mp4',
  'mkv',
  'mov',
  'avi',
  'webm',
  'm4v',
  'mp3',
  'wav',
  'm4a',
  'flac',
  'aac',
  'ogg',
] as const;

export const AUDIO_EXTENSIONS = ['mp3', 'wav', 'm4a', 'flac', 'aac', 'ogg'];
