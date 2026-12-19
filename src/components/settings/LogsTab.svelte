<script lang="ts">
  import { brand } from '../../lib/brand.svelte';
  import { RefreshCw, RotateCcw, Sparkles, Trash2 } from 'lucide-svelte';
  import { withKey, type Controls } from '../../lib/controls';
  import type { LogEntry } from '../../lib/types';

  interface Props {
    logs?: LogEntry[];
    controls: Controls;
    voiceShortcut?: string | null;
    onRefreshLogs?: () => void;
    onClearLogs?: () => void;
    onCopyText?: (text: string) => void;
    onRestartOnboarding?: () => void;
    onResetDefaults?: () => void;
  }

  let {
    logs = [],
    controls,
    voiceShortcut = 'Alt+R',
    onRefreshLogs,
    onClearLogs,
    onCopyText,
    onRestartOnboarding,
    onResetDefaults,
  }: Props = $props();

  let logFilter = $state<'ALL' | 'ERROR' | 'WARN' | 'INFO'>('ALL');
  const filteredLogs = $derived(
    logFilter === 'ALL' ? logs : logs.filter((entry) => entry.level === logFilter)
  );
</script>

        <div class="space-y-3">
          <div class="rounded-xl border border-white/10 bg-white/[0.03] p-3.5 space-y-2">
            <div class="text-[11px] font-semibold uppercase tracking-wider text-emerald-300">
              Getting started with {brand.name}
            </div>
            <ol class="list-decimal list-inside space-y-1 text-[11px] text-slate-300 leading-relaxed">
              <li>Enable a provider under <strong class="text-white">AI Models</strong>. Enter your key if needed, then click <strong class="text-white">Test</strong>.</li>
              <li>Use {withKey(controls, 'pause', 'Pause all')} to stop processing. Edit global shortcuts under <strong>Stealth &amp; Keys</strong>.</li>
              <li>Pick a skill and language on the toolbar. Drag the {brand.name} icon to move it.</li>
              <li>Use {withKey(controls, 'snip', 'Snip')} to select an area or {withKey(controls, 'snap', 'Snap')} for the full screen.</li>
              <li>Set up a speech model in <strong class="text-white">Audio & Whisper</strong>. Use the microphone button{#if voiceShortcut} or press <kbd class="font-mono">{voiceShortcut}</kbd>{/if} to start or stop listening.</li>
              <li>Use {withKey(controls, 'chat_focus', 'Chat')} to ask a question in the current chat. Use the arrows to switch chats.</li>
              <li>Copy a code block from the sidebar or choose <strong class="text-white">Type</strong> to enter it in an editor. Press <kbd class="font-mono">Esc</kbd> to stop.</li>
            </ol>
          </div>

          <div class="rounded-xl border border-white/10 bg-white/[0.03] p-3.5 flex items-center justify-between gap-3 flex-wrap">
            <div>
              <div class="text-xs font-medium text-slate-100">Setup Wizard & Factory Defaults</div>
              <div class="text-[11px] text-slate-400">Re-run the welcome walkthrough or restore all app preferences to default values.</div>
            </div>
            <div class="flex items-center gap-2">
              {#if onRestartOnboarding}
                <button
                  type="button"
                  onclick={() => onRestartOnboarding?.()}
                  class="inline-flex items-center gap-1.5 rounded-lg bg-emerald-500/20 hover:bg-emerald-500/30 border border-emerald-400/30 px-2.5 py-1.5 text-[11px] font-medium text-emerald-100 cursor-pointer"
                >
                  <Sparkles class="w-3.5 h-3.5" />
                  Start from Onboarding
                </button>
              {/if}
              {#if onResetDefaults}
                <button
                  type="button"
                  onclick={() => onResetDefaults?.()}
                  class="inline-flex items-center gap-1.5 rounded-lg bg-white/10 hover:bg-white/20 px-2.5 py-1.5 text-[11px] font-medium text-slate-100 cursor-pointer"
                >
                  <RotateCcw class="w-3.5 h-3.5" />
                  Reset All Settings
                </button>
              {/if}
            </div>
          </div>

          <div class="rounded-xl border border-white/10 bg-white/[0.03] p-3.5 space-y-2.5">
            <div class="flex items-center justify-between gap-2 flex-wrap">
              <div class="text-[11px] font-semibold uppercase tracking-wider text-slate-300">
                Diagnostics Logger ({filteredLogs.length})
              </div>
              <div class="flex items-center gap-1">
                {#each ['ALL', 'ERROR', 'WARN', 'INFO'] as lvl (lvl)}
                  <button
                    type="button"
                    onclick={() => (logFilter = lvl as typeof logFilter)}
                    class="rounded px-2 py-0.5 text-[10px] font-mono cursor-pointer {logFilter === lvl
                      ? 'bg-emerald-500/25 text-emerald-200'
                      : 'bg-white/5 text-slate-400 hover:text-slate-200'}"
                  >
                    {lvl}
                  </button>
                {/each}
                <button
                  type="button"
                  onclick={() => onRefreshLogs?.()}
                  class="rounded p-1 bg-white/5 hover:bg-white/15 text-slate-300 cursor-pointer"
                  title="Refresh logs"
                >
                  <RefreshCw class="w-3 h-3" />
                </button>
                <button
                  type="button"
                  onclick={() => {
                    const dump = filteredLogs
                      .map((l) => `[${new Date(l.timestampMs).toISOString()}] [${l.level}] [${l.source}] ${l.message}`)
                      .join('\n');
                    onCopyText?.(dump || 'No logs recorded');
                  }}
                  class="rounded px-2 py-0.5 text-[10px] bg-white/5 hover:bg-white/15 text-slate-300 cursor-pointer"
                >
                  Copy
                </button>
                <button
                  type="button"
                  onclick={() => onClearLogs?.()}
                  class="rounded p-1 bg-rose-500/15 hover:bg-rose-500/30 text-rose-300 cursor-pointer"
                  title="Clear logs"
                >
                  <Trash2 class="w-3 h-3" />
                </button>
              </div>
            </div>

            <div class="max-h-52 overflow-y-auto hud-scroll rounded-lg border border-white/10 bg-black/45 p-2 font-mono text-[10px] space-y-1 select-text">
              {#if filteredLogs.length === 0}
                <div class="text-slate-500 py-4 text-center">No diagnostic entries matching filter.</div>
              {:else}
                {#each filteredLogs.slice().reverse() as log (log.id)}
                  <div class="leading-snug break-all">
                    <span class="text-slate-500">{new Date(log.timestampMs).toLocaleTimeString()}</span>
                    <span class="mx-1 {log.level === 'ERROR' ? 'text-rose-400' : log.level === 'WARN' ? 'text-amber-300' : 'text-emerald-300'}">[{log.level}]</span>
                    <span class="text-slate-400">{log.source}:</span>
                    <span class="text-slate-200 ml-1">{log.message}</span>
                  </div>
                {/each}
              {/if}
            </div>
          </div>
        </div>
