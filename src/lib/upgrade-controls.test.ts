// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { flushSync, mount, unmount } from 'svelte';
import ChatSharing from '../components/ChatSharing.svelte';
import PrivacySettings from '../components/PrivacySettings.svelte';
import OfflineVoiceModels from '../components/OfflineVoiceModels.svelte';
import ShortcutEditor from '../components/ShortcutEditor.svelte';
import { defaultControls, withKey } from './controls';
import { defaultSettings } from '../stores/app.svelte';
import { previewVoiceModels } from './voiceModels';
import type { BenchmarkResult } from './types';

const chat = { id: 'a', title: 'Chat A', entries: [], createdAt: 1, updatedAt: 1 };
const profile = { targetRole: 'Developer', resumeSummary: 'Test only', jobDescription: 'Design a system' };
const target = document.createElement('div');
document.body.appendChild(target);
let app: ReturnType<typeof mount>;
const button = (label: string) => {
  const node = [...target.querySelectorAll('button')].find(el =>
    el.getAttribute('aria-label') === label || el.textContent?.trim() === label
  );
  if (!node) throw new Error('No button ' + label);
  return node;
};
async function update() {
  await Promise.resolve();
  await Promise.resolve();
  flushSync();
}
afterEach(async () => {
  if (app) await unmount(app);
  target.replaceChildren();
});

describe('chat sharing and privacy', () => {
  it('can select only the role, previews the prompt, and keeps drafts local', async () => {
    const onShare = vi.fn();
    const onPreview = vi.fn(async () => ({ destinations: ['Offline provider'], history: [], system: 'Code help' }));
    app = mount(ChatSharing, { target, props: {
      controls: defaultControls, chat, profile, settings: defaultSettings, keys: { gemini: true },
      onShare, onPreview, draft: 'My draft',
    }});
    target.querySelector('button')!.click();
    flushSync();
    await update();
    expect(onPreview).toHaveBeenCalledWith('a');
    expect(target.textContent).toContain('Offline provider');
    expect(target.textContent).toContain('My draft');
    const boxes = Array.from(target.querySelectorAll('input'));
    expect(boxes.map(box => box.checked)).toEqual([false,false,false]);
    boxes[0].click();
    expect(onShare).toHaveBeenCalledWith('a', { targetRole: true, resumeSummary: false, jobDescription: false });
  });

  it.each([['Cancel', false], ['Send once', true]] as const)('requires an explicit image decision via %s', (action, allow) => {
    const onDecide = vi.fn();
    app = mount(ChatSharing, { target, props: {
      controls: defaultControls, chat, profile, settings: defaultSettings, keys: { gemini: true }, draft: '',
      review: { sessionId: 'a', requestId: 'req-a', image: 'data:image/jpeg;base64,AA==', destinations: ['One','Two'], profile, prompt: 'Image prompt' },
      onDecide,
    }});
    flushSync();
    expect(onDecide).not.toHaveBeenCalled();
    expect(target.querySelector('img')?.src).toBe('data:image/jpeg;base64,AA==');
    expect(target.textContent).toContain('One → Two');
    button(action).click();
    expect(onDecide).toHaveBeenCalledWith('req-a', allow);
  });

  it('passes the review token instead of the request id when present on image review', () => {
    const onDecide = vi.fn();
    app = mount(ChatSharing, { target, props: {
      controls: defaultControls, chat, profile, settings: defaultSettings, keys: { gemini: true }, draft: '',
      review: { sessionId: 'a', requestId: 'req-a', reviewToken: 'secret-review-token', image: 'data:image/jpeg;base64,AA==', destinations: ['One'], profile, prompt: 'Image prompt' },
      onDecide,
    }});
    flushSync();
    button('Send once').click();
    expect(onDecide).toHaveBeenCalledWith('secret-review-token', true);
    button('Cancel').click();
    expect(onDecide).toHaveBeenLastCalledWith('secret-review-token', false);
  });

  it('confirms removal for the chosen provider and preserves saved status when Windows refuses', async () => {
    const onRemove = vi.fn().mockRejectedValue(new Error('Access denied'));
    const onChange = vi.fn();
    app = mount(PrivacySettings, { target, props: {
      settings: defaultSettings, keys: { groq: true }, onRemove, onChange,
    }});
    button('Local only').click();
    button('Text only').click();
    expect(onChange.mock.calls).toEqual([[{localOnly:true}],[{imagePolicy:'text_only'}]]);
    button('Remove saved key').click();
    flushSync();
    expect(onRemove).not.toHaveBeenCalled();
    expect(target.textContent).toContain('Remove Groq');
    button('Confirm removal').click();
    await update();
    expect(onRemove).toHaveBeenCalledWith('groq');
    expect(target.textContent).toContain('Access denied');
    expect(target.textContent).toContain('Groq');
    expect(target.textContent).not.toContain('removed from Windows');
  });

  it('shows the key Windows accepted and offers a remap when another app owns Snap', () => {
    const controls = { ...defaultControls, shortcuts: [
      {id:'voice',requested:'Alt+R',registered:'Alt+Shift+M'},
      {id:'snap',requested:'Ctrl+Shift+S',registered:null,error:'Already taken'},
    ]};
    const onChange = vi.fn();
    app = mount(ShortcutEditor, { target, props: { controls, saved:{}, onChange }});
    expect(withKey(controls,'voice','Mic')).toBe('Mic (Alt+Shift+M)');
    expect(withKey(controls,'snap','Snap')).toBe('Snap');
    expect(target.textContent).toContain('Already taken');
    button('Change Capture full screen').click();
    flushSync();
    const input = target.querySelector('input')!;
    input.value = 'Alt+F8';
    input.dispatchEvent(new Event('input', { bubbles:true }));
    button('Apply').click();
    expect(onChange).toHaveBeenCalledWith({snap:'Alt+F8'});
  });
});

describe('offline model maintenance', () => {
  it('repairs only damaged entries and tests installed models without selecting them', async () => {
    const models = previewVoiceModels();
    models[0].repairFiles = ['tokens.txt'];
    models[1].installed = true;
    const onSelect = vi.fn();
    const onDownloadWhisper = vi.fn();
    const result: BenchmarkResult = {
      modelId: models[1].id, cpu: 'Test PC', sample:'English speech', reference: 'Two words', transcript:'Two words',
      durationMs:5855, liveCaptions:true, language:'en', warmUpMs:900, updates:6, captionMs:300,finalMs:120,wordErrorRate:0,
    };
    const onBenchmark = vi.fn(async () => result);
    app = mount(OfflineVoiceModels, { target, props: {
      models,downloadProgress:null,onSelect,onDownloadWhisper,onBenchmark,
    }});
    expect(target.textContent).toContain('tokens.txt');
    button('Repair NVIDIA Nemotron 0.6B').click();
    expect(onDownloadWhisper).toHaveBeenCalledWith(models[0].id);
    button('Try sample with Whisper Base').click();
    await update();
    expect(onBenchmark).toHaveBeenCalledWith(models[1].id);
    expect(onSelect).not.toHaveBeenCalled();
    for (const metric of ['Test PC','900 ms','300 ms','120 ms','0.0%','English speech']) {
      expect(target.textContent).toContain(metric);
    }
  });
});
