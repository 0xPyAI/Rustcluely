<script lang="ts">
  import { Check, Circle, Download, Pause, Play, X } from 'lucide-svelte';
  import type { BenchmarkResult, ModelDownloadProgress, WhisperModelId, WhisperModelSpec } from '../lib/types';
  import { voiceModels } from '../lib/voiceModels';

  interface Props {
    models: WhisperModelSpec[];
    paused?: boolean;
    localOnly?: boolean;
    onBenchmark?: (id: WhisperModelId) => Promise<BenchmarkResult>;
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
    models, selected, compact = false, paused: blocked = false, localOnly = false, onBenchmark, downloadProgress: progress, onSelect,
    onDownloadWhisper, onPauseDownload, onResumeDownload, onCancelDownload,
  }: Props = $props();

  const busy = $derived(Boolean(progress && !progress.done));
  let running = $state<WhisperModelId | null>(null);
  let results = $state<BenchmarkResult[]>([]);
  let sampleError = $state('');
  async function trySample(id: WhisperModelId) {
    if (!onBenchmark || running) return;
    sampleError = '';
    running = id;
    try {
      const report = await onBenchmark(id);
      results = [report, ...results.filter(item => item.modelId !== id || item.liveCaptions !== report.liveCaptions)];
    } catch (error) {
      sampleError = String(error);
    } finally {
      running = null;
    }
  }
</script>

<div class="space-y-1.5">
  {#if blocked || localOnly}
    <p class="text-[11px] text-amber-200">{blocked ? 'Resume to use voice controls.' : 'Downloads are off in Local only. Installed models work offline.'}</p>
  {/if}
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
            {progress.status === 'verifying' ? 'Verifying SHA-256' : paused ? 'Paused' : 'Downloading'} {name} · {progress.percent}%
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
              <button type="button" disabled={progress.status === "verifying"} onclick={onPauseDownload} class="inline-flex items-center gap-1 text-amber-200 cursor-pointer">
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
    {@const repair = Boolean(model.repairFiles?.length)}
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
          {#if repair}
            <span class="block text-[10px] text-amber-200 break-all">Repair needed · {model.repairFiles?.join(', ')}</span>
          {/if}
          {#if !compact && model.note}
            <span class="block text-[10px] text-slate-400">{model.note}</span>
          {/if}
        </span>
      </button>
      {#if model.installed}
        {#if onBenchmark}
          <button type="button" disabled={blocked || running !== null || busy}
            aria-label={'Try sample with ' + name} title="English sample on this PC. Leaves your microphone and selected model unchanged."
            onclick={() => trySample(model.id)}
            class="rounded-lg shrink-0 border border-orange-300/20 text-orange-200 px-2.5 py-1.5 text-[11px] bg-orange-400/10 enabled:hover:bg-orange-400/20 enabled:cursor-pointer disabled:opacity-60">
            {running === model.id ? 'Testing…' : 'Try sample'}
          </button>
        {/if}
        <span title="All model files passed SHA-256 verification" class="inline-flex items-center gap-1 text-[11px] text-emerald-300">
          <Check class="size-3" /> Ready
        </span>
      {:else if busy && progress?.modelId === model.id}
        <span class="text-xs font-medium tabular-nums text-orange-200">{progress.percent}%</span>
      {:else}
        <button
          type="button"
          disabled={busy || blocked || localOnly || running !== null}
          aria-label="{repair ? 'Repair' : retry ? 'Retry download for' : 'Download'} {name}"
          onclick={() => onDownloadWhisper(model.id)}
          class="inline-flex shrink-0 items-center gap-1 rounded-lg bg-white/10 px-2.5 py-1.5 text-[11px] font-medium text-slate-100 enabled:hover:bg-white/20 disabled:opacity-45 enabled:cursor-pointer"
        >
          <Download class="size-3" />
          {repair ? 'Repair' : retry ? 'Retry' : 'Download'}
        </button>
      {/if}
    </div>
  {:else}
    <p class="text-xs text-slate-400">The offline model list is unavailable. Open Preferences to try again.</p>
  {/each}
  {#if running}
    <p role="status" class="text-[11px] text-orange-100">Running a local English sample · No microphone or network required.</p>
  {/if}
  {#if sampleError}<p role="alert" class="text-[11px] text-rose-200">{sampleError}</p>{/if}
  {#if results.length > 0}
    <div class="rounded-xl border border-orange-400/20 bg-black/20 p-3 text-[11px] space-y-2">
      <div class="flex items-center justify-between">
        <span class="font-semibold text-orange-200">On this PC · English · {(results[0].durationMs/1000).toFixed(2)} s</span>
        <button type="button" class="text-slate-400 hover:text-white cursor-pointer" onclick={() => results = []}>Clear results</button>
      </div>
      <p class="text-slate-300">{results[0].cpu}</p>
      {#each results as report}
        <div class="border-t border-white/10 pt-2">
          <p class="font-medium text-slate-100">{voiceModels[report.modelId].name} · Captions {report.liveCaptions ? 'on' : 'off'}</p>
          <div class="grid grid-cols-4 my-1.5 gap-1.5 text-[10px] text-slate-400">
            {#each [
              ['Warm-up', Math.round(report.warmUpMs) + ' ms'],
              ['Avg. caption', report.captionMs === null ? 'Off' : Math.round(report.captionMs) + ' ms'],
              ['Finalization', Math.round(report.finalMs) + ' ms'],
              ['Word error', report.wordErrorRate.toFixed(1) + '%'],
            ] as metric}
              <div class="rounded-md bg-white/5 p-2">{metric[0]}<strong class="block text-xs text-emerald-200 tabular-nums">{metric[1]}</strong></div>
            {/each}
          </div>
          <details>
            <summary class="text-slate-300 cursor-pointer">Compare transcript with reference</summary>
            <p class="mt-1 text-emerald-100">{report.reference}</p>
            <p class="mt-1 text-slate-300">{report.transcript || 'No speech recognized'}</p>
          </details>
        </div>
      {/each}
      <p class="text-[10px] text-slate-400">Warm-up includes loading and the first second of speech. Captions use 900 ms steps. Timings exclude silence and playback. One clip cannot predict performance on all speech.</p>
      <p class="text-[10px] text-slate-400 select-text">{results[0].sample} · V. Panayotov et al. · https://www.openslr.org/12/ · Decoded to PCM under CC BY 4.0 · https://creativecommons.org/licenses/by/4.0/</p>
    </div>
  {/if}
</div>
