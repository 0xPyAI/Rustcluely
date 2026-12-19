import { setBrand } from './brand.svelte';
setBrand('Rustcluely', '0xPyAI');
// @vitest-environment jsdom
import { flushSync, mount, unmount } from 'svelte';
import { describe, expect, it, vi } from 'vitest';
import { version as packageVersion } from '../../package.json';
import { defaultSettings } from '../stores/app.svelte';
import SettingsDrawer from '../windows/SettingsDrawer.svelte';
import type { AppUpdateState } from './types';

function mountAboutTab(updateState: AppUpdateState | null) {
  const target = document.createElement('div');
  document.body.appendChild(target);

  const instance = mount(SettingsDrawer, {
    target,
    props: {
      settings: structuredClone(defaultSettings),
      stealth: { captureExcluded: true, nonActivating: true, layeredStripped: true, summary: 'ok' },
      apiKeysConfigured: {},
      whisperModels: [],
      downloadProgress: null,
      profile: { resumeSummary: '', targetRole: '', jobDescription: '' },
      updateState,
      onCheckForUpdate: vi.fn(),
      onSave: vi.fn(),
      onSaveKey: vi.fn(),
      onDownloadWhisper: vi.fn(),
      onSaveProfile: vi.fn(),
      onClose: vi.fn(),
      onQuit: vi.fn(),
    },
  });
  flushSync();

  const aboutTab = Array.from(target.querySelectorAll('button')).find(
    (b) => b.textContent?.trim() === 'About'
  ) as HTMLButtonElement;
  aboutTab.click();
  flushSync();

  return {
    target,
    done() {
      unmount(instance);
      target.remove();
    },
  };
}

describe('About tab version fallback in SettingsDrawer', () => {
  it('uses package.json version when updateState is null', () => {
    const ui = mountAboutTab(null);

    expect(ui.target.textContent).toContain(`v${packageVersion}`);
    expect(ui.target.textContent).toContain(`Installed version v${packageVersion}.`);
    expect(ui.target.textContent).not.toContain('v2.0.3');

    ui.done();
  });

  it('shows manual update guidance without repository or update controls in local builds', () => {
    const ui = mountAboutTab({
      currentVersion: packageVersion,
      status: 'disabled',
      downloadedBytes: 0,
      percent: 0,
      canCancel: false,
    });
    expect(ui.target.textContent).toContain('running a newer Rustcluely installer');
    expect(ui.target.textContent).not.toContain('Check for Updates');
    expect(ui.target.textContent).not.toContain('Check Updates');
    expect(ui.target.querySelector('button[title="Open Rustcluely on GitHub"]')).toBeNull();
    ui.done();
  });

  it('prefers updateState.currentVersion when provided', () => {
    const ui = mountAboutTab({
      status: 'idle',
      currentVersion: '9.9.9',
      availableVersion: null,
      releaseNotes: null,
      downloadedBytes: 0,
      totalBytes: null,
      percent: 0,
      canCancel: false,
      error: null,
    });

    expect(ui.target.textContent).toContain('v9.9.9');
    expect(ui.target.textContent).toContain('Installed version v9.9.9.');

    ui.done();
  });
});
