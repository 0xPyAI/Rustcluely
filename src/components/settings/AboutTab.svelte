<script lang="ts">
  import { Download, RefreshCw, Star, X } from 'lucide-svelte';
  import logo from '../../assets/app-logo.svg';
  import { version as packageVersion } from '../../../package.json';
  import { brand } from '../../lib/brand.svelte';
  import type { AppUpdateState, GitHubRepoStats } from '../../lib/types';

  interface Props {
    updateState?: AppUpdateState | null;
    githubStats?: GitHubRepoStats | null;
    localOnly?: boolean;
    onCheckForUpdate?: () => void;
    onInstallUpdate?: () => void;
    onCancelUpdate?: () => void;
    onOpenUrl?: (url: string) => void;
  }

  let {
    updateState = null,
    githubStats = null,
    localOnly = false,
    onCheckForUpdate,
    onInstallUpdate,
    onCancelUpdate,
    onOpenUrl,
  }: Props = $props();

  const localOnlyTooltip = 'Turn off Local only in AI Models to check for updates';
  const updateBusy = $derived(
    updateState?.status === 'checking' ||
      updateState?.status === 'downloading' ||
      updateState?.status === 'installing'
  );
</script>

        <div class="space-y-3.5">
          <div class="rounded-2xl border border-orange-400/20 bg-gradient-to-br from-orange-500/12 via-white/[0.02] to-amber-500/5 p-4 space-y-3">
            <div class="flex items-start justify-between gap-3 flex-wrap">
              <div class="flex items-center gap-3">
                <img src={logo} alt="" draggable="false" class="size-12 shrink-0" />
                <div>
                  <div class="flex items-center gap-2">
                    <h2 class="text-sm font-semibold text-white">{brand.name}</h2>
                    <span class="text-[10px] font-mono px-2 py-0.5 rounded-full bg-orange-500/15 text-orange-200">
                      v{updateState?.currentVersion ?? packageVersion}
                    </span>
                    <span class="text-[10px] font-mono px-2 py-0.5 rounded-full bg-white/10 text-slate-300">
                      Windows x64
                    </span>
                  </div>
                  <p class="text-[11px] text-slate-300 mt-0.5">
                    A desktop assistant for code, screen text and voice.
                  </p>
                </div>
              </div>

              {#if githubStats}
                <button
                  type="button"
                  onclick={() => onOpenUrl?.(githubStats.repoUrl)}
                  class="inline-flex items-center gap-2 rounded-full border border-white/15 bg-black/35 hover:bg-black/55 px-3 py-1 text-[10px] font-mono text-slate-200 cursor-pointer"
                >
                  <span class="inline-flex items-center gap-1 text-amber-300">
                    <Star class="w-3 h-3 fill-amber-300" />
                    {githubStats.stars.toLocaleString()} stars
                  </span>
                  <span class="text-slate-600">·</span>
                  <span class="inline-flex items-center gap-1 text-emerald-300">
                    <Download class="w-3 h-3" />
                    {githubStats.downloads.toLocaleString()} downloads
                  </span>
                </button>
              {/if}
            </div>

            <div class="grid grid-cols-2 gap-2 text-[11px] text-slate-300">
              <div class="rounded-lg border border-white/10 bg-black/25 px-3 py-2">
                <span class="font-medium text-white">Local tools</span><br />Read screen text with Windows OCR and transcribe audio with Whisper or Nemotron.
              </div>
              <div class="rounded-lg border border-white/10 bg-black/25 px-3 py-2">
                <span class="font-medium text-white">Your AI provider</span><br />Use a local model with Ollama or send prompts to the providers you enable.
              </div>
            </div>
          </div>

          <!-- Software Updates -->
          <div class="rounded-xl border border-white/10 bg-white/[0.03] p-4 space-y-2.5">
            <div class="flex items-center justify-between gap-2 flex-wrap">
              <div>
                <div class="text-xs font-semibold text-white">App Updates</div>
                <div class="text-[11px] text-slate-400">
                  {#if updateState?.status === 'disabled'}
                    Installed version <span class="font-mono text-slate-200">v{updateState.currentVersion}</span>.
                    Update this local build by running a newer {brand.name} installer.
                  {:else if updateState?.status === 'available'}
                    New version <span class="font-mono text-emerald-300">v{updateState.availableVersion}</span> is ready to install.
                  {:else if updateState?.status === 'downloading'}
                    Downloading <span class="font-mono text-emerald-300">v{updateState.availableVersion}</span> ({updateState.percent}% · {(updateState.downloadedBytes / (1024 * 1024)).toFixed(1)}{updateState.totalBytes ? ` / ${(updateState.totalBytes / (1024 * 1024)).toFixed(1)}` : ''} MB)
                  {:else if updateState?.status === 'installing'}
                    Installing <span class="font-mono text-emerald-300">v{updateState.availableVersion}</span> and restarting...
                  {:else if updateState?.status === 'up_to_date'}
                    You are on the latest version (<span class="font-mono text-slate-200">v{updateState.currentVersion}</span>).
                  {:else if updateState?.status === 'checking'}
                    Checking GitHub Releases for a newer version...
                  {:else if updateState?.status === 'error'}
                    <span class="text-rose-300">{updateState.error}</span>
                  {:else}
                    Installed version <span class="font-mono text-slate-200">v{updateState?.currentVersion ?? packageVersion}</span>.
                  {/if}
                </div>
              </div>

              <div class="flex items-center gap-2 shrink-0">
                {#if updateState?.status === 'available' && onInstallUpdate}
                  <button
                    type="button"
                    disabled={localOnly || updateBusy}
                    onclick={() => onInstallUpdate?.()}
                    title={localOnly ? localOnlyTooltip : undefined}
                    class="inline-flex items-center gap-1.5 rounded-lg bg-emerald-500/20 hover:bg-emerald-500/30 border border-emerald-400/35 px-3 py-1.5 text-[11px] font-medium text-emerald-100 cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed"
                  >
                    <Download class="w-3.5 h-3.5 text-emerald-300" />
                    Install v{updateState.availableVersion} & Restart
                  </button>
                {:else if updateState?.status === 'downloading' && updateState.canCancel && onCancelUpdate}
                  <button
                    type="button"
                    onclick={() => onCancelUpdate?.()}
                    class="inline-flex items-center gap-1.5 rounded-lg bg-rose-500/20 hover:bg-rose-500/30 border border-rose-400/30 px-3 py-1.5 text-[11px] font-medium text-rose-200 cursor-pointer"
                  >
                    <X class="w-3.5 h-3.5" />
                    Cancel Download
                  </button>
                {/if}
                {#if onCheckForUpdate && updateState && updateState.status !== 'disabled'}
                  <button
                    type="button"
                    disabled={localOnly || updateBusy}
                    title={localOnly ? localOnlyTooltip : undefined}
                    onclick={() => onCheckForUpdate?.()}
                    class="inline-flex items-center gap-1.5 rounded-lg bg-white/10 hover:bg-white/20 disabled:opacity-50 px-3 py-1.5 text-[11px] font-medium text-slate-100 cursor-pointer disabled:cursor-not-allowed"
                  >
                    <RefreshCw class="w-3.5 h-3.5 {updateState?.status === 'checking' ? 'animate-spin' : ''}" />
                    {updateState?.status === 'checking' ? 'Checking...' : 'Check for Updates'}
                  </button>
                {/if}
              </div>
            </div>

            {#if updateState?.status === 'downloading'}
              <div class="h-1.5 w-full rounded-full bg-white/10 overflow-hidden">
                <div
                  class="h-full bg-emerald-400 transition-all duration-150"
                  style="width: {updateState.percent}%"
                ></div>
              </div>
            {/if}

            {#if updateState?.status === 'available' && updateState.releaseNotes}
              <div class="rounded-lg border border-white/10 bg-black/30 p-2.5 text-[11px] text-slate-300 whitespace-pre-wrap max-h-28 overflow-y-auto">
                {updateState.releaseNotes}
              </div>
            {/if}
          </div>

          <div class="rounded-xl border border-white/10 bg-white/[0.03] p-4 space-y-3">
            <div class="flex items-center justify-between gap-3">
              <div>
                <h3 class="text-xs font-semibold text-white">Project</h3>
                <p class="text-[11px] text-slate-300 mt-1">Maintained by @{brand.handle} · MIT license</p>
              </div>
              <button
                type="button"
                onclick={() => onOpenUrl?.('https://github.com/' + brand.handle)}
                class="rounded-lg bg-white/10 hover:bg-white/20 px-3 py-1.5 text-[11px] font-medium text-slate-100 cursor-pointer"
              >
                GitHub · @{brand.handle}
              </button>
            </div>
            <div class="border-t border-white/10 pt-2.5 text-[11px] leading-relaxed text-slate-400">
              <p>{brand.name} stores your chats, settings and profile on this PC. Windows Credential Manager holds your API keys.</p>
              <p class="mt-1">If Windows blocks typing into an elevated app, {brand.name} copies the snippet for you to paste with <kbd class="font-mono text-slate-200">Ctrl+V</kbd>.</p>
            </div>
          </div>
        </div>
