<script lang="ts">
  import { author } from '../../package.json';

  let { onOpenUrl }: { onOpenUrl?: (url: string) => void } = $props();
</script>

<div class="inline-flex items-center gap-1.5 text-[10px] text-slate-400">
  <span>Rustcluely</span>
  <span class="text-slate-600" aria-hidden="true">/</span>
  <button
    type="button"
    onclick={() => onOpenUrl?.('https://github.com/' + author)}
    title="View @{author} on GitHub"
    class="hover:text-orange-300 transition-colors cursor-pointer"
  >
    @{author}
  </button>
</div>
