import { setBrand } from './brand.svelte';
setBrand('Rustcluely', '0xPyAI');
// @vitest-environment jsdom
import { flushSync, mount, unmount } from 'svelte';
import { expect, it, vi } from 'vitest';
import App from '../App.svelte';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', async (original) => ({
  ...(await original<typeof import('@tauri-apps/api/core')>()),
  isTauri: () => false,
  invoke,
}));

it('previews chat in a browser without calling the desktop bridge', async () => {
  window.location.hash = '#answer';
  const target = document.createElement('div');
  document.body.appendChild(target);
  const app = mount(App, { target });
  try {
    await vi.waitFor(() => expect(target.textContent).toContain('Ask Rustcluely'), { timeout: 4000 });
    const input = target.querySelector<HTMLInputElement>('input[type=text]')!;
    input.focus();
    input.blur();
    flushSync();
    expect(target.querySelector('[role=alert]')).toBeNull();
    for (const title of ['Start a new saved chat', 'Hide Answer Box']) {
      target.querySelector<HTMLButtonElement>('button[title^="' + title + '"]')!.click();
      flushSync();
      expect(target.textContent).toContain('Open Rustcluely on Windows');
    }
    expect(invoke).not.toHaveBeenCalled();
  } finally {
    await unmount(app);
    target.remove();
    window.location.hash = '';
  }
});
