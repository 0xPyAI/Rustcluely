// @vitest-environment jsdom
import { setBrand } from './brand.svelte';
setBrand('Rustcluely', '0xPyAI');
import { flushSync, mount, unmount } from 'svelte';
import { describe, expect, it, vi } from 'vitest';
import AnswerDeck from '../windows/AnswerDeck.svelte';
import SettingsDrawer from '../windows/SettingsDrawer.svelte';
import { defaultSettings } from '../stores/app.svelte';
import { defaultControls } from './controls';
import type { AppSettings, AppUpdateState } from './types';

function makeSettings(overrides: Partial<AppSettings> = {}): AppSettings {
  return { ...structuredClone(defaultSettings), ...overrides } as AppSettings;
}

function mountDrawer(extraProps: Record<string, unknown> = {}) {
  const target = document.createElement('div');
  document.body.appendChild(target);
  const onSave = vi.fn();
  const onClose = vi.fn();
  const onCheckForUpdate = vi.fn();
  const onInstallUpdate = vi.fn();
  const instance = mount(SettingsDrawer, {
    target,
    props: {
      settings: makeSettings(),
      stealth: { captureExcluded: true, nonActivating: true, layeredStripped: true, summary: 'ok' },
      apiKeysConfigured: {},
      whisperModels: [],
      downloadProgress: null,
      profile: { resumeSummary: '', targetRole: '', jobDescription: '' },
      onSave,
      onSaveKey: vi.fn(),
      onDownloadWhisper: vi.fn(),
      onSaveProfile: vi.fn(),
      onClose,
      onQuit: vi.fn(),
      ...extraProps,
    },
  });
  flushSync();
  const clickTab = (label: string) => {
    const btn = Array.from(target.querySelectorAll('button')).find((b) =>
      b.textContent?.includes(label)
    ) as HTMLButtonElement;
    btn.click();
    flushSync();
  };
  const done = () => {
    unmount(instance);
    target.remove();
  };
  return { target, onSave, onClose, onCheckForUpdate, onInstallUpdate, clickTab, done };
}

describe('Frontend audit fixes', () => {
  it('opens markdown links through onOpenUrl and never shows copy success on failure', async () => {
    const target = document.createElement('div');
    document.body.appendChild(target);
    const onOpenUrl = vi.fn();
    const onCopyText = vi.fn(async () => false);
    const instance = mount(AnswerDeck, {
      target,
      props: {
        settings: makeSettings(),
        entries: [
          {
            id: 'e1',
            prompt: 'hi',
            source: 'chat',
            skillId: 'general',
            content: 'See [docs](https://example.com/docs) for details.\n\n```ts\nconst a = 1;\n```',
            streaming: false,
            createdAt: 1,
          },
        ],
        activeIndex: 0,
        liveTranscript: null,
        onChangeIndex: vi.fn(),
        onSubmitFollowUp: vi.fn(),
        onSolveTranscript: vi.fn(),
        onOpenUrl,
        onCopyText,
        onAutoTypeText: vi.fn(),
        onClearHistory: vi.fn(),
        onClose: vi.fn(),
        onInputFocusChange: vi.fn(),
      },
    });
    flushSync();

    const link = target.querySelector('a[href="https://example.com/docs"]') as HTMLAnchorElement;
    expect(link).not.toBeNull();
    const clickEvent = new MouseEvent('click', { bubbles: true, cancelable: true });
    link.dispatchEvent(clickEvent);
    expect(clickEvent.defaultPrevented).toBe(true);
    expect(onOpenUrl).toHaveBeenCalledWith('https://example.com/docs');

    // Hide the Code Sidebar so fenced code renders inline with its Copy button.
    const toggleCodeBtn = Array.from(target.querySelectorAll('button')).find((b) =>
      b.textContent?.includes('Code (1)')
    ) as HTMLButtonElement;
    toggleCodeBtn.click();
    flushSync();

    const codeCopyBtn = target.querySelector('button[data-action="copy-code"]') as HTMLButtonElement;
    expect(codeCopyBtn).not.toBeNull();
    codeCopyBtn.click();
    await vi.waitFor(() => expect(onCopyText).toHaveBeenCalledTimes(1));
    await new Promise((resolve) => setTimeout(resolve, 0));
    flushSync();
    expect(codeCopyBtn.textContent).toBe('Copy');

    onCopyText.mockResolvedValueOnce(true);
    codeCopyBtn.click();
    await vi.waitFor(() => expect(codeCopyBtn.textContent).toBe('Copied'));

    // Show sidebar again to check sidebar copy feedback on failure.
    toggleCodeBtn.click();
    flushSync();
    const sidebarCopyBtn = Array.from(target.querySelectorAll('aside button')).find(
      (b) => b.textContent?.trim() === 'Copy'
    ) as HTMLButtonElement;
    sidebarCopyBtn.click();
    await vi.waitFor(() => expect(onCopyText).toHaveBeenCalledTimes(3));
    await new Promise((resolve) => setTimeout(resolve, 0));
    flushSync();
    expect(sidebarCopyBtn.textContent).toBe('Copy');

    const followUp = target.querySelector('input[type="text"]') as HTMLInputElement;
    expect(followUp.getAttribute('maxlength')).toBe('32000');

    unmount(instance);
    target.remove();
  });

  it('cancels shortcut row edit on Escape without closing preferences', () => {
    const ui = mountDrawer({
      controls: {
        ...defaultControls,
        shortcuts: [{ id: 'snap', requested: 'Ctrl+Shift+S', registered: 'Ctrl+Shift+S' }],
      },
    });
    ui.clickTab('Stealth & Keys');
    const changeBtn = ui.target.querySelector('button[aria-label^="Change "]') as HTMLButtonElement;
    changeBtn.click();
    flushSync();
    const input = ui.target.querySelector('input[placeholder="Ctrl+Shift+K"]') as HTMLInputElement;
    expect(input).not.toBeNull();

    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
    flushSync();
    expect(ui.target.querySelector('input[placeholder="Ctrl+Shift+K"]')).toBeNull();
    expect(ui.onClose).not.toHaveBeenCalled();
    expect(ui.onSave).not.toHaveBeenCalled();
    ui.done();
  });

  it('updates slider draft on input and saves only once on change', () => {
    const ui = mountDrawer();
    ui.clickTab('Skills & Profile');
    const slider = ui.target.querySelector('input[aria-label="Auto-Type Speed"]') as HTMLInputElement;
    expect(slider).not.toBeNull();

    slider.value = '96';
    slider.dispatchEvent(new Event('input', { bubbles: true }));
    flushSync();
    expect(ui.onSave).not.toHaveBeenCalled();
    expect(ui.target.textContent).toContain('Auto-Type Speed (96 WPM)');

    slider.value = '104';
    slider.dispatchEvent(new Event('input', { bubbles: true }));
    slider.dispatchEvent(new Event('change', { bubbles: true }));
    flushSync();
    expect(ui.onSave).toHaveBeenCalledTimes(1);
    expect((ui.onSave.mock.calls[0][0] as AppSettings).typerWpm).toBe(104);
    ui.done();
  });

  it('disables update check and install controls in Local only mode', () => {
    const updateState: AppUpdateState = {
      currentVersion: '1.0.0',
      status: 'available',
      availableVersion: '1.1.0',
      downloadedBytes: 0,
      percent: 0,
      canCancel: false,
    };
    const onCheckForUpdate = vi.fn();
    const onInstallUpdate = vi.fn();
    const ui = mountDrawer({
      settings: makeSettings({ localOnly: true }),
      updateState,
      requestedTab: { tab: 'about', tick: 1 },
      onCheckForUpdate,
      onInstallUpdate,
    });
    const tooltip = 'Turn off Local only in AI Models to check for updates';
    const installBtn = ui.target.querySelector(`button[title="${tooltip}"]`) as HTMLButtonElement;
    expect(installBtn).not.toBeNull();
    expect(installBtn.disabled).toBe(true);
    installBtn.click();

    const checkBtn = Array.from(ui.target.querySelectorAll<HTMLButtonElement>('button')).find(
      (b) => b.textContent?.includes('Check for Updates') && b.title === tooltip
    );
    expect(checkBtn).toBeDefined();
    expect(checkBtn!.disabled).toBe(true);
    checkBtn!.click();
    expect(onInstallUpdate).not.toHaveBeenCalled();
    expect(onCheckForUpdate).not.toHaveBeenCalled();
    ui.done();
  });
});
