<script lang="ts">
  import { brand } from '../../lib/brand.svelte';
  import { Eye, Info } from 'lucide-svelte';
  import ShortcutEditor from '../ShortcutEditor.svelte';
  import { clonePlain } from '../../lib/clone';
  import { withKey, type Controls } from '../../lib/controls';
  import type { AppSettings } from '../../lib/types';

  interface Props {
    draft: AppSettings;
    commit: (next: AppSettings) => void;
    controls: Controls;
    openInfoKey: string | null;
    toggleInfo: (key: string) => void;
  }

  let { draft, commit, controls, openInfoKey, toggleInfo }: Props = $props();
</script>

        <div class="space-y-3">
          <div class="rounded-xl border border-white/10 bg-white/[0.03] p-3.5 space-y-3">
            <div class="space-y-1.5">
              <div class="flex items-center justify-between">
                <div>
                  <div class="flex items-center gap-1.5 font-medium">
                    <span>Hide from Screen Share & Recording</span>
                    <button type="button" onclick={() => toggleInfo('hideShare')} class="text-slate-400 hover:text-emerald-300 cursor-pointer" title="What does this do?">
                      <Info class="w-3.5 h-3.5" />
                    </button>
                  </div>
                  <div class="text-[11px] text-slate-400">Ask Windows to exclude the overlay from supported captures</div>
                </div>
                <input
                  type="checkbox"
                  aria-label="Hide from Screen Share & Recording"
                  checked={draft.stealth.excludeFromCapture}
                  onchange={(e) => {
                    const next = clonePlain(draft);
                    next.stealth.excludeFromCapture = e.currentTarget.checked;
                    commit(next);
                  }}
                  class="accent-emerald-400 cursor-pointer"
                />
              </div>
              {#if openInfoKey === 'hideShare'}
                <p class="text-[10px] text-emerald-200/90 bg-emerald-500/10 rounded-lg px-2.5 py-1.5">
                  Windows hides {brand.name} from supported captures, Alt+Tab and Peek previews. {brand.name} verifies the filter and rechecks it after display, sleep and driver changes. Some capture tools can still show the overlay. Check a preview before sharing sensitive content.
                </p>
              {/if}
            </div>

            <div class="space-y-1.5">
              <div class="flex items-center justify-between">
                <div>
                  <div class="flex items-center gap-1.5 font-medium">
                    <span>Stealth Evasion</span>
                    <button type="button" onclick={() => toggleInfo('evasion')} class="text-slate-400 hover:text-emerald-300 cursor-pointer" title="What does this do?">
                      <Info class="w-3.5 h-3.5" />
                    </button>
                  </div>
                  <div class="text-[11px] text-slate-400">Lower local detection signals and use a randomized release copy</div>
                </div>
                <input
                  type="checkbox"
                  aria-label="Stealth Evasion"
                  checked={draft.stealth.evasionMode}
                  onchange={(e) => {
                    const next = clonePlain(draft);
                    next.stealth.evasionMode = e.currentTarget.checked;
                    commit(next);
                  }}
                  class="accent-emerald-400 cursor-pointer"
                />
              </div>
              {#if openInfoKey === 'evasion'}
                <p class="text-[10px] text-emerald-200/90 bg-emerald-500/10 rounded-lg px-2.5 py-1.5">
                  Uses per-launch neutral window titles and run folders, renamed helper window classes, a hidden hotkey helper, clean event-loop helper styles, capture exclusion, a fresh renamed release copy with scrubbed brand strings and version details plus random trailing bytes, neutral data and log paths, neutral credential names, a neutral WebView2 profile path, masked page text and attributes with accessibility hidden on the app root, and neutral single-instance kernel objects. Restart {brand.name} after you turn this on to use the renamed copy. Kernel tools, screen photos, remote checks, process memory inspection and WebView2 child window classes can still detect it.
                </p>
              {/if}
            </div>

            <div class="space-y-1.5">
              <div class="flex items-center justify-between">
                <div>
                  <div class="flex items-center gap-1.5 font-medium">
                    <span>Solid Background (Higher Privacy)</span>
                    <button type="button" onclick={() => toggleInfo('solidMode')} class="text-slate-400 hover:text-emerald-300 cursor-pointer" title="What does this do?">
                      <Info class="w-3.5 h-3.5" />
                    </button>
                  </div>
                  <div class="text-[11px] text-slate-400">Turns off see-through glass blur for extra compatibility</div>
                </div>
                <input
                  type="checkbox"
                  aria-label="Solid Background (Higher Privacy)"
                  checked={draft.stealth.opaqueMode}
                  onchange={(e) => {
                    const next = clonePlain(draft);
                    next.stealth.opaqueMode = e.currentTarget.checked;
                    commit(next);
                  }}
                  class="accent-emerald-400 cursor-pointer"
                />
              </div>
              {#if openInfoKey === 'solidMode'}
                <p class="text-[10px] text-emerald-200/90 bg-emerald-500/10 rounded-lg px-2.5 py-1.5">
                  Uses a solid background for easier reading. The screen capture filter has its own setting.
                </p>
              {/if}
            </div>

            <div class="space-y-1.5">
              <div class="flex items-center justify-between">
                <div>
                  <div class="flex items-center gap-1.5 font-medium">
                    <span>Keep Keyboard Focus</span>
                    <button type="button" onclick={() => toggleInfo('keepFocus')} class="text-slate-400 hover:text-emerald-300 cursor-pointer" title="What does this do?">
                      <Info class="w-3.5 h-3.5" />
                    </button>
                  </div>
                  <div class="text-[11px] text-slate-400">Keep your editor active when you use the toolbar</div>
                </div>
                <input
                  type="checkbox"
                  aria-label="Keep Keyboard Focus"
                  checked={draft.stealth.nonActivating}
                  onchange={(e) => {
                    const next = clonePlain(draft);
                    next.stealth.nonActivating = e.currentTarget.checked;
                    commit(next);
                  }}
                  class="accent-emerald-400 cursor-pointer"
                />
              </div>
              {#if openInfoKey === 'keepFocus'}
                <p class="text-[10px] text-emerald-200/90 bg-emerald-500/10 rounded-lg px-2.5 py-1.5">
                  Keep typing in the active app after using a toolbar button. Click a text field to focus {brand.name}.
                </p>
              {/if}
            </div>

            <div class="space-y-1.5">
              <div class="flex items-center justify-between">
                <div>
                  <div class="flex items-center gap-1.5 font-medium">
                    <span>Click Through Overlay</span>
                    <button type="button" onclick={() => toggleInfo('clickThrough')} class="text-slate-400 hover:text-emerald-300 cursor-pointer" title="What does this do?">
                      <Info class="w-3.5 h-3.5" />
                    </button>
                  </div>
                  <div class="text-[11px] text-slate-400">Mouse clicks pass straight through Toolbar & Answer Box</div>
                </div>
                <input
                  type="checkbox"
                  aria-label="Click Through Overlay"
                  checked={draft.stealth.clickThrough}
                  onchange={(e) => {
                    const next = clonePlain(draft);
                    next.stealth.clickThrough = e.currentTarget.checked;
                    commit(next);
                  }}
                  class="accent-amber-400 cursor-pointer"
                />
              </div>
              {#if openInfoKey === 'clickThrough'}
                <p class="text-[10px] text-emerald-200/90 bg-emerald-500/10 rounded-lg px-2.5 py-1.5">
                  Lets you click buttons behind {brand.name} without moving it. Use {withKey(controls, "click_through", "the click-through toggle")} to turn clicks back on. Settings stays clickable.
                </p>
              {/if}
            </div>

            {#if !draft.stealth.opaqueMode}
              <div class="flex items-center justify-between gap-4">
                <div class="flex items-center gap-1.5">
                  <Eye class="w-3.5 h-3.5 text-slate-400" />
                  <span class="font-medium">Window Visibility / Transparency ({Math.round(draft.stealth.opacity * 100)}%)</span>
                  <button type="button" onclick={() => toggleInfo('opacity')} class="text-slate-400 hover:text-emerald-300 cursor-pointer" title="What does this do?">
                    <Info class="w-3.5 h-3.5" />
                  </button>
                </div>
                <input
                  type="range"
                  aria-label="Window Visibility / Transparency"
                  min="0.35"
                  max="0.98"
                  step="0.03"
                  value={draft.stealth.opacity}
                  oninput={(e) => {
                    draft.stealth.opacity = Number(e.currentTarget.value);
                  }}
                  onchange={(e) => {
                    const next = clonePlain(draft);
                    next.stealth.opacity = Number(e.currentTarget.value);
                    commit(next);
                  }}
                  class="w-36 accent-emerald-400"
                />
              </div>
              {#if openInfoKey === 'opacity'}
                <p class="text-[10px] text-emerald-200/90 bg-emerald-500/10 rounded-lg px-2.5 py-1.5">
                  Lower makes the overlay more see-through so text behind it stays readable; higher makes answers easier to read.
                </p>
              {/if}
            {/if}
          </div>

          <ShortcutEditor {controls} saved={draft.shortcuts ?? {}}
            onChange={(shortcuts) => commit({ ...clonePlain(draft), shortcuts })} />
        </div>
