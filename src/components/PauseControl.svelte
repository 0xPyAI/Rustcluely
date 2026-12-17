<script lang="ts">
  import { Pause, Play } from 'lucide-svelte';
  import { withKey, type Controls } from '../lib/controls';
  let { controls, compact = false }: { controls: Controls; compact?: boolean } = $props();

  const label = $derived(controls.paused ? 'Resume' : 'Pause all');
  const detail = $derived(controls.paused
    ? 'Voice, Auto-Watch and typing stay off until you start them.'
    : 'Stop voice, Auto-Watch, typing and requests. Chats stay saved.');
</script>

<button
  type="button"
  aria-label={label}
  title={withKey(controls, 'pause', label) + ' · ' + detail}
  onclick={controls.togglePause}
  class="inline-flex items-center justify-center shrink-0 cursor-pointer gap-1 rounded-lg text-[11px] font-medium transition-colors {compact ? 'p-1.5' : 'px-2 py-1'} {controls.paused ? 'bg-amber-400/20 text-amber-200 hover:bg-amber-400/30' : 'text-orange-200 hover:bg-orange-400/15'}"
>
  {#if controls.paused}
    <Play class="size-3.5" />
  {:else}
    <Pause class="size-3.5" />
  {/if}
  {#if !compact || controls.paused}{label}{/if}
</button>
