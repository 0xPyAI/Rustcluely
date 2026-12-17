<script lang="ts">
  import { Check, Circle, Download, Pause, Play, X } from 'lucide-svelte';
  import type { ModelDownloadProgress, WhisperModelId, WhisperModelSpec } from '../lib/types';
  import { voiceModels } from '../lib/voiceModels';

  interface Props {
    models: WhisperModelSpec[];
    selected?: WhisperModelId;
    compact?: boolean;
    downloadProgress: ModelDownloadProgress | null;
    onSelect: (id: WhisperModelId) => void;
    onDownloadWhisper: (id: WhisperModelId) => void;
    onPauseDownload?: () => void;
    onResumeDownload?: () => void;
    onCancelDownload?: () => void;
  }

  let {
    models, selected, compact = false, downloadProgress: progress, onSelect,
    onDownloadWhisper, onPauseDownload, onResumeDownload, onCancelDownload,
  }: Props = $props();

  const busy = $derived(Boolean(progress && !progress.done));
</script>

<div class="space-y-1.5">
  {#if progress && progress.status !== 'done'}
    {@const name = voiceModels[progress.modelId]?.name ?? progress.modelId}
    {#if progress.status === 'error'}
      <p role="alert" class="break-words text-[11px] text-rose-300">Couldn’t download {name}. {progress.error}</p>
    {:else if progress.status === 'cancelled'}
      <p role="status" class="text-[11px] text-slate-300">Cancelled {name} download.</p>
    {:else}
      {@const paused = progress.status === 'paused'}
      <div class="space-y-1.5 rounded-lg bg-black/25 px-3 py-2 text-[11px]">
        <div class="flex items-center justify-between gap-2">
          <span class="text-slate-200 tabular-nums">
            {paused ? 'Paused' : 'Downloading'} {name} · {progress.percent}%
            {#if progress.totalBytes}
              ({(progress.downloadedBytes / 1e6).toFixed(1)} / {(progress.totalBytes / 1e6).toFixed(1)} MB)
            {/if}
          </span>
          <div class="flex shrink-0 items-center gap-2.5">
            {#if paused}
              <button type="button" onclick={onResumeDownload} class="inline-flex items-center gap-1 text-emerald-300 cursor-pointer">
                <Play class="size-3" /> Resume
              </button>
            {:else}
              <button type="button" onclick={onPauseDownload} class="inline-flex items-center gap-1 text-amber-200 cursor-pointer">
                <Pause class="size-3" /> Pause
              </button>
            {/if}
            <button type="button" onclick={onCancelDownload} class="inline-flex items-center gap-1 text-rose-300 cursor-pointer">
              <X class="size-3" /> Cancel
            </button>
          </div>
        </div>
        <progress aria-label="{name} download" value={progress.percent} max="100" class="block h-1.5 w-full accent-orange-300"></progress>
      </div>
    {/if}
  {/if}

  {#each models as model (model.id)}
    {@const active = selected === model.id}
    {@const name = voiceModels[model.id]?.name ?? model.id}
    {@const retry = progress?.modelId === model.id && progress.status === 'error'}
    <div
      class="flex items-center gap-2 rounded-xl border px-3 transition-colors {active
        ? 'border-orange-400/50 bg-orange-500/10'
        : 'border-white/10 bg-white/[0.03] hover:bg-white/[0.06]'}"
    >
      <button
        type="button"
        aria-label="Select {name}"
        aria-pressed={active}
        disabled={!compact && !model.installed}
        title={model.installed ? 'Use this model for offline voice' : 'Download this model before using it'}
        onclick={() => onSelect(model.id)}
        class="flex flex-1 min-w-0 items-center gap-2.5 text-left enabled:cursor-pointer py-2"
      >
        {#if active}
          <span class="inline-flex size-4 shrink-0 items-center justify-center rounded-full bg-orange-300 text-slate-950">
            <Check class="size-3" strokeWidth={3} />
          </span>
        {:else}
          <Circle class="size-4 shrink-0 text-slate-500" />
        {/if}
        <span class="min-w-0">
          <span class="flex flex-wrap items-baseline gap-x-2">
            <span class="text-xs font-semibold {active ? 'text-orange-100' : 'text-slate-100'}">{name}</span>
            <span class="text-[10px] tabular-nums text-slate-400">~{model.approxMb} MB</span>
          </span>
          <span class="block text-[11px] leading-4 text-slate-300">{voiceModels[model.id]?.detail ?? model.filename}</span>
          {#if !compact && model.note}
            <span class="block text-[10px] text-slate-400">{model.note}</span>
          {/if}
        </span>
      </button>
      {#if model.installed}
        <span class="inline-flex items-center gap-1 text-[11px] text-emerald-300">
          <Check class="size-3" /> Ready
        </span>
      {:else if busy && progress?.modelId === model.id}
        <span class="text-xs font-medium tabular-nums text-orange-200">{progress.percent}%</span>
      {:else}
        <button
          type="button"
          disabled={busy}
          aria-label="{retry ? 'Retry download for' : 'Download'} {name}"
          onclick={() => onDownloadWhisper(model.id)}
          class="inline-flex shrink-0 items-center gap-1 rounded-lg bg-white/10 px-2.5 py-1.5 text-[11px] font-medium text-slate-100 enabled:hover:bg-white/20 disabled:opacity-45 enabled:cursor-pointer"
        >
          <Download class="size-3" />
          {retry ? 'Retry' : 'Download'}
        </button>
      {/if}
    </div>
  {:else}
    <p class="text-xs text-slate-400">The offline model list is unavailable. Open Preferences to try again.</p>
  {/each}
</div>
