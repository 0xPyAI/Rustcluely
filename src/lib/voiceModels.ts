import type { AppSettings, WhisperModelId, WhisperModelSpec } from './types';

export const voiceModels = {
  'nemotron-streaming-en-0.6b': {
    name: 'NVIDIA Nemotron 0.6B',
    detail: 'English only · Streaming captions · 560 ms chunks',
    englishOnly: true,
    previewMb: 662,
  },
  'base.en.q5_1': {
    name: 'Whisper Base',
    detail: 'English only · Smallest download',
    englishOnly: true,
    previewMb: 60,
  },
  'small.q5_0': {
    name: 'Whisper Small',
    detail: 'Multilingual · Compact model',
    englishOnly: false,
    previewMb: 190,
  },
  'large-v3-turbo-q5_0': {
    name: 'Whisper Large v3 Turbo',
    detail: 'Multilingual · Large model',
    englishOnly: false,
    previewMb: 574,
  },
} satisfies Record<WhisperModelId, {
  name: string;
  detail: string;
  englishOnly: boolean;
  previewMb: number;
}>;

// A browser preview has no Tauri catalog or access to the user's installed files.
export function previewVoiceModels(): WhisperModelSpec[] {
  return (Object.keys(voiceModels) as WhisperModelId[]).map((id) => ({
    id,
    filename: '',
    url: '',
    approxMb: voiceModels[id].previewMb,
    installed: false,
  }));
}

export function selectVoiceModel(
  settings: AppSettings,
  id: WhisperModelId,
  language = settings.whisperLanguage
) {
  settings.sttEngine = 'local_whisper';
  settings.whisperModel = id;
  settings.whisperLanguage = voiceModels[id]?.englishOnly ? 'en' : language;
}
