import type { AppSettings, LlmProviderId, WhisperModelSpec } from './types';

export interface FeatureReadiness {
  ready: boolean;
  shortReason: string;
  message: string;
  needsSettings: boolean;
}

const PROVIDER_LABELS: Record<LlmProviderId, string> = {
  gemini: 'Gemini',
  groq: 'Groq',
  openrouter: 'OpenRouter',
  openai: 'OpenAI',
  anthropic: 'Anthropic',
  ollama: 'Ollama',
  custom: 'Custom',
};

const READY_STATUS: FeatureReadiness = {
  ready: true,
  shortReason: '',
  message: '',
  needsSettings: false,
};

/** Checks whether the active speech-to-text engine has its local model or API key ready. */
export function checkVoiceReadiness(
  settings: AppSettings,
  apiKeysConfigured: Record<string, boolean>,
  whisperModels: WhisperModelSpec[]
): FeatureReadiness {
  switch (settings.localOnly ? 'local_whisper' : settings.sttEngine) {
    case 'local_whisper': {
      if (whisperModels.length > 0) {
        const spec = whisperModels.find((m) => m.id === settings.whisperModel);
        if (!spec?.installed && spec?.repairFiles?.length) {
          return {
            ready: false,
            shortReason: 'Voice model needs repair',
            message: `Voice model (${settings.whisperModel}) failed verification. Open Settings -> Audio & Whisper and choose Repair.`,
            needsSettings: true,
          };
        }
        if (!spec?.installed) {
          return {
            ready: false,
            shortReason: 'Voice model not downloaded',
            message: `Voice model (${settings.whisperModel}) not downloaded. Open Settings -> Audio & Whisper to download it.`,
            needsSettings: true,
          };
        }
      }
      return READY_STATUS;
    }
    case 'groq_whisper':
      if (!apiKeysConfigured.groq) {
        return {
          ready: false,
          shortReason: 'Groq API key not set',
          message: 'Groq API key not set for Voice. Add it in Settings -> AI Models or switch to Offline Voice.',
          needsSettings: true,
        };
      }
      return READY_STATUS;
    case 'deepgram':
      if (!apiKeysConfigured.deepgram) {
        return {
          ready: false,
          shortReason: 'Deepgram API key not set',
          message: 'Deepgram API key not set. Add it in Settings -> Audio & Whisper.',
          needsSettings: true,
        };
      }
      return READY_STATUS;
    case 'azure_rest':
      if (!apiKeysConfigured.azure_speech) {
        return {
          ready: false,
          shortReason: 'Azure Speech key not set',
          message: 'Azure Speech key not set. Add it in Settings -> Audio & Whisper.',
          needsSettings: true,
        };
      }
      if (!apiKeysConfigured.azure_region) {
        return {
          ready: false,
          shortReason: 'Azure Region not set',
          message: 'Azure Speech region not set (e.g. eastus). Add it in Settings -> Audio & Whisper.',
          needsSettings: true,
        };
      }
      return READY_STATUS;
    case 'gemini_live':
      if (!apiKeysConfigured.gemini) {
        return {
          ready: false,
          shortReason: 'Gemini API key not set',
          message:
            'Gemini Live uses your Gemini API key. Add it in Settings -> AI Models or switch to Offline Voice.',
          needsSettings: true,
        };
      }
      return READY_STATUS;
  }
}

export function isLocalRoute(route: AppSettings['routes'][number]) {
  if (route.provider !== 'ollama' && route.provider !== 'custom') return false;
  const raw = route.baseUrl?.trim() || (route.provider === 'ollama' ? 'http://127.0.0.1:11434' : '');
  try {
    const url = new URL(raw);
    return ['http:', 'https:'].includes(url.protocol) && !url.username && !url.password &&
      (url.hostname === 'localhost' || url.hostname === '[::1]' || /^127\.\d+\.\d+\.\d+$/.test(url.hostname));
  } catch { return false; }
}

export function availableRoutes(settings: AppSettings, keys: Record<string, boolean>) {
  return settings.routes.filter((r) => {
    if (!r.enabled || !r.model.trim() || (settings.localOnly && !isLocalRoute(r))) return false;
    if (r.provider === 'custom' || r.provider === 'ollama') {
      const base = r.baseUrl?.trim();
      if (!base) return r.provider === 'ollama';
      try {
        const url = new URL(base);
        return ['http:', 'https:'].includes(url.protocol) &&
          (r.provider !== 'custom' || url.hostname.replace(/\.+$/, '') !== 'api.example.com');
      } catch { return false; }
    }
    return Boolean(keys[r.provider]);
  });
}

export function checkAiReadiness(
  settings: AppSettings,
  apiKeysConfigured: Record<string, boolean>
): FeatureReadiness {
  if (availableRoutes(settings, apiKeysConfigured).length) return READY_STATUS;
  if (settings.localOnly) return {
    ready: false, shortReason: 'Local model needed', needsSettings: true,
    message: 'Local only is on. Enable Ollama or a Custom endpoint on this PC in Preferences → AI Models.',
  };
  const candidates = settings.routes.filter((r) => r.enabled);
  if (candidates.length === 0) {
    return {
      ready: false,
      shortReason: 'No AI provider enabled',
      message: 'No AI provider enabled. Set one in Settings -> AI Models.',
      needsSettings: true,
    };
  }

  const route = candidates[0];
  const primary = PROVIDER_LABELS[route.provider] ?? route.provider;
  if (!route.model.trim()) return {
    ready: false, shortReason: primary + ' model missing', needsSettings: true,
    message: 'Set a model name for ' + primary + ' in Settings -> AI Models.',
  };
  if (route.provider === 'custom' || route.provider === 'ollama') return {
    ready: false, shortReason: primary + ' Base URL missing or invalid', needsSettings: true,
    message: 'Set a valid ' + primary + ' Base URL in Settings -> AI Models.',
  };
  return {
    ready: false,
    shortReason: `${primary} API key not set`,
    message: `AI API key not set (${primary}). Open Settings -> AI Models to add a key or enable Ollama.`,
    needsSettings: true,
  };
}

/** Returns true when an error message refers to missing Settings credentials or models. */
export function errorNeedsSettingsAction(err: string): boolean {
  const lower = err.toLowerCase();
  return (
    lower.includes('settings') ||
    lower.includes('api key') ||
    lower.includes('not downloaded') ||
    lower.includes('not set') ||
    lower.includes('all ai routes failed') ||
    lower.includes('401') ||
    lower.includes('403')
  );
}
