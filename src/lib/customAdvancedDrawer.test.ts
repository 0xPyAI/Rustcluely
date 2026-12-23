// @vitest-environment jsdom
import { flushSync, mount, unmount } from 'svelte';
import { describe, expect, it, vi } from 'vitest';
import { defaultSettings } from '../stores/app.svelte';
import SettingsDrawer from '../windows/SettingsDrawer.svelte';
import type { AppSettings, CustomAdvanced } from './types';

function mountDrawer(settings: AppSettings = structuredClone(defaultSettings) as AppSettings) {
  const target = document.createElement('div');
  document.body.appendChild(target);
  const onSave = vi.fn();
  const onVerifyKey = vi.fn(async () => 'Custom key verified (HTTP 200 OK)');
  const onTestRoute = vi.fn(async () => ({ reply: 'OK', elapsedMs: 100 }));
  const onListModels = vi.fn(async () => ['model-a']);
  const instance = mount(SettingsDrawer, {
    target,
    props: {
      settings,
      stealth: { captureExcluded: true, nonActivating: true, layeredStripped: true, summary: 'ok' },
      apiKeysConfigured: {},
      whisperModels: [],
      downloadProgress: null,
      profile: { resumeSummary: '', targetRole: '', jobDescription: '' },
      onSave,
      onSaveKey: vi.fn(),
      onVerifyKey,
      onTestRoute,
      onListModels,
      onDownloadWhisper: vi.fn(),
      onSaveProfile: vi.fn(),
      onClose: vi.fn(),
      onQuit: vi.fn(),
    },
  });
  flushSync();
  const toggle = target.querySelector('button[aria-controls="custom-advanced"]') as HTMLButtonElement;
  const panel = () => target.querySelector('[data-testid="custom-advanced"]') as HTMLElement | null;
  const field = (label: string) => target.querySelector(`[aria-label="${label}"]`) as HTMLInputElement;
  const buttonWithText = (root: ParentNode, text: string) =>
    Array.from(root.querySelectorAll('button')).find((b) => b.textContent?.trim() === text) as HTMLButtonElement;
  const done = () => {
    unmount(instance);
    target.remove();
  };
  return { target, onSave, onVerifyKey, onTestRoute, onListModels, toggle, panel, field, buttonWithText, done };
}

/** Types a value as the user does: input events while typing, then change when leaving the field. */
function type(input: HTMLInputElement | HTMLTextAreaElement, value: string, leave = true) {
  input.value = value;
  input.dispatchEvent(new Event('input', { bubbles: true }));
  if (leave) input.dispatchEvent(new Event('change', { bubbles: true }));
  flushSync();
}

function savedAdvanced(onSave: ReturnType<typeof vi.fn>): CustomAdvanced | undefined {
  const last = onSave.mock.calls.at(-1)?.[0] as AppSettings;
  return last.routes.find((r) => r.provider === 'custom')?.advanced;
}

describe('Advanced part of the Custom route', () => {
  it('is closed by default and opens inside the Custom card', () => {
    const ui = mountDrawer();
    expect(ui.toggle).toBeTruthy();
    expect(ui.toggle.getAttribute('aria-expanded')).toBe('false');
    expect(ui.panel()).toBeNull();
    ui.toggle.click();
    flushSync();
    expect(ui.toggle.getAttribute('aria-expanded')).toBe('true');
    expect(ui.panel()?.textContent).toContain('Saved in settings protected for this Windows user. Put account secrets in the API key field.');
    // Only one toggle: the other route cards have none.
    expect(ui.target.querySelectorAll('button[aria-controls="custom-advanced"]').length).toBe(1);
    ui.done();
  });

  it('shows the tool name as the first row, with what it sends, and saves it', () => {
    const ui = mountDrawer();
    ui.toggle.click();
    flushSync();
    const panel = ui.panel()!;
    const first = panel.querySelector('input') as HTMLInputElement;
    expect(first.getAttribute('aria-label')).toBe('Tool name (User-Agent)');
    expect(first.placeholder).toBe('Not sent');
    expect(panel.querySelector('span')?.textContent?.trim()).toBe('Tool name (User-Agent)');
    const hint = () => panel.querySelector('[data-testid="custom-tool-name-hint"]')?.textContent?.trim();
    expect(hint()).toBe('The app sends no tool name now. Type a name to send it in the User-Agent header.');

    // While typing, the hint shows what will be sent; leaving the field saves it.
    type(first, ' my-app/1.0 ', false);
    expect(hint()).toBe('Sent as: User-Agent: my-app/1.0');
    expect(ui.onSave).not.toHaveBeenCalled();
    type(first, ' my-app/1.0 ');
    expect(savedAdvanced(ui.onSave)?.userAgent).toBe(' my-app/1.0 ');

    // User-Agent as an extra header points to this field.
    ui.buttonWithText(panel, 'Add header').click();
    flushSync();
    type(ui.field('Extra header 1 name'), 'User-Agent');
    expect(panel.textContent).toContain('User-Agent cannot be an extra header. Use the Tool name field.');
    ui.field('Remove extra header 1').click();
    flushSync();

    // An empty name sends none again, and the defaults are not written.
    type(first, '');
    expect(hint()).toBe('The app sends no tool name now. Type a name to send it in the User-Agent header.');
    expect(savedAdvanced(ui.onSave)).toBeUndefined();
    ui.done();
  });

  it('keeps values with errors in the form only, and saves them when they are correct', () => {
    const ui = mountDrawer();
    ui.toggle.click();
    flushSync();
    ui.buttonWithText(ui.panel()!, 'Add header').click();
    flushSync();
    type(ui.field('Extra header 1 name'), 'Bad Name');
    expect(ui.panel()?.textContent).toContain('Bad Name is not a valid header name.');
    expect(ui.onSave).not.toHaveBeenCalled();

    type(ui.field('Extra header 1 name'), 'X-Name');
    type(ui.field('Extra header 1 value'), 'value');
    expect(ui.panel()?.textContent).not.toContain('not a valid header name');
    expect(savedAdvanced(ui.onSave)?.extraHeaders).toEqual([{ name: 'X-Name', value: 'value' }]);

    const saves = ui.onSave.mock.calls.length;
    type(ui.field('Extra body JSON') as unknown as HTMLInputElement, '{"model": "x"}');
    type(ui.field('Response wait in seconds'), '3');
    expect(ui.panel()?.textContent).toContain('The extra body cannot set model');
    expect(ui.panel()?.textContent).toContain('Enter 5 to 600 whole seconds');
    expect(ui.onSave.mock.calls.length).toBe(saves);

    type(ui.field('Extra body JSON') as unknown as HTMLInputElement, '{"top_k": 5}');
    type(ui.field('Response wait in seconds'), '30');
    expect(savedAdvanced(ui.onSave)).toMatchObject({ extraBody: '{"top_k": 5}', timeoutSecs: 30 });

    // Back to the defaults: nothing is written for the route.
    ui.field('Remove extra header 1').click();
    type(ui.field('Extra body JSON') as unknown as HTMLInputElement, '');
    type(ui.field('Response wait in seconds'), '');
    expect(savedAdvanced(ui.onSave)).toBeUndefined();
    ui.done();
  });

  it('sends the values of the form, also before they are saved, to the key test, the chat test and the model list', async () => {
    const ui = mountDrawer();
    ui.toggle.click();
    flushSync();
    ui.buttonWithText(ui.panel()!, 'Authorization: Bearer').click();
    flushSync();
    ui.buttonWithText(ui.panel()!, 'Other header name').click();
    flushSync();
    type(ui.field('Key header name'), 'Key-Name', false);
    type(ui.field('Response wait in seconds'), '45', false);
    type(ui.field('Tool name (User-Agent)'), 'my-app/1.0', false);
    const expected = { userAgent: 'my-app/1.0', keyHeader: 'header', keyHeaderName: 'Key-Name', timeoutSecs: 45 };

    const card = ui.panel()!.parentElement!;
    ui.buttonWithText(card, 'Test').click();
    await vi.waitFor(() => expect(ui.onTestRoute).toHaveBeenCalledTimes(1));
    const verifyArgs = ui.onVerifyKey.mock.calls[0] as unknown[];
    expect(verifyArgs[0]).toBe('custom');
    expect(verifyArgs[3]).toMatchObject(expected);
    const [route] = ui.onTestRoute.mock.calls[0] as unknown as [{ provider: string; advanced: CustomAdvanced }];
    expect(route.provider).toBe('custom');
    expect(route.advanced).toMatchObject(expected);

    (card.querySelector('button[aria-label="Models that OpenAI-Compatible lists"]') as HTMLButtonElement).click();
    await vi.waitFor(() => expect(ui.onListModels).toHaveBeenCalledTimes(1));
    const listArgs = ui.onListModels.mock.calls[0] as unknown[];
    expect(listArgs[0]).toBe('custom');
    expect(listArgs[3]).toMatchObject(expected);
    ui.done();
  });

  it('shows the problem instead of sending values with errors', async () => {
    const ui = mountDrawer();
    ui.toggle.click();
    flushSync();
    type(ui.field('Response wait in seconds'), '1', false);
    const card = ui.panel()!.parentElement!;
    ui.buttonWithText(card, 'Test').click();
    await vi.waitFor(() =>
      expect(card.querySelector('[data-testid="route-test-custom"]')?.textContent).toContain('Advanced: Enter 5 to 600'),
    );
    expect(ui.onVerifyKey).not.toHaveBeenCalled();
    expect(ui.onTestRoute).not.toHaveBeenCalled();
    ui.done();
  });

  it('opens by itself when the saved values have an error', () => {
    const settings = structuredClone(defaultSettings) as AppSettings;
    const custom = settings.routes.find((r) => r.provider === 'custom');
    const advanced: CustomAdvanced = {
      userAgent: '',
      keyHeader: 'bearer',
      keyHeaderName: '',
      extraHeaders: [{ name: 'Host', value: 'x' }],
      extraBody: '',
      timeoutSecs: null,
    };
    if (custom) custom.advanced = advanced;
    else settings.routes.push({ provider: 'custom', model: 'm', baseUrl: 'https://llm.internal/v1', enabled: false, advanced });
    const ui = mountDrawer(settings);
    expect(ui.panel()?.textContent).toContain('Host is set by the app');
    ui.done();
  });

  it('passes no Advanced values for the other routes', async () => {
    const ui = mountDrawer();
    const geminiTest = Array.from(ui.target.querySelectorAll('button')).find((b) => b.textContent?.trim() === 'Test')!;
    geminiTest.click();
    await vi.waitFor(() => expect(ui.onTestRoute).toHaveBeenCalledTimes(1));
    expect(ui.onVerifyKey.mock.calls[0]).toHaveLength(3);
    expect((ui.onTestRoute.mock.calls[0] as unknown as [{ advanced?: unknown }])[0].advanced).toBeUndefined();
    ui.done();
  });
});
