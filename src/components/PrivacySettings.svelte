<script lang="ts">
  import { LockKeyhole, ChevronDown } from 'lucide-svelte';
  import { availableRoutes } from '../lib/readiness';
  import type { AppSettings, ImagePolicy } from '../lib/types';
  let { settings, keys, onChange, onRemove }: {
    settings: AppSettings;
    keys: Record<string, boolean>;
    onChange: (patch: Partial<AppSettings>) => void;
    onRemove?: (id: string) => Promise<void>;
  } = $props();

  const choices: { key: ImagePolicy; label: string; detail: string }[] = [
    { key: 'text_only', label: 'Text only', detail: 'Use local OCR even for short text. If it finds nothing, the request stops.' },
    { key: 'ask', label: 'Ask before image', detail: 'Review each image before sending. Auto-Watch skips frames that need an image.' },
    { key: 'allow', label: 'Allow images', detail: 'Screenshots and dropped images may go to the enabled providers without a preview.' },
  ];
  const names: Record<string, string> = {
    gemini: 'Gemini', groq: 'Groq', openrouter: 'OpenRouter', openai: 'OpenAI', anthropic: 'Anthropic',
    custom: 'Custom', deepgram: 'Deepgram', azure_speech: 'Azure Speech', azure_region: 'Azure region',
  };
  const stored = $derived(Object.keys(names).filter(id => keys[id]));
  const routes = $derived(availableRoutes(settings, keys));
  let confirming = $state('');
  let removing = $state(false);
  let result = $state('');
  let failed = $state(false);
  async function remove(id: string) {
    if (!onRemove || removing) return;
    removing = true;
    result = '';
    failed = false;
    try {
      await onRemove(id);
      result = names[id] + ' removed from Windows Credential Manager.';
      confirming = '';
    } catch (error) {
      failed = true;
      result = String(error);
    } finally {
      removing = false;
    }
  }
</script>

<section class="rounded-xl border border-white/10 bg-white/[0.03] p-3.5 space-y-3">
  <div class="flex items-start gap-3">
    <LockKeyhole class="size-4 shrink-0 mt-0.5 text-orange-300" />
    <div class="flex-1 space-y-1">
      <h3 class="font-semibold text-slate-100">Local only</h3>
      <p class="text-[11px] text-slate-400">Limit AI to loopback endpoints and voice to installed models. Blocks cloud tests, downloads and update checks.</p>
      {#if settings.localOnly && settings.sttEngine !== 'local_whisper'}
        <p class="text-[11px] text-amber-200">Turning this off restores cloud voice and stops listening until you start it again.</p>
      {/if}
    </div>
    <button type="button" role="switch" aria-label="Local only" aria-checked={settings.localOnly}
      onclick={() => onChange({ localOnly: !settings.localOnly })}
      class="inline-flex items-center gap-2 text-[11px] text-slate-300 cursor-pointer">
      {settings.localOnly ? 'On' : 'Off'}
      <span class="w-8 h-[18px] rounded-full p-[3px] {settings.localOnly ? 'bg-emerald-400' : 'bg-white/20'}">
        <span class="block rounded-full size-3 bg-white transition-transform {settings.localOnly ? 'translate-x-3.5' : ''}"></span>
      </span>
    </button>
  </div>
  <div class="text-[11px] rounded-lg bg-black/20 px-2.5 py-2 flex items-center gap-3">
    <span class="shrink-0 text-slate-400">Answer order</span>
    <span class="truncate {routes.length ? 'text-emerald-200' : 'text-amber-200'}">{routes.map(r => names[r.provider] ?? 'Ollama').join(' → ') || (settings.localOnly ? 'Enable Ollama or a Custom endpoint on this PC.' : 'No enabled provider is ready.')}</span>
  </div>
  <div class="space-y-1.5">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <h3 class="font-medium">Screen and file sharing</h3>
      <div class="flex rounded-lg bg-black/25 p-0.5 gap-0.5">
        {#each choices as choice}
          <button type="button" aria-pressed={settings.imagePolicy === choice.key} onclick={() => onChange({ imagePolicy: choice.key })}
            class="rounded-md px-2.5 py-1.5 text-[11px] cursor-pointer {settings.imagePolicy === choice.key ? 'bg-orange-500/15 text-orange-200' : 'text-slate-400 hover:text-white'}">{choice.label}</button>
        {/each}
      </div>
    </div>
    <p class="text-[11px] text-slate-400">{choices.find(c => c.key === settings.imagePolicy)?.detail}</p>
  </div>
  <details class="group pt-2.5 border-t border-white/10">
    <summary class="flex items-center gap-2 cursor-pointer font-medium">Saved keys and regions <span class="text-[10px] rounded bg-white/10 px-1.5 py-0.5 text-slate-300">{stored.length}</span><ChevronDown class="ml-auto size-3.5 group-open:rotate-180" /></summary>
    {#each stored as id}
      <div class="mt-2 flex items-center gap-2 text-[11px]">
        <span class="flex-1">{names[id]}</span>
        {#if confirming === id}
          <span class="text-rose-200">Remove {names[id]} from this PC?</span>
          <button type="button" disabled={removing} onclick={() => remove(id)} class="cursor-pointer rounded bg-rose-400/20 text-rose-200 px-2 py-1">Confirm removal</button>
          <button type="button" disabled={removing} onclick={() => confirming = ''} class="cursor-pointer text-slate-300">Cancel</button>
        {:else}
          <button type="button" disabled={!onRemove || removing} onclick={() => { confirming = id; result = ''; }} class="cursor-pointer text-rose-200 bg-white/5 hover:bg-rose-400/15 rounded px-2 py-1">{id === 'azure_region' ? 'Remove region' : 'Remove saved key'}</button>
        {/if}
      </div>
    {:else}
      <p class="mt-2 text-[11px] text-slate-400">No saved credentials.</p>
    {/each}
    {#if result}<p role="status" class="mt-2 text-[11px] {failed ? 'text-rose-200' : 'text-emerald-200'}">{result}</p>{/if}
  </details>
</section>
