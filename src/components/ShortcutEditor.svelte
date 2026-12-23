<script lang="ts">
  import { shortcutActions, type Controls } from '../lib/controls';
  let { controls, saved, onChange }: {
    controls: Controls;
    saved: Record<string, string>;
    onChange: (next: Record<string, string>) => void;
  } = $props();
  let editing = $state('');
  let value = $state('');

  function change(id: string, key?: string) {
    const next = { ...saved };
    if (key === undefined) delete next[id];
    else next[id] = key.trim();
    editing = '';
    onChange(next);
  }

  function autofocusInput(node: HTMLInputElement) {
    node.focus();
    node.select();
  }

  function handleEditKeyDown(e: KeyboardEvent) {
    if (e.key === 'Escape' && !e.isComposing && !e.repeat) {
      e.preventDefault();
      e.stopPropagation();
      editing = '';
    }
  }
</script>

<section class="rounded-xl border border-white/10 bg-white/[0.03] p-3 space-y-2">
  <h3 class="text-[11px] font-semibold uppercase tracking-wider text-slate-400">Global Shortcuts</h3>
  <p class="text-[11px] text-slate-400">Windows checks each key when you apply it. Esc always stops typing or cancels a snip.</p>
  {#each controls.shortcuts as row (row.id)}
    <div class="border-t border-white/[0.07] pt-2 text-[11px] space-y-2">
      <div class="flex items-center gap-2">
        <span class="flex-1 {row.id === 'panic' ? 'text-rose-200' : 'text-slate-200'}">{shortcutActions[row.id]}</span>
        {#if row.registered}
          <kbd class="font-mono rounded-md bg-emerald-500/10 px-2 py-1 text-emerald-200">{row.registered}</kbd>
        {:else if row.error}
          <span class="text-amber-200">Unavailable · {row.requested}</span>
        {:else}
          <span class="text-slate-400">Unassigned</span>
        {/if}
        <button type="button" class="rounded bg-white/10 px-2.5 py-1 hover:bg-white/15 cursor-pointer"
          aria-label={'Change ' + shortcutActions[row.id]}
          onclick={() => { editing = row.id; value = row.requested; }}>Change</button>
        <button type="button" disabled={!(row.id in saved)} class="text-slate-400 enabled:hover:text-white disabled:opacity-40 enabled:cursor-pointer"
          aria-label={'Reset ' + shortcutActions[row.id]} onclick={() => change(row.id)}>Reset</button>
      </div>
      {#if row.error}<p role="status" class="text-amber-200">{row.error}</p>{/if}
      {#if editing === row.id}
        <form class="flex items-center gap-2 pb-1" onsubmit={(event) => { event.preventDefault(); change(row.id, value); }}>
          <label class="flex-1 flex items-center gap-2 text-slate-400">
            Type the key names
            <input class="flex-1 min-w-0 rounded-lg bg-black/40 border border-white/15 px-2 py-1.5 text-slate-100 outline-none focus:border-orange-300"
              use:autofocusInput bind:value placeholder="Ctrl+Shift+K" maxlength="45"
              onkeydown={handleEditKeyDown} />
          </label>
          <button type="submit" class="font-medium bg-orange-300 text-slate-950 rounded-md px-2.5 py-1.5 cursor-pointer">Apply</button>
          <button type="button" class="text-rose-200 cursor-pointer" onclick={() => change(row.id, '')}>Unassign</button>
          <button type="button" class="text-slate-300 cursor-pointer" onclick={() => editing = ''}>Cancel</button>
        </form>
      {/if}
    </div>
  {:else}
    <p class="text-slate-400">Open the Windows app to check and edit assigned shortcuts.</p>
  {/each}
</section>
