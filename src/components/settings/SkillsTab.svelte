<script lang="ts">
  import { brand } from '../../lib/brand.svelte';
  import { Info } from 'lucide-svelte';
  import DropdownMenu from '../DropdownMenu.svelte';
  import { clonePlain } from '../../lib/clone';
  import { BUILTIN_SKILLS, CODING_LANGUAGES } from '../../lib/catalog';
  import type { Controls } from '../../lib/controls';
  import type { AppSettings } from '../../lib/types';

  interface Props {
    draft: AppSettings;
    commit: (next: AppSettings) => void;
    controls: Controls;
    openInfoKey: string | null;
    toggleInfo: (key: string) => void;
  }

  let {
    draft,
    commit,
    controls,
    openInfoKey,
    toggleInfo,
  }: Props = $props();
</script>

        <div class="space-y-3 rounded-xl border border-white/10 bg-white/[0.03] p-3.5">
          <div class="flex items-center justify-between">
            <div>
              <div class="flex items-center gap-1.5 font-medium">
                <span>Default Answer Style</span>
                <button type="button" onclick={() => toggleInfo('defaultSkill')} class="text-slate-400 hover:text-emerald-300 cursor-pointer" title="What does this do?">
                  <Info class="w-3.5 h-3.5" />
                </button>
              </div>
              <div class="text-[11px] text-slate-400">Tailors how {brand.name} formats solutions</div>
            </div>
            <DropdownMenu
              compact={false}
              align="right"
              value={draft.activeSkill}
              options={BUILTIN_SKILLS.map((s) => ({ id: s.id, label: s.name }))}
              onSelect={(id) => {
                const next = clonePlain(draft);
                next.activeSkill = id;
                commit(next);
              }}
            />
          </div>
          {#if openInfoKey === 'defaultSkill'}
            <p class="text-[10px] text-emerald-200/90 bg-emerald-500/10 rounded-lg px-2.5 py-1.5">
              Sets the default answering style (Coding, System Design, Behavioral, Quiz, etc.). General questions always still work.
            </p>
          {/if}

          <div class="flex items-center justify-between">
            <div>
              <div class="flex items-center gap-1.5 font-medium">
                <span>Preferred Coding Language</span>
                <button type="button" onclick={() => toggleInfo('codingLang')} class="text-slate-400 hover:text-emerald-300 cursor-pointer" title="What does this do?">
                  <Info class="w-3.5 h-3.5" />
                </button>
              </div>
              <div class="text-[11px] text-slate-400">{CODING_LANGUAGES.length} languages supported</div>
            </div>
            <DropdownMenu
              compact={false}
              align="right"
              value={draft.codingLanguage}
              options={CODING_LANGUAGES.map((l) => ({ id: l.id, label: l.label }))}
              onSelect={(id) => {
                const next = clonePlain(draft);
                next.codingLanguage = id;
                commit(next);
              }}
            />
          </div>
          {#if openInfoKey === 'codingLang'}
            <p class="text-[10px] text-emerald-200/90 bg-emerald-500/10 rounded-lg px-2.5 py-1.5">
              Used when writing code solutions unless the question specifically asks for another language.
            </p>
          {/if}

          <div class="space-y-1.5 pt-1">
            <div class="flex items-center justify-between">
              <div class="flex items-center gap-1.5">
                <div>
                  <div class="flex items-center gap-1.5 font-medium">
                    <span>Fast Local Screen Reader</span>
                    <button type="button" onclick={() => toggleInfo('ocrFast')} class="text-slate-400 hover:text-emerald-300 cursor-pointer" title="What does this do?">
                      <Info class="w-3.5 h-3.5" />
                    </button>
                  </div>
                  <div class="text-[11px] text-slate-400">Reads screen text on this PC before applying your image sharing policy</div>
                </div>
              </div>
              <input
                type="checkbox"
                aria-label="Fast Local Screen Reader"
                disabled={draft.imagePolicy === 'text_only'}
                checked={draft.imagePolicy === 'text_only' || draft.ocrPreferTextFastPath}
                onchange={(e) => {
                  const next = clonePlain(draft);
                  next.ocrPreferTextFastPath = e.currentTarget.checked;
                  commit(next);
                }}
                class="accent-emerald-400 cursor-pointer"
              />
            </div>
            {#if openInfoKey === 'ocrFast'}
              <p class="text-[10px] text-emerald-200/90 bg-emerald-500/10 rounded-lg px-2.5 py-1.5">
                Extract text on this PC first. The image sharing policy in AI Models always applies, even when OCR fails.
              </p>
            {/if}
          </div>

          <div class="space-y-1.5 pt-1">
            <div class="flex items-center justify-between">
              <div>
                <div class="flex items-center gap-1.5 font-medium">
                  <span>Auto-Watch Screen Changes</span>
                  <span class="rounded bg-amber-500/20 border border-amber-400/30 px-1.5 py-0.5 text-[9px] font-mono uppercase tracking-wider text-amber-200">
                    Experimental
                  </span>
                  <button type="button" onclick={() => toggleInfo('liveWatch')} class="text-slate-400 hover:text-emerald-300 cursor-pointer" title="How Auto-Watch actually works">
                    <Info class="w-3.5 h-3.5" />
                  </button>
                </div>
                <div class="text-[11px] text-slate-400">Polls screen pixel hashes and auto-solves on visible changes (use Snap/Snip for exact control)</div>
              </div>
              <input
                type="checkbox"
                aria-label="Auto-Watch Screen Changes"
                disabled={controls.paused}
                checked={draft.liveWatchEnabled}
                onchange={(e) => {
                  const next = clonePlain(draft);
                  next.liveWatchEnabled = e.currentTarget.checked;
                  commit(next);
                }}
                class="accent-emerald-400 cursor-pointer"
              />
            </div>
            {#if openInfoKey === 'liveWatch'}
              <p class="text-[10px] text-emerald-200/90 bg-emerald-500/10 rounded-lg px-2.5 py-1.5">
                Auto-Watch checks for changes every {draft.liveWatchIntervalMs / 1000} seconds. In Ask mode it skips images. Use Snap or Snip to review them manually.
              </p>
            {/if}
          </div>

          <div class="space-y-1.5 pt-1">
            <div class="flex items-center justify-between gap-4">
              <div>
                <div class="flex items-center gap-1.5 font-medium">
                  <span>Auto-Type Speed ({draft.typerWpm} WPM)</span>
                  <button type="button" onclick={() => toggleInfo('typerWpm')} class="text-slate-400 hover:text-emerald-300 cursor-pointer" title="What does this do?">
                    <Info class="w-3.5 h-3.5" />
                  </button>
                </div>
                <div class="text-[11px] text-slate-400">How fast Play/Pause types code into your editor</div>
              </div>
              <input
                type="range"
                aria-label="Auto-Type Speed"
                min="40"
                max="180"
                step="4"
                value={draft.typerWpm}
                oninput={(e) => {
                  draft.typerWpm = Number(e.currentTarget.value);
                }}
                onchange={(e) => {
                  const next = clonePlain(draft);
                  next.typerWpm = Number(e.currentTarget.value);
                  commit(next);
                }}
                class="w-36 accent-emerald-400"
              />
            </div>
            {#if openInfoKey === 'typerWpm'}
              <p class="text-[10px] text-emerald-200/90 bg-emerald-500/10 rounded-lg px-2.5 py-1.5">
                Controls typing speed when you click the Keyboard/Type button. Slower speeds look more natural in live editors.
              </p>
            {/if}
          </div>

          <div class="space-y-1.5 pt-1">
            <div class="flex items-center justify-between gap-4">
              <div>
                <div class="flex items-center gap-1.5 font-medium">
                  <span>Auto-Type Countdown ({draft.typerDelaySecs === 0 ? 'Instant' : `${draft.typerDelaySecs}s`})</span>
                  <button type="button" onclick={() => toggleInfo('typerDelay')} class="text-slate-400 hover:text-emerald-300 cursor-pointer" title="What does this do?">
                    <Info class="w-3.5 h-3.5" />
                  </button>
                </div>
                <div class="text-[11px] text-slate-400">Live countdown before typing starts so you can click your editor</div>
              </div>
              <input
                type="range"
                aria-label="Auto-Type Countdown"
                min="0"
                max="15"
                step="1"
                value={draft.typerDelaySecs}
                oninput={(e) => {
                  draft.typerDelaySecs = Number(e.currentTarget.value);
                }}
                onchange={(e) => {
                  const next = clonePlain(draft);
                  next.typerDelaySecs = Number(e.currentTarget.value);
                  commit(next);
                }}
                class="w-36 accent-emerald-400"
              />
            </div>
            {#if openInfoKey === 'typerDelay'}
              <p class="text-[10px] text-emerald-200/90 bg-emerald-500/10 rounded-lg px-2.5 py-1.5">
                Shows a live countdown in the Answer Deck after clicking Type (default 5 seconds). Set to 0s to begin typing immediately.
              </p>
            {/if}
          </div>

          <div class="space-y-1.5 pt-1">
            <div class="flex items-center justify-between">
              <div>
                <div class="flex items-center gap-1.5 font-medium">
                  <span>Match Code Editor Auto-Indent</span>
                  <button type="button" onclick={() => toggleInfo('trimIndent')} class="text-slate-400 hover:text-emerald-300 cursor-pointer" title="What does this do?">
                    <Info class="w-3.5 h-3.5" />
                  </button>
                </div>
                <div class="text-[11px] text-slate-400">Prevents double spaces when auto-typing into IDEs</div>
              </div>
              <input
                type="checkbox"
                aria-label="Match Code Editor Auto-Indent"
                checked={draft.typerTrimIndent}
                onchange={(e) => {
                  const next = clonePlain(draft);
                  next.typerTrimIndent = e.currentTarget.checked;
                  commit(next);
                }}
                class="accent-emerald-400 cursor-pointer"
              />
            </div>
            {#if openInfoKey === 'trimIndent'}
              <p class="text-[10px] text-emerald-200/90 bg-emerald-500/10 rounded-lg px-2.5 py-1.5">
                VS Code, LeetCode, and online editors auto-indent after Enter. When ON, {brand.name} clears the editor's guessed indent on each newline and types the snippet's exact spaces so Python dedents and brace languages stay aligned.
              </p>
            {/if}
          </div>

          <div class="space-y-1.5 pt-1">
            <div class="flex items-center justify-between">
              <div>
                <div class="flex items-center gap-1.5 font-medium">
                  <span>Tap-to-Type Mode</span>
                  <span class="rounded bg-amber-500/20 border border-amber-400/30 px-1.5 py-0.5 text-[9px] font-mono uppercase tracking-wider text-amber-200">
                    Experimental
                  </span>
                  <button type="button" onclick={() => toggleInfo('tapType')} class="text-slate-400 hover:text-emerald-300 cursor-pointer" title="How Tap-to-Type actually works">
                    <Info class="w-3.5 h-3.5" />
                  </button>
                </div>
                <div class="text-[11px] text-slate-400">Adds a Tap checkbox to code snippets so any key you type outputs the next snippet character</div>
              </div>
              <input
                type="checkbox"
                aria-label="Tap-to-Type Mode"
                checked={draft.typerTapEnabled}
                onchange={(e) => {
                  const next = clonePlain(draft);
                  next.typerTapEnabled = e.currentTarget.checked;
                  commit(next);
                }}
                class="accent-emerald-400 cursor-pointer"
              />
            </div>
            {#if openInfoKey === 'tapType'}
              <p class="text-[10px] text-emerald-200/90 bg-emerald-500/10 rounded-lg px-2.5 py-1.5">
                How it works: when enabled and ticked on a snippet in the Code Sidebar, Windows installs a temporary low-level keyboard hook that intercepts printable letters, numbers, and Space (ignoring Ctrl/Alt/Win shortcuts) and types one character of the selected snippet per tap at your exact hand pace, pausing whenever you stop. Press Esc or untick the snippet box to stop anytime.
              </p>
            {/if}
          </div>
        </div>
