// @vitest-environment jsdom
import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

const tauri = vi.hoisted(() => ({
  label: 'pill',
  handlers: new Map<string, (event: { payload: unknown }) => void>(),
  calls: [] as Array<{ cmd: string; args?: Record<string, unknown> }>,
  settings: null as unknown,
}));

vi.mock('@tauri-apps/api/core', () => ({
  isTauri: () => true,
  invoke: async (cmd: string, args?: Record<string, unknown>) => {
    tauri.calls.push({ cmd, args });
    switch (cmd) {
      case 'get_app_state':
        return {
          os: 'windows',
          voiceShortcut: 'Alt+R',
          settings: structuredClone(tauri.settings),
          stealth: {
            captureExcluded: true,
            nonActivating: true,
            layeredStripped: true,
            summary: 'ok',
          },
          visibility: {
            hudVisible: true,
            answerOpen: false,
            settingsOpen: false,
            snipperOpen: false,
            onboardingOpen: false,
            focusUnlocked: false,
          },
          apiKeysConfigured: { custom: true },
        };
      case 'is_settings_shortcut_registered':
        return true;
      case 'list_whisper_models':
        return [];
      case 'update_settings':
        return {
          captureExcluded: true,
          nonActivating: true,
          layeredStripped: true,
          summary: 'ok',
        };
      default:
        return undefined;
    }
  },
}));
vi.mock('@tauri-apps/api/event', () => ({
  listen: async (
    event: string,
    handler: (e: { payload: unknown }) => void,
  ) => {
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
import SettingsDrawer from '../windows/SettingsDrawer.svelte';
import type { AppSettings } from './types';

async function settle() {
  for (let i = 0; i < 5; i += 1) {
    await new Promise((resolve) => setTimeout(resolve, 0));
  }
  flushSync();
}

describe('Auto-send after speech', () => {
  afterEach(() => {
    tauri.handlers.clear();
    tauri.calls.length = 0;
  });

  it('defaults to enabled in frontend settings and saves toggle changes from Audio & Whisper', () => {
    expect(defaultSettings.voiceAutoSend).toBe(true);
    const target = document.createElement('div');
    document.body.appendChild(target);
    const onSave = vi.fn();
    const instance = mount(SettingsDrawer, {
      target,
      props: {
        settings: structuredClone(defaultSettings),
        stealth: {
          captureExcluded: true,
          nonActivating: true,
          layeredStripped: true,
          summary: 'ok',
        },
        apiKeysConfigured: {},
        whisperModels: [],
        downloadProgress: null,
        profile: { resumeSummary: '', targetRole: '', jobDescription: '' },
        onSave,
        onSaveKey: vi.fn(),
        onDownloadWhisper: vi.fn(),
        onSaveProfile: vi.fn(),
        onClose: vi.fn(),
        onQuit: vi.fn(),
      },
    });
    flushSync();

    const voiceTab = Array.from(target.querySelectorAll('button')).find((b) =>
      b.textContent?.includes('Audio & Whisper'),
    );
    voiceTab?.click();
    flushSync();

    const checkbox = target.querySelector(
      'input[aria-label="Auto-send after speech"]',
    ) as HTMLInputElement | null;
    expect(checkbox).not.toBeNull();
    expect(checkbox!.checked).toBe(true);

    checkbox!.click();
    flushSync();
    expect((onSave.mock.lastCall?.[0] as AppSettings).voiceAutoSend).toBe(false);

    unmount(instance);
    target.remove();
  });

  it.each(['pill', 'answer'])(
    'never sends ask_ai_prompt from the %s WebView on final transcripts (backend owns auto-send)',
    async (label) => {
      tauri.label = label;
      tauri.settings = { ...structuredClone(defaultSettings), voiceAutoSend: true, onboardingCompleted: true };
      const target = document.createElement('div');
      document.body.appendChild(target);
      const instance = mount(App, { target });
      await settle();

      const handler = tauri.handlers.get('hud:transcript-line');
      expect(handler).toBeDefined();
      handler!({
        payload: {
          id: 'turn-1',
          speaker: 'you',
          text: 'Explain binary search in two sentences.',
          isFinal: true,
          timestamp: Date.now(),
        },
      });
      await settle();

      expect(tauri.calls.filter((c) => c.cmd === 'ask_ai_prompt')).toHaveLength(0);

      unmount(instance);
      target.remove();
    },
  );
});
