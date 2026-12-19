<script lang="ts">
  import { brand } from '../lib/brand.svelte';

  let { onOpenUrl }: { onOpenUrl?: (url: string) => void } = $props();
</script>

<div class="inline-flex items-center gap-1.5 text-[10px] text-slate-400">
  <span>{brand.name}</span>
  <span class="text-slate-600" aria-hidden="true">/</span>
  <button
    type="button"
    onclick={() => onOpenUrl?.('https://github.com/' + brand.handle)}
    title={'View @' + brand.handle + ' on GitHub'}
    class="hover:text-orange-300 transition-colors cursor-pointer"
  >
    @{brand.handle}
  </button>
</div>
