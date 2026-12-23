import { describe, expect, it } from 'vitest';
import pill from '../../src-tauri/capabilities/pill.json';
import answer from '../../src-tauri/capabilities/answer.json';
import snipper from '../../src-tauri/capabilities/snipper.json';
import settings from '../../src-tauri/capabilities/settings.json';
import onboarding from '../../src-tauri/capabilities/onboarding.json';

type Permission = string | { identifier: string };
interface Capability {
  windows: string[];
  description: string;
  permissions: Permission[];
}

const capabilities: Record<string, Capability> = { pill, answer, snipper, settings, onboarding };

const permissions = (capability: Capability): string[] =>
  (capability.permissions as Permission[]).map((p) => (typeof p === 'string' ? p : p.identifier));

describe('window capabilities', () => {
  it('gives each window only its exact minimal event and feature permissions', () => {
    const expected: Record<string, string[]> = {
      pill: [
        'core:event:allow-listen',
        'core:event:allow-unlisten',
        'core:window:allow-start-dragging',
      ],
      answer: [
        'core:event:allow-listen',
        'core:event:allow-unlisten',
        'core:window:allow-start-dragging',
        'clipboard-manager:allow-write-text',
      ],
      settings: [
        'core:event:allow-listen',
        'core:event:allow-unlisten',
        'core:window:allow-start-dragging',
        'clipboard-manager:allow-write-text',
      ],
      onboarding: [
        'core:event:allow-listen',
        'core:event:allow-unlisten',
        'core:window:allow-start-dragging',
      ],
      snipper: ['core:event:allow-listen', 'core:event:allow-unlisten'],
    };
    for (const [label, capability] of Object.entries(capabilities)) {
      expect(capability.windows).toEqual([label]);
      expect(permissions(capability).slice().sort()).toEqual(expected[label].slice().sort());
      for (const permission of permissions(capability)) {
        expect(permission).not.toBe('core:default');
        expect(permission).not.toContain('allow-emit');
        expect(permission).not.toContain('allow-internal-toggle-devtools');
        for (const prefix of ['core:image:', 'core:menu:', 'core:tray:', 'core:webview:', 'global-shortcut:']) {
          expect(permission.startsWith(prefix)).toBe(false);
        }
      }
    }
  });

  it('lets only the answer and settings windows copy text and never read the clipboard', () => {
    // The UI only copies answers, code snippets and logs. Nothing reads the clipboard, so no
    // window gets that permission.
    for (const label of ['answer', 'settings']) {
      expect(permissions(capabilities[label])).toContain('clipboard-manager:allow-write-text');
    }
    for (const label of ['pill', 'snipper', 'onboarding']) {
      expect(permissions(capabilities[label])).not.toContain('clipboard-manager:allow-write-text');
    }
    for (const capability of Object.values(capabilities)) {
      expect(permissions(capability)).not.toContain('clipboard-manager:allow-read-text');
    }
  });

  it('grants dragging only to windows with a draggable toolbar', () => {
    for (const label of ['pill', 'answer', 'settings', 'onboarding']) {
      expect(permissions(capabilities[label])).toContain('core:window:allow-start-dragging');
    }
    expect(permissions(capabilities.snipper)).not.toContain('core:window:allow-start-dragging');
  });

  it('does not grant unused window positioning or global shortcut commands', () => {
    for (const capability of Object.values(capabilities)) {
      const list = permissions(capability);
      expect(list).not.toContain('core:window:allow-set-position');
      expect(list.some((p) => p.startsWith('global-shortcut:'))).toBe(false);
    }
  });
});
