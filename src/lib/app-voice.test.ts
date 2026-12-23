// @vitest-environment jsdom
import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

// A fake Tauri bridge: records every command and keeps every event listener of the window.
const tauri = vi.hoisted(() => ({
  label: 'pill',
  targets: new Map<string, string | undefined>(),
  handlers: new Map<string, (event: { payload: unknown }) => void>(),
  calls: [] as Array<{ cmd: string; args?: Record<string, unknown> }>,
  respond: (_cmd: string, _args?: Record<string, unknown>): unknown => undefined,
}));

vi.mock('@tauri-apps/api/core', () => ({
  isTauri: () => true,
  invoke: async (cmd: string, args?: Record<string, unknown>) => {
    tauri.calls.push({ cmd, args });
    return tauri.respond(cmd, args);
  },
}));
vi.mock('@tauri-apps/api/event', () => ({
  listen: async (event: string, handler: (e: { payload: unknown }) => void, options?: { target: string }) => {
    tauri.targets.set(event, options?.target);
    tauri.handlers.set(event, handler);
    return () => tauri.handlers.delete(event);
  },
}));
vi.mock('@tauri-apps/api/window', () => ({
  getCurrentWindow: () => ({ label: tauri.label }),
}));
vi.mock('@tauri-apps/api/webview', () => ({
  getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }),
}));
vi.mock('@tauri-apps/plugin-clipboard-manager', () => ({ writeText: async () => {} }));

import App from '../App.svelte';
import { defaultSettings } from '../stores/app.svelte';
import type { AppSettings } from './types';

const STEALTH = { captureExcluded: true, nonActivating: true, layeredStripped: true, summary: 'ok' };
const MIC_TITLE = 'Toggle real-time speech listening (Alt+R)';

function emit(event: string, payload: unknown) {
  const handler = tauri.handlers.get(event);
  if (!handler) throw new Error(`no listener for ${event}`);
  handler({ payload });
}

async function settle() {
  for (let i = 0; i < 5; i += 1) {
    await new Promise((resolve) => setTimeout(resolve, 0));
  }
  flushSync();
}

function count(cmd: string) {
  return tauri.calls.filter((c) => c.cmd === cmd).length;
}

describe('pill voice listener', () => {
  let target: HTMLDivElement;
  let app: ReturnType<typeof mount>;
  let backendSettings: AppSettings;

  beforeEach(async () => {
    tauri.handlers.clear();
    tauri.targets.clear();
    tauri.calls.length = 0;
    backendSettings = { ...structuredClone(defaultSettings), onboardingCompleted: true };
    tauri.respond = (cmd) => {
      switch (cmd) {
        case 'get_app_state':
          return {
            os: 'windows',
            voiceShortcut: 'Alt+R',
            settings: structuredClone(backendSettings),
            stealth: STEALTH,
            visibility: {
              hudVisible: true,
              answerOpen: false,
              settingsOpen: false,
              snipperOpen: false,
              onboardingOpen: false,
              focusUnlocked: false,
            },
            apiKeysConfigured: { gemini: true },
          };
        case 'is_settings_shortcut_registered':
          return true;
        case 'list_whisper_models':
          return ['base.en', 'small.q5_0', 'large-v3-turbo-q5_0'].map((id) => ({
            id,
            filename: `${id}.bin`,
            url: '',
            approxMb: 1,
            installed: true,
          }));
        case 'update_settings':
          return STEALTH;
        default:
          return undefined;
      }
    };
    target = document.createElement('div');
    document.body.appendChild(target);
    app = mount(App, { target });
    await settle();
  });

  afterEach(() => {
    unmount(app);
    target.remove();
  });

  async function clickMic() {
    const mic = target.querySelector(`button[title="${MIC_TITLE}"]`) as HTMLButtonElement | null;
    expect(mic).not.toBeNull();
    mic!.click();
    await settle();
  }

  it.each([
    ['Alt+Shift+M', 'Toggle real-time speech listening (Alt+Shift+M)'],
    [null, 'Toggle real-time speech listening'],
  ])('shows only the registered voice shortcut (%s)', async (voiceShortcut, expected) => {
    await unmount(app);
    const respond = tauri.respond;
    tauri.respond = (cmd) => cmd === 'get_app_state'
      ? { ...(respond(cmd) as object), voiceShortcut }
      : respond(cmd);
    app = mount(App, { target });
    await settle();
    expect(target.querySelector('button[title="' + expected + '"]')).not.toBeNull();
    expect(target.querySelector('button[title="' + MIC_TITLE + '"]')).toBeNull();
  });

  it('does not report a failed log request as another unhandled rejection', async () => {
    tauri.respond = (cmd) => {
      if (cmd === 'log_frontend_event') throw new Error('IPC unavailable');
    };
    window.dispatchEvent(new ErrorEvent('error', { message: 'test error' }));
    await settle();
    expect(count('log_frontend_event')).toBe(1);
  });

  it('pauses all work without wiping, disarms Auto-Watch and does not restart on resume', async () => {
    await clickMic();
    backendSettings.liveWatchEnabled = true;
    backendSettings.liveWatchIntervalMs = 1200;
    vi.useFakeTimers();
    try {
      emit('hud:settings-updated', structuredClone(backendSettings));
      flushSync();
      await vi.advanceTimersByTimeAsync(1300);
      expect(count('capture_and_solve')).toBe(1);
      target.querySelector<HTMLButtonElement>('[aria-label="Pause all"]')!.click();
      expect(tauri.calls.at(-1)).toMatchObject({ cmd: 'set_privacy_pause', args: { paused: true } });
      emit('hud:privacy-paused', true);
      flushSync();
      emit('hud:shortcut-mic', {});
      await vi.advanceTimersByTimeAsync(4000);
      expect(count('capture_and_solve')).toBe(1);
      expect(target.textContent).toContain('Resume');
      target.querySelector<HTMLButtonElement>('[aria-label="Resume"]')!.click();
      expect(tauri.calls.at(-1)).toMatchObject({ cmd: 'set_privacy_pause', args: { paused: false } });
      emit('hud:privacy-paused', false);
      flushSync();
      await vi.advanceTimersByTimeAsync(3500);
      expect(count('capture_and_solve')).toBe(1);
      expect(count('start_listening')).toBe(1);
      expect(count('panic_wipe_hud')).toBe(0);
      expect(target.textContent).not.toContain('LIVE');
    } finally {
      vi.useRealTimers();
    }
  });

  it('rejects delayed focus replies that predate Pause', async () => {
    const respond = tauri.respond;
    let release!: () => void;
    const stale = new Promise(resolve => {
      release = () => resolve({ ...(respond('get_app_state') as object), paused: false });
    });
    tauri.respond = (cmd) => cmd === 'get_app_state' ? stale : respond(cmd);
    window.dispatchEvent(new Event('focus'));
    emit('hud:privacy-paused', true);
    release();
    await settle();
    expect(target.querySelector('[aria-label="Resume"]')).toBeTruthy();
    emit('hud:shortcut-mic', {});
    await settle();
    expect(count('start_listening')).toBe(0);
  });

  it('ignores older session snapshots after a chat has been deleted', async () => {
    const session = (id: string) => ({ id, title: id, createdAt: 1, updatedAt: 1, entries: [] });
    const respond = tauri.respond;
    tauri.respond = (cmd) => cmd === 'get_app_state'
      ? { ...(respond(cmd) as object), chats: [session('old')], activeChatId: 'old', chatRevision: 3 }
      : respond(cmd);
    emit('hud:chats-updated', { sessions: [session('new')], activeSessionId: 'new', revision: 5 });
    emit('hud:chats-updated', { sessions: [session('old')], activeSessionId: 'old', revision: 4 });
    window.dispatchEvent(new Event('focus'));
    await settle();
    emit('hud:shortcut-snap', {});
    await settle();
    expect(tauri.calls.find(c => c.cmd === 'capture_and_solve')?.args?.sessionId).toBe('new');
  });

  it('shows unsaved recovery, overload and the shortcut actually registered by Windows', async () => {
    emit('hud:storage-warning','Unsaved chat changes');
    flushSync();
    expect(target.textContent).toContain('Unsaved chat changes');
    Array.from(target.querySelectorAll('button')).find(b => b.textContent?.includes('Save again'))!.click();
    expect(count('retry_chat_save')).toBe(1);
    emit('hud:storage-warning',null);
    emit('hud:audio-overload','Some audio was lost');
    emit('hud:shortcuts-changed', [
      { id: 'snap', requested: 'Ctrl+Shift+S', registered: null, error: 'In use' },
      { id: 'voice', requested: 'Ctrl+Alt+K', registered: 'Ctrl+Alt+K' },
    ]);
    flushSync();
    expect(target.textContent).toContain('Some audio was lost');
    expect(target.querySelector('button[title="Toggle real-time speech listening (Ctrl+Alt+K)"]')).toBeTruthy();
    expect(target.querySelector('button[title*="Ctrl+Shift+S"]')).toBeNull();
  });

  it('stays LIVE after an audio error while the backend still records', async () => {
    await clickMic();
    expect(count('start_listening')).toBe(1);
    expect(target.textContent).toContain('LIVE');

    // A failed turn or one lost source: the backend keeps recording, so the pill stays LIVE.
    emit('hud:audio-error', 'final transcription failed: HTTP 503');
    await settle();
    expect(target.textContent).toContain('LIVE');

    // So one click stops the listener (before, it started a second capture).
    await clickMic();
    expect(count('stop_listening')).toBe(1);
    expect(count('start_listening')).toBe(1);
    expect(target.textContent).not.toContain('LIVE');
  });

  it('shows the stop when the backend reports that listening ended', async () => {
    await clickMic();
    emit('hud:audio-error', 'Microphone audio disconnected/unavailable: device invalidated');
    emit('hud:listening-changed', false);
    await settle();
    expect(target.textContent).not.toContain('LIVE');
  });

  it('leaves the listener restart to the backend when a voice setting changes', async () => {
    await clickMic();
    const audioMode = target.querySelector(
      'button[title="Audio channel mode: Dual / Loopback / Mic"]'
    ) as HTMLButtonElement | null;
    expect(audioMode).not.toBeNull();
    audioMode!.click();
    await settle();

    // The pill only saves; update_settings restarts the running listener for every window.
    const saved = tauri.calls.filter((c) => c.cmd === 'update_settings');
    expect(saved).toHaveLength(1);
    expect((saved[0].args?.next as AppSettings).audioSourceMode).toBe('loopback');
    expect(count('stop_listening')).toBe(0);
    expect(count('start_listening')).toBe(1);
    expect(target.textContent).toContain('LIVE');
  });

  it('serializes update_settings writes and ignores older settings-updated revisions', async () => {
    const pending: Array<{ args?: Record<string, unknown>; resolve: (v: unknown) => void }> = [];
    const baseRespond = tauri.respond;
    tauri.respond = (cmd, args) => {
      if (cmd === 'update_settings') {
        return new Promise((resolve) => pending.push({ args, resolve }));
      }
      return baseRespond(cmd, args);
    };
    const modeBtn = () =>
      target.querySelector('button[title="Audio channel mode: Dual / Loopback / Mic"]') as HTMLButtonElement;
    const emitSettings = (audioSourceMode: AppSettings['audioSourceMode'], revision: number, typerWpm = 88) => {
      emit('hud:settings-updated', {
        ...structuredClone(backendSettings),
        audioSourceMode,
        typerWpm,
        settingsRevision: revision,
      });
      flushSync();
    };

    modeBtn().click();
    await settle();
    expect(pending).toHaveLength(1);
    modeBtn().click();
    await settle();
    // Second write is queued behind the first write's IPC.
    expect(pending).toHaveLength(1);

    // Write 1 saved event arrives while write 2 is queued: must not clobber optimistic write 2.
    backendSettings.audioSourceMode = 'loopback';
    emitSettings('loopback', 2);
    expect(modeBtn().textContent?.trim()).toBe('MIC');
    pending[0].resolve(STEALTH);
    await settle();
    expect(pending).toHaveLength(2);
    expect((pending[1].args?.next as AppSettings).audioSourceMode).toBe('mic');

    backendSettings.audioSourceMode = 'mic';
    emitSettings('mic', 3);
    pending[1].resolve(STEALTH);
    await settle();
    expect(modeBtn().textContent?.trim()).toBe('MIC');

    // Stale event with lower revision is ignored.
    emitSettings('loopback', 2);
    await settle();
    expect(modeBtn().textContent?.trim()).toBe('MIC');

    // Non-readiness settings fields do not trigger a full bootstrap refresh.
    const stateReadsBefore = count('get_app_state');
    emitSettings('mic', 4, 120);
    await settle();
    expect(count('get_app_state')).toBe(stateReadsBefore);

    // Routine visibility events do not trigger a readiness refresh either.
    emit('hud:visibility-changed', {
      hudVisible: true,
      answerOpen: true,
      settingsOpen: true,
      snipperOpen: false,
      onboardingOpen: false,
      focusUnlocked: false,
    });
    await settle();
    expect(count('get_app_state')).toBe(stateReadsBefore);

    // Changing a readiness field (sttEngine) does trigger a refresh.
    emit('hud:settings-updated', {
      ...structuredClone(backendSettings),
      audioSourceMode: 'mic',
      sttEngine: 'groq_whisper',
      settingsRevision: 5,
    });
    await settle();
    expect(count('get_app_state')).toBeGreaterThan(stateReadsBefore);
  });

  it('coalesces overlapping readiness refreshes into one run plus one follow-up', async () => {
    const stateCalls: Array<(v: unknown) => void> = [];
    const baseRespond = tauri.respond;
    tauri.respond = (cmd, args) => {
      if (cmd === 'get_app_state') {
        return new Promise((resolve) => stateCalls.push(resolve));
      }
      return baseRespond(cmd, args);
    };
    window.dispatchEvent(new Event('focus'));
    window.dispatchEvent(new Event('focus'));
    document.dispatchEvent(new Event('visibilitychange'));
    await settle();
    expect(stateCalls).toHaveLength(1);

    const bootPayload = () => ({
      os: 'windows',
      voiceShortcut: 'Alt+R',
      settings: structuredClone(backendSettings),
      stealth: STEALTH,
      visibility: { hudVisible: true, answerOpen: false, settingsOpen: false },
      apiKeysConfigured: { gemini: true },
    });
    stateCalls[0](bootPayload());
    await settle();
    expect(stateCalls).toHaveLength(2);
    stateCalls[1](bootPayload());
    await settle();
    expect(stateCalls).toHaveLength(2);
  });

  it('ignores mic double-clicks while a toggle IPC is in flight', async () => {
    let releaseStart!: () => void;
    tauri.respond = (cmd) => {
      if (cmd === 'start_listening') return new Promise<void>((resolve) => { releaseStart = () => resolve(); });
      return undefined;
    };
    const mic = () => target.querySelector(`button[title="${MIC_TITLE}"]`) as HTMLButtonElement;
    mic().click();
    mic().click();
    await settle();
    expect(count('start_listening')).toBe(1);
    releaseStart();
    await settle();
    expect(target.textContent).toContain('LIVE');

    let releaseStop!: () => void;
    tauri.respond = (cmd) => {
      if (cmd === 'stop_listening') return new Promise<void>((resolve) => { releaseStop = () => resolve(); });
      return undefined;
    };
    mic().click();
    mic().click();
    await settle();
    expect(count('stop_listening')).toBe(1);
    expect(count('start_listening')).toBe(1);
    releaseStop();
    await settle();
    expect(target.textContent).not.toContain('LIVE');
  });
});

describe('offline voice setup', () => {
  const nemotron = 'nemotron-streaming-en-0.6b';
  const catalog = [
    { id: nemotron, approxMb: 662 },
    { id: 'base.en.q5_1', approxMb: 60 },
    { id: 'small.q5_0', approxMb: 190 },
    { id: 'large-v3-turbo-q5_0', approxMb: 574 },
  ].map((model) => ({ ...model, installed: false, filename: '', url: '' }));
  let target: HTMLDivElement;
  let app: ReturnType<typeof mount>;

  function button(label: string) {
    const found = Array.from(target.querySelectorAll('button')).find((b) =>
      b.getAttribute('aria-label') === label || b.textContent?.includes(label)
    );
    if (!found) throw new Error(`Missing button: ${label}`);
    return found;
  }

  function click(label: string) {
    button(label).click();
    flushSync();
  }

  function progress(status: string, percent: number, error?: string) {
    emit('hud:voice-model-progress', {
      modelId: nemotron, status, percent, error,
      downloadedBytes: percent * 6_620_000, totalBytes: 662_000_000,
      done: ['done', 'error', 'cancelled'].includes(status),
    });
    flushSync();
  }

  beforeEach(async () => {
    tauri.label = 'onboarding';
    tauri.handlers.clear();
    tauri.targets.clear();
    tauri.calls.length = 0;
    tauri.respond = (cmd) => {
      if (cmd === 'get_app_state') return {
        settings: { ...structuredClone(defaultSettings), sttEngine: 'deepgram', whisperLanguage: 'hi' },
        stealth: STEALTH, visibility: {}, apiKeysConfigured: {},
      };
      if (cmd === 'get_candidate_profile') return { resumeSummary: '', targetRole: '', jobDescription: '' };
      if (cmd === 'get_app_logs') return [];
      if (cmd === 'list_whisper_models') return structuredClone(catalog);
      return undefined;
    };
    target = document.createElement('div');
    document.body.appendChild(target);
    app = mount(App, { target });
    await settle();
    if (target.textContent?.includes('Skip')) click('Skip');
    click('Continue');
    click('Continue');
  });

  afterEach(async () => {
    await unmount(app);
    target.remove();
    tauri.label = 'pill';
  });

  it('loads the desktop catalog and offers all four models without starting a download', () => {
    expect(count('list_whisper_models')).toBe(1);
    expect(tauri.targets.get('hud:voice-model-progress')).toBe('onboarding');
    expect(target.querySelectorAll('button[aria-label^="Download "]')).toHaveLength(4);
    expect(target.textContent).toContain('NVIDIA Nemotron 0.6B');
    expect(target.textContent).toContain('~662 MB');
    expect(target.textContent).toContain('English only');
    expect(target.textContent).toContain('560 ms chunks');
    expect(target.textContent).toContain('Whisper Large v3 Turbo');
    expect(target.textContent).not.toMatch(/fastest|instant/i);
    click('Launch Assistant');
    expect(count('download_whisper_model')).toBe(0);
    expect(tauri.calls.find((c) => c.cmd === 'complete_onboarding')?.args?.next)
      .toMatchObject({ sttEngine: 'deepgram', whisperLanguage: 'hi' });
  });

  it('follows the native catalog and keeps the language if a multilingual model is chosen last', () => {
    emit('hud:whisper-models-updated', [
      { ...catalog[0], installed: true },
      { ...catalog[2], installed: true },
    ]);
    flushSync();
    expect(target.querySelectorAll('button[aria-pressed]')).toHaveLength(2);
    expect(target.textContent).not.toContain('Whisper Base');
    click('Select NVIDIA Nemotron 0.6B');
    click('Select Whisper Small');
    click('Launch Assistant');
    expect(count('download_whisper_model')).toBe(0);
    expect(tauri.calls.find((c) => c.cmd === 'complete_onboarding')?.args?.next)
      .toMatchObject({ sttEngine: 'local_whisper', whisperModel: 'small.q5_0', whisperLanguage: 'hi' });
  });

  it('downloads Nemotron, shows pause and resume, and saves it as offline English', () => {
    click('Download NVIDIA Nemotron 0.6B');
    expect(tauri.calls.find((c) => c.cmd === 'download_whisper_model')?.args)
      .toEqual({ modelId: nemotron });
    progress('downloading', 50);
    expect(target.querySelector('progress')?.value).toBe(50);
    expect(target.textContent).toContain('331.0 / 662.0 MB');
    click('Pause');
    expect(count('pause_whisper_download')).toBe(1);
    progress('paused', 50);
    expect(button('Download Whisper Small').disabled).toBe(true);
    click('Download Whisper Small');
    expect(count('download_whisper_model')).toBe(1);
    click('Resume');
    expect(count('resume_whisper_download')).toBe(1);
    progress('done', 100);
    emit('hud:whisper-models-updated', catalog.map((m) => ({ ...m, installed: m.id === nemotron })));
    flushSync();
    expect(target.textContent).toContain('Ready');
    expect(target.querySelector('progress')).toBeNull();
    expect(button('Select NVIDIA Nemotron 0.6B').getAttribute('aria-pressed')).toBe('true');
    expect(target.querySelectorAll('button[aria-label^="Download "]')).toHaveLength(3);
    click('Launch Assistant');
    expect(tauri.calls.find((c) => c.cmd === 'complete_onboarding')?.args?.next)
      .toMatchObject({ sttEngine: 'local_whisper', whisperModel: nemotron, whisperLanguage: 'en' });
  });

  it('launches with the working speech engine if the new model is still downloading', () => {
    click('Select NVIDIA Nemotron 0.6B');
    click('Download NVIDIA Nemotron 0.6B');
    progress('downloading', 50);
    click('Launch Assistant');
    progress('cancelled', 0);
    expect(tauri.calls.find((c) => c.cmd === 'complete_onboarding')?.args?.next)
      .toMatchObject({ sttEngine: 'deepgram', whisperLanguage: 'hi' });
  });

  it.each(['cancelled', 'error'])('retains the previous voice settings after a %s transfer', (status) => {
    click('Download NVIDIA Nemotron 0.6B');
    progress(status, 0);
    click('Launch Assistant');
    expect(tauri.calls.find((c) => c.cmd === 'complete_onboarding')?.args?.next)
      .toMatchObject({ sttEngine: 'deepgram', whisperLanguage: 'hi' });
  });

  it('routes progress from a background setup download to the Preferences window', async () => {
    await unmount(app);
    tauri.label = 'settings';
    app = mount(App, { target });
    await settle();
    expect(tauri.targets.get('hud:voice-model-progress')).toBe('settings');
    click('Audio & Whisper');
    progress('paused', 40);
    expect(target.querySelector('progress')?.value).toBe(40);
    expect(button('Select NVIDIA Nemotron 0.6B').disabled).toBe(true);
    click('Resume');
    expect(count('resume_whisper_download')).toBe(1);
    expect(count('download_whisper_model')).toBe(0);
  });

  it('can continue a transfer from Preferences, cancel it, and retry a failed download', () => {
    progress('paused', 17);
    expect(button('Download Whisper Base').disabled).toBe(true);
    click('Cancel');
    expect(count('cancel_whisper_download')).toBe(1);
    progress('cancelled', 0);
    expect(target.textContent).toContain('Cancelled');
    click('Download NVIDIA Nemotron 0.6B');
    progress('error', 0, 'Offline');
    expect(target.querySelector('[role=alert]')?.textContent).toContain('Offline');
    click('Retry download for NVIDIA Nemotron 0.6B');
    expect(count('download_whisper_model')).toBe(2);
  });
});
