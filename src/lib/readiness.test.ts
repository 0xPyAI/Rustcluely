import { describe, expect, it } from 'vitest';
import { defaultSettings } from '../stores/app.svelte';
import {
  checkAiReadiness,
  checkVoiceReadiness,
  errorNeedsSettingsAction,
} from './readiness';
import type { WhisperModelSpec } from './types';

function makeModels(installed: boolean): WhisperModelSpec[] {
  return [
    {
      id: 'small.q5_0',
      filename: 'ggml-small-q5_0.bin',
      url: 'https://example.com/small.bin',
      approxMb: 190,
      installed,
    },
  ];
}

describe('feature readiness checks', () => {
  it('flags missing local whisper model and clears once installed', () => {
    const s = structuredClone(defaultSettings);
    const missing = checkVoiceReadiness(s, {}, makeModels(false));
    expect(missing.ready).toBe(false);
    expect(missing.shortReason).toContain('not downloaded');
    expect(missing.message).toContain('small.q5_0');

    const ready = checkVoiceReadiness(s, {}, makeModels(true));
    expect(ready.ready).toBe(true);
  });

  it('distinguishes a damaged local model from a missing model', () => {
    const models = makeModels(false);
    models[0].repairFiles = [models[0].filename];
    const result = checkVoiceReadiness(defaultSettings, {}, models);
    expect(result.ready).toBe(false);
    expect(result.needsSettings).toBe(true);
    expect(result.message).toContain('Repair');
  });

  it('flags missing cloud voice STT API keys', () => {
    const s = structuredClone(defaultSettings);
    s.sttEngine = 'groq_whisper';
    expect(checkVoiceReadiness(s, {}, []).ready).toBe(false);
    expect(checkVoiceReadiness(s, { groq: true }, []).ready).toBe(true);

    s.sttEngine = 'deepgram';
    expect(checkVoiceReadiness(s, {}, []).ready).toBe(false);
    expect(checkVoiceReadiness(s, { deepgram: true }, []).ready).toBe(true);

    s.sttEngine = 'azure_rest';
    expect(checkVoiceReadiness(s, {}, []).ready).toBe(false);
    expect(checkVoiceReadiness(s, { azure_speech: true }, []).ready).toBe(false);
    expect(checkVoiceReadiness(s, { azure_speech: true, azure_region: true }, []).ready).toBe(true);

    s.sttEngine = 'gemini_live';
    const missing = checkVoiceReadiness(s, {}, []);
    expect(missing.ready).toBe(false);
    expect(missing.message).toContain('Settings -> AI Models');
    expect(checkVoiceReadiness(s, { gemini: true }, []).ready).toBe(true);
  });

  it('requires API key for default Gemini unless Ollama or custom route is configured', () => {
    const s = structuredClone(defaultSettings);
    const missing = checkAiReadiness(s, {});
    expect(missing.ready).toBe(false);
    expect(missing.shortReason).toBe('Gemini API key not set');

    expect(checkAiReadiness(s, { gemini: true }).ready).toBe(true);

    const ollamaSettings = structuredClone(defaultSettings);
    ollamaSettings.routes = ollamaSettings.routes.map((r) => ({
      ...r,
      enabled: r.provider === 'ollama',
    }));
    expect(checkAiReadiness(ollamaSettings, {}).ready).toBe(true);

    const groqSelected = structuredClone(defaultSettings);
    groqSelected.routes = groqSelected.routes.map((r) => ({
      ...r,
      enabled: r.provider === 'groq',
    }));
    expect(checkAiReadiness(groqSelected, { gemini: true }).ready).toBe(false);
    groqSelected.localOnly = true;
    expect(checkAiReadiness(groqSelected, { groq: true }).ready).toBe(false);
    ollamaSettings.localOnly = true;
    expect(checkAiReadiness(ollamaSettings, {}).ready).toBe(true);
    ollamaSettings.routes.find((r) => r.provider === 'ollama')!.baseUrl = 'https://localhost.example.org';
    expect(checkAiReadiness(ollamaSettings, {}).ready).toBe(false);

    // Voice-only Deepgram STT key alone must not count as an LLM key.
    expect(checkAiReadiness(s, { deepgram: true }).ready).toBe(false);

    // Custom key with disabled Custom or placeholder baseUrl must not mark AI ready.
    expect(checkAiReadiness(s, { custom: true }).ready).toBe(false);
  });

  it('shows the real missing field for an invalid model or endpoint', () => {
    const settings = structuredClone(defaultSettings);
    const custom = settings.routes.find(r => r.provider === 'custom')!;
    custom.enabled = true;
    settings.routes = [custom];
    for (const value of ['https://API.EXAMPLE.COM/v1/', 'bad-address', 'file:///tmp/model']) {
      custom.baseUrl = value;
      const result = checkAiReadiness(settings, { custom: true });
      expect(result.ready).toBe(false);
      expect(result.message).toContain('Base URL');
    }
    custom.baseUrl = 'http://localhost:8080';
    expect(checkAiReadiness(settings, {}).ready).toBe(true);
    custom.model = ' ';
    expect(checkAiReadiness(settings, {}).message).toContain('model name');
  });

  it('identifies errors that should offer Set in Settings action', () => {
    expect(errorNeedsSettingsAction('Voice model (small.q5_0) not downloaded.')).toBe(true);
    expect(errorNeedsSettingsAction('Groq API key not set')).toBe(true);
    expect(errorNeedsSettingsAction('Copied snippet instead')).toBe(false);
  });
});
