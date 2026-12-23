<script lang="ts">
  import { X, ShieldCheck, ArrowUpRight } from 'lucide-svelte';
  import type { Controls } from '../lib/controls';
  import PauseControl from './PauseControl.svelte';
  import { availableRoutes } from '../lib/readiness';
  import type {
    AppSettings, CandidateProfile, ChatPreview, ChatSession, ImageReview, ProfileSelection,
  } from '../lib/types';

  let {
    controls, chat, settings, keys, profile, draft, review, onDecide, onShare, onPreview, onSettings,
  }: {
    controls: Controls;
    chat: ChatSession;
    settings: AppSettings;
    keys: Record<string, boolean>;
    profile: CandidateProfile;
    draft: string;
    review?: ImageReview;
    onDecide?: (id: string, allow: boolean) => void;
    onShare?: (id: string, fields: ProfileSelection) => void;
    onPreview?: (id: string) => Promise<ChatPreview>;
    onSettings?: () => void;
  } = $props();

  function modal(dialog: HTMLDialogElement) {
    if (typeof dialog.showModal === 'function') dialog.showModal();
    else dialog.setAttribute('open', '');
    return { destroy() { dialog.close?.(); } };
  }

  const labels: Record<keyof CandidateProfile, string> = {
    targetRole: 'Target role', resumeSummary: 'Résumé highlights', jobDescription: 'Job description',
  };
  const fieldNames = Object.keys(labels) as (keyof CandidateProfile)[];
  const selected = $derived(chat.profileFields ?? {
    targetRole: false, resumeSummary: false, jobDescription: false,
  });
  const count = $derived(fieldNames.filter(key => selected[key] && profile[key].trim()).length);
  const routes = $derived(availableRoutes(settings, keys));
  const destination = $derived(routes.map(route => {
    let name: string = route.provider;
    if (route.provider === 'custom' || route.provider === 'ollama') {
      try { name = new URL(route.baseUrl?.trim() || 'http://127.0.0.1:11434').host; } catch { name = 'Invalid endpoint'; }
    }
    return name + ' · ' + route.model;
  }).join(' → '));

  let open = $state(false);
  let preview = $state<ChatPreview | null>(null);
  let error = $state('');
  $effect(() => {
    // Recreate the exact preview when the selected fields, routes, or chat change.
    void chat.profileFields;
    void chat.entries.length;
    void profile;
    void destination;
    void settings.activeSkill;
    void settings.codingLanguage;
    let current = true;
    if (open && onPreview) {
      preview = null;
      error = '';
      onPreview(chat.id).then(result => {
        if (current) preview = result;
      }).catch(reason => {
        if (current) error = String(reason);
      });
    }
    return () => { current = false; };
  });
</script>

<button
  type="button"
  title={'Review outgoing context · ' + (destination || 'No enabled provider')}
  onclick={() => open = true}
  class="min-w-0 flex items-center gap-1.5 rounded-md text-[10px] cursor-pointer text-slate-300 hover:text-white hover:bg-white/5 px-1 py-1"
>
  <ShieldCheck class="size-3.5 shrink-0 {count ? 'text-amber-300' : 'text-emerald-300'}" />
  <span class="shrink-0 font-medium">Review · {count ? count + ' shared' : 'Profile off'}</span>
  <span class="truncate text-slate-400">{settings.localOnly ? 'Local only · ' : ''}{destination || 'No provider'}</span>
</button>

{#if review}
  <dialog use:modal aria-label="Review image" oncancel={(e) => { e.preventDefault(); onDecide?.(review!.reviewToken ?? review!.requestId, false); }}
    class="absolute inset-0 m-auto w-[calc(100%-8px)] h-[calc(100%-8px)] max-w-none max-h-none z-40 bg-[#101217] flex flex-col gap-2.5 p-4 rounded-2xl text-xs text-slate-200">
    <div class="flex items-center justify-between gap-2">
      <h2 class="font-semibold text-sm text-white">Send this image?</h2>
      <span class="truncate text-[11px] text-slate-400">{chat.title}</span>
      <PauseControl {controls} />
    </div>
    <p class="text-[11px] text-orange-200 break-all">Possible destinations · {review.destinations.join(' → ')}</p>
    <img class="min-h-0 flex-1 w-full object-contain rounded-lg border border-white/10 bg-black/40"
      src={review.image} alt="Capture prepared for this request" />
    <details class="max-h-[28%] overflow-y-auto hud-scroll">
      <summary class="cursor-pointer text-slate-300">Prompt and profile · {fieldNames.filter(key => review.profile[key]?.trim()).length} fields</summary>
      <p class="mt-1.5 whitespace-pre-wrap break-words select-text">{review.prompt}</p>
      {#each fieldNames as key}
        {#if review.profile[key]?.trim()}
          <p class="mt-1.5 whitespace-pre-wrap break-words"><strong>{labels[key]}</strong> · {review.profile[key]}</p>
        {/if}
      {/each}
    </details>
    <div class="flex items-center gap-2">
      <span class="flex-1 text-[10px] text-slate-400">Expires after 90 seconds. The image stays out of history.</span>
      <button type="button" class="rounded-lg bg-white/10 px-3 py-2 hover:bg-white/20 cursor-pointer"
        onclick={() => onDecide?.(review!.reviewToken ?? review!.requestId, false)}>Cancel</button>
      <button type="button" class="rounded-lg bg-orange-300 text-slate-950 px-3 py-2 font-semibold cursor-pointer hover:bg-orange-200"
        onclick={() => onDecide?.(review!.reviewToken ?? review!.requestId, true)}>Send once</button>
    </div>
  </dialog>
{:else if open}
  <dialog use:modal aria-label="Review outgoing context" oncancel={() => open = false}
    class="absolute inset-0 m-auto w-[calc(100%-8px)] h-[calc(100%-8px)] max-w-none max-h-none z-30 bg-[#101217] flex flex-col p-4 gap-3 text-xs text-slate-200 rounded-2xl">
    <div class="flex items-center justify-between gap-2">
      <h2 class="text-sm font-semibold text-white truncate">Sharing in {chat.title}</h2>
      <button type="button" class="rounded p-1.5 hover:bg-white/10 cursor-pointer" aria-label="Close review" onclick={() => open = false}><X class="size-4" /></button>
    </div>
    <div class="overflow-y-auto hud-scroll flex-1 space-y-3 pr-1">
      <div class="space-y-1 rounded-lg border border-white/10 bg-white/[0.03] p-3">
        <h3 class="text-[11px] font-medium text-slate-400">Enabled destinations in fallback order</h3>
        <p class="text-orange-200 break-all">{preview?.destinations.join(' → ') || destination || 'No provider is ready'}</p>
        <p class="text-[11px] text-slate-400">Each destination can receive the selected fields and recent chat history.</p>
      </div>
      <div class="flex items-center justify-between">
        <h3 class="font-semibold">Profile for this chat</h3>
        {#if onSettings}<button type="button" class="inline-flex items-center gap-1 text-orange-200 cursor-pointer" onclick={onSettings}>Preferences <ArrowUpRight class="size-3" /></button>{/if}
      </div>
      <p class="text-[11px] text-slate-400">Changes apply to future requests and stop any active answers in this chat. Edited profile values follow your choices.</p>
      {#each fieldNames as key}
        <label class="flex items-start gap-2 rounded-lg bg-white/[0.04] px-3 py-2">
          <input type="checkbox" checked={selected[key]} disabled={!profile[key].trim() && !selected[key]}
            class="mt-0.5 accent-orange-300" onchange={(event) => onShare?.(chat.id, { ...selected, [key]: event.currentTarget.checked })} />
          <span class="min-w-0 space-y-1">
            <span class="block font-medium">{labels[key]}</span>
            <span class="block text-[11px] leading-relaxed text-slate-400 max-h-24 overflow-y-auto whitespace-pre-wrap break-words select-text">{profile[key] || 'Empty'}</span>
          </span>
        </label>
      {/each}
      {#if error}<p role="alert" class="text-rose-300">{error}</p>{/if}
      {#if preview}
        <details class="p-2.5 bg-black/20 rounded-lg">
          <summary class="cursor-pointer text-orange-200">System instructions and {preview.history.length} prior messages</summary>
          <p class="mt-2 whitespace-pre-wrap break-words select-text">{preview.system}</p>
          {#each preview.history as message}
            <p class="mt-2 whitespace-pre-wrap break-words border-t border-white/10 pt-2 select-text"><strong>{message.role}</strong> · {message.text}</p>
          {/each}
        </details>
      {/if}
      <div>
        <h3 class="mb-1 font-medium">Current draft</h3>
        <p class="whitespace-pre-wrap break-words text-slate-400 select-text">{draft.trim() || 'No typed prompt yet'}</p>
      </div>
    </div>
    <button type="button" class="rounded-lg py-2 text-xs font-semibold bg-orange-300 text-slate-950 cursor-pointer hover:bg-orange-200" onclick={() => open = false}>Back to chat</button>
  </dialog>
{/if}
