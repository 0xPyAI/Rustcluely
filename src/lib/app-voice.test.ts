// @vitest-environment jsdom
import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

// A fake Tauri bridge: records every command and keeps every event listener of the window.
const tauri = vi.hoisted(() => ({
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
  Channel: class {
    onmessage: ((msg: unknown) => void) | null = null;
  },
}));
vi.mock('@tauri-apps/api/event', () => ({
  listen: async (event: string, handler: (e: { payload: unknown }) => void) => {
    tauri.handlers.set(event, handler);
    return () => tauri.handlers.delete(event);
  },
}));
vi.mock('@tauri-apps/api/window', () => ({
  getCurrentWindow: () => ({ label: 'pill' }),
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
});
