<script lang="ts">
  import { Info } from 'lucide-svelte';
  import DropdownMenu from '../DropdownMenu.svelte';
  import OfflineVoiceModels from '../OfflineVoiceModels.svelte';
  import { clonePlain } from '../../lib/clone';
  import { selectVoiceModel } from '../../lib/voiceModels';
  import type { Controls } from '../../lib/controls';
  import type {
    AppSettings,
    ModelDownloadProgress,
    WhisperModelId,
    WhisperModelSpec,
  } from '../../lib/types';

  interface Props {
    draft: AppSettings;
    settings: AppSettings;
    controls: Controls;
    openInfoKey: string | null;
    toggleInfo: (key: string) => void;
    apiKeysConfigured: Record<string, boolean>;
    keyInputs: Record<string, string>;
    saveKeyInput: (provider: string, label: string) => Promise<void>;
    whisperModels: WhisperModelSpec[];
    downloadProgress: ModelDownloadProgress | null;
    onBenchmark?: (id: WhisperModelId) => Promise<import('../../lib/types').BenchmarkResult>;
    onDownloadWhisper: (modelId: WhisperModelId) => void;
    onPauseDownload?: () => void;
    onResumeDownload?: () => void;
    onCancelDownload?: () => void;
    commit: (next: AppSettings) => void;
  }

  let {
    draft,
    settings,
    controls,
    openInfoKey,
    toggleInfo,
    apiKeysConfigured,
    keyInputs,
    saveKeyInput,
    whisperModels,
    downloadProgress,
    onBenchmark,
    onDownloadWhisper,
    onPauseDownload,
    onResumeDownload,
    onCancelDownload,
    commit,
  }: Props = $props();
</script>

        <div class="space-y-3 rounded-xl border border-white/10 bg-white/[0.03] p-3.5">
          <div class="space-y-1.5">
            <div class="flex items-center justify-between">
              <div>
                <div class="flex items-center gap-1.5 font-medium">
                  <span>Voice Recognition Engine</span>
                  <button type="button" onclick={() => toggleInfo('sttEngine')} class="text-slate-400 hover:text-emerald-300 cursor-pointer" title="What does this do?">
                    <Info class="w-3.5 h-3.5" />
                  </button>
                </div>
                <div class="text-[11px] text-slate-400">Free offline transcription or cloud API</div>
              </div>
              {#if draft.localOnly}
                <span class="rounded-lg bg-emerald-400/10 text-emerald-200 px-3 py-2">Offline Voice · Local only</span>
              {:else}
              <DropdownMenu
                compact={false}
                align="right"
                value={draft.sttEngine}
                options={[
                  { id: 'local_whisper', label: 'Offline Voice (No API Key)' },
                  { id: 'groq_whisper', label: 'Groq Cloud Voice' },
                  { id: 'deepgram', label: 'Deepgram Nova-3' },
                  { id: 'azure_rest', label: 'Azure Speech' },
                  { id: 'gemini_live', label: 'Gemini Live (Real-Time)' },
                ]}
                onSelect={(id) => {
                  const next = clonePlain(draft);
                  next.sttEngine = id as AppSettings['sttEngine'];
                  commit(next);
                }}
              />
              {/if}
            </div>
            {#if openInfoKey === 'sttEngine'}
              <p class="text-[10px] text-emerald-200/90 bg-emerald-500/10 rounded-lg px-2.5 py-1.5">
                Choose Offline Voice to convert speech to text privately on your PC with zero API cost, or pick a cloud service if you already have a key. Gemini Live streams your audio to Google while you listen, so captions appear as people speak. It uses the Gemini key from the AI Models tab.
              </p>
            {/if}
          </div>

          <div class="space-y-1.5">
            <div class="flex items-center justify-between">
              <div>
                <div class="flex items-center gap-1.5 font-medium">
                  <span>Sound Input Source</span>
                  <button type="button" onclick={() => toggleInfo('audioSource')} class="text-slate-400 hover:text-emerald-300 cursor-pointer" title="What does this do?">
                    <Info class="w-3.5 h-3.5" />
                  </button>
                </div>
                <div class="text-[11px] text-slate-400">Listen to your mic, computer audio, or both</div>
              </div>
              <DropdownMenu
                compact={false}
                align="right"
                value={draft.audioSourceMode}
                options={[
                  { id: 'dual', label: 'Both (You + Speaker Audio)' },
                  { id: 'loopback', label: 'Computer Speaker Only' },
                  { id: 'mic', label: 'Your Microphone Only' },
                ]}
                onSelect={(id) => {
                  const next = clonePlain(draft);
                  next.audioSourceMode = id as AppSettings['audioSourceMode'];
                  commit(next);
                }}
              />
            </div>
            {#if openInfoKey === 'audioSource'}
              <p class="text-[10px] text-emerald-200/90 bg-emerald-500/10 rounded-lg px-2.5 py-1.5">
                Pick "Both" for live calls/interviews, "Computer Speaker Only" to capture video/meeting audio, or "Microphone Only" for voice chat.
              </p>
            {/if}
          </div>

          <div class="space-y-1.5">
            <div class="flex items-center justify-between gap-4">
              <div>
                <div class="flex items-center gap-1.5 font-medium">
                  <span>Live Captions</span>
                  <button type="button" onclick={() => toggleInfo('liveCaptions')} class="text-slate-400 hover:text-emerald-300 cursor-pointer" title="What does this do?">
                    <Info class="w-3.5 h-3.5" />
                  </button>
                </div>
                <div class="text-[11px] text-slate-400">Show words as you speak. Whisper uses more CPU with captions on.</div>
              </div>
              <input
                type="checkbox"
                aria-label="Live Captions"
                checked={draft.liveCaptions}
                onchange={(e) => {
                  const next = clonePlain(draft);
                  next.liveCaptions = e.currentTarget.checked;
                  commit(next);
                }}
                class="accent-emerald-400 cursor-pointer"
              />
            </div>
            {#if openInfoKey === 'liveCaptions'}
              <p class="text-[10px] text-emerald-200/90 bg-emerald-500/10 rounded-lg px-2.5 py-1.5">
                Live captions update as you speak. Nemotron processes only new audio, while Whisper transcribes the sentence again at each update. Turning captions off reduces the work for Whisper. Gemini Live still streams audio when captions are hidden. Changes apply the next time you start listening.
              </p>
            {/if}
          </div>

          <div class="space-y-1.5">
            <div class="flex items-center justify-between gap-4">
              <div>
                <div class="flex items-center gap-1.5 font-medium">
                  <span>Auto-send after speech</span>
                  <button type="button" onclick={() => toggleInfo('voiceAutoSend')} class="text-slate-400 hover:text-emerald-300 cursor-pointer" title="What does this do?">
                    <Info class="w-3.5 h-3.5" />
                  </button>
                </div>
                <div class="text-[11px] text-slate-400">Send finished speech to AI and stream the reply without clicking Answer or pressing Enter</div>
              </div>
              <input
                type="checkbox"
                aria-label="Auto-send after speech"
                checked={draft.voiceAutoSend ?? true}
                onchange={(e) => {
                  const next = clonePlain(draft);
                  next.voiceAutoSend = e.currentTarget.checked;
                  commit(next);
                }}
                class="accent-emerald-400 cursor-pointer"
              />
            </div>
            {#if openInfoKey === 'voiceAutoSend'}
              <p class="text-[10px] text-emerald-200/90 bg-emerald-500/10 rounded-lg px-2.5 py-1.5">
                On by default. While listening is on, each finished speech turn is sent automatically after the silence interval above, and its answer opens in the Answer window. The backend sends one prompt per batch, merges simultaneous microphone and speaker turns, and answers in order. Pause, Panic Wipe, Local only and AI provider readiness rules still apply. Takes effect immediately without restarting the microphone.
              </p>
            {/if}
          </div>

          <div class="space-y-1.5">
            <div class="flex items-center justify-between gap-4">
              <div>
                <div class="flex items-center gap-1.5 font-medium">
                  <span>End of speech · {draft.vadSilenceMs} ms</span>
                  <button type="button" onclick={() => toggleInfo('vadSilence')} class="text-slate-400 hover:text-emerald-300 cursor-pointer" title="What does this do?">
                    <Info class="w-3.5 h-3.5" />
                  </button>
                </div>
                <div class="text-[11px] text-slate-400">How long to wait after someone stops talking</div>
              </div>
              <input
                type="range"
                aria-label="Silence before a final turn"
                min="400"
                max="5000"
                step="100"
                value={draft.vadSilenceMs}
                oninput={(e) => {
                  draft.vadSilenceMs = Number(e.currentTarget.value);
                }}
                onchange={(e) => {
                  const next = clonePlain(draft);
                  next.vadSilenceMs = Number(e.currentTarget.value);
                  commit(next);
                }}
                class="w-36 accent-emerald-400"
              />
            </div>
            <div class="flex flex-wrap items-center gap-2 text-[11px]">
              {#each [{label:'Conversation',ms:600},{label:'Dictation',ms:1800}] as preset}
                <button type="button" aria-pressed={draft.vadSilenceMs === preset.ms}
                  onclick={() => commit({ ...clonePlain(draft), vadSilenceMs: preset.ms })}
                  class="rounded-lg px-2.5 py-1.5 cursor-pointer {draft.vadSilenceMs === preset.ms ? 'text-orange-200 bg-orange-400/15' : 'text-slate-300 bg-white/5 hover:bg-white/10'}">
                  {preset.label} · {preset.ms} ms
                </button>
              {/each}
              <span class="text-slate-400">Use the slider for a custom pause.</span>
            </div>
            {#if openInfoKey === 'vadSilence'}
              <p class="text-[10px] text-emerald-200/90 bg-emerald-500/10 rounded-lg px-2.5 py-1.5">
                Higher values wait longer during natural breathing pauses so a question isn't split into two incomplete parts. Gemini Live also uses it to join short spoken pieces into one question.
              </p>
            {/if}
          </div>

          {#if !draft.localOnly && (draft.sttEngine === 'deepgram' || draft.sttEngine === 'azure_rest')}
            <div class="pt-2 border-t border-white/10 space-y-2">
              <div class="flex items-center justify-between text-[11px]">
                <span class="font-medium">Cloud Speech API Key ({draft.sttEngine === 'deepgram' ? 'Deepgram' : 'Azure Speech'})</span>
                {#if draft.sttEngine === 'deepgram'}
                  {#if apiKeysConfigured.deepgram}
                    <span class="text-[10px] font-mono text-emerald-300">Key Stored</span>
                  {/if}
                {:else}
                  <span class="text-[10px] font-mono {apiKeysConfigured.azure_speech && apiKeysConfigured.azure_region ? 'text-emerald-300' : 'text-amber-300'}">
                    {apiKeysConfigured.azure_speech && apiKeysConfigured.azure_region
                      ? 'Key & Region Stored'
                      : apiKeysConfigured.azure_speech
                        ? 'Key Stored · Region Missing'
                        : apiKeysConfigured.azure_region
                          ? 'Region Stored · Key Missing'
                          : 'Key & Region Needed'}
                  </span>
                {/if}
              </div>
              {#if draft.sttEngine === 'deepgram'}
                <div class="flex items-center gap-1.5">
                  <input
                    type="password"
                    value={keyInputs.deepgram ?? ''}
                    oninput={(e) => (keyInputs.deepgram = e.currentTarget.value)}
                    placeholder="Paste Deepgram API Key"
                    aria-label="Deepgram API Key"
                    class="flex-1 rounded-lg border border-white/10 bg-black/35 px-2.5 py-1.5 text-[11px] font-mono text-slate-200 outline-none focus:border-emerald-400/50"
                  />
                  <button
                    type="button"
                    onclick={() => saveKeyInput('deepgram', 'Deepgram')}
                    class="rounded-lg bg-white/10 hover:bg-emerald-500/25 px-2.5 py-1.5 text-[11px] font-medium text-slate-200 cursor-pointer"
                  >
                    Save
                  </button>
                </div>
              {:else}
                <div class="grid grid-cols-1 sm:grid-cols-2 gap-1.5">
                  <div class="flex items-center gap-1.5">
                    <input
                      type="password"
                      value={keyInputs.azure_speech ?? ''}
                      oninput={(e) => (keyInputs.azure_speech = e.currentTarget.value)}
                      placeholder="Azure Speech Key"
                      aria-label="Azure Speech Key"
                      class="flex-1 rounded-lg border border-white/10 bg-black/35 px-2.5 py-1.5 text-[11px] font-mono text-slate-200 outline-none focus:border-emerald-400/50"
                    />
                    <button
                      type="button"
                      onclick={() => saveKeyInput('azure_speech', 'Azure Speech')}
                      class="rounded-lg bg-white/10 hover:bg-emerald-500/25 px-2.5 py-1.5 text-[11px] font-medium text-slate-200 cursor-pointer"
                    >
                      Save
                    </button>
                  </div>
                  <div class="flex items-center gap-1.5">
                    <input
                      type="text"
                      value={keyInputs.azure_region ?? ''}
                      oninput={(e) => (keyInputs.azure_region = e.currentTarget.value)}
                      placeholder="Region (e.g. eastus)"
                      aria-label="Azure Speech Region"
                      class="flex-1 rounded-lg border border-white/10 bg-black/35 px-2.5 py-1.5 text-[11px] font-mono text-slate-200 outline-none focus:border-emerald-400/50"
                    />
                    <button
                      type="button"
                      onclick={() => saveKeyInput('azure_region', 'Azure Region')}
                      class="rounded-lg bg-white/10 hover:bg-emerald-500/25 px-2.5 py-1.5 text-[11px] font-medium text-slate-200 cursor-pointer"
                    >
                      Save
                    </button>
                  </div>
                </div>
              {/if}
            </div>
          {/if}

          {#if !draft.localOnly && draft.sttEngine === 'gemini_live'}
            <div class="pt-2 border-t border-white/10 space-y-2">
              <div class="flex items-center justify-between text-[11px]">
                <span class="font-medium">Gemini Live Model</span>
                <span class="text-[10px] font-mono {apiKeysConfigured.gemini ? 'text-emerald-300' : 'text-amber-300'}">
                  {apiKeysConfigured.gemini ? 'Gemini Key Stored' : 'Gemini Key Needed (AI Models tab)'}
                </span>
              </div>
              <input
                type="text"
                aria-label="Gemini Live Model"
                value={draft.geminiLiveModel}
                onchange={(e) => {
                  const next = clonePlain(draft);
                  next.geminiLiveModel = e.currentTarget.value.trim();
                  commit(next);
                }}
                placeholder="gemini-3.5-transcribe-live"
                class="w-full rounded-lg border border-white/10 bg-black/35 px-2.5 py-1.5 text-[11px] font-mono text-slate-200 outline-none focus:border-emerald-400/50"
              />
              <p class="text-[10px] text-slate-400">
                Your mic and the speaker audio each get their own live session, so captions keep the right speaker. Sessions renew by themselves before Google's 10-minute limit.
              </p>
            </div>
          {/if}

          <div class="pt-2 border-t border-white/10 space-y-2">
            <div class="flex items-center gap-1.5 font-medium">
              <span>Offline Voice Models (No Key Needed)</span>
              <button type="button" onclick={() => toggleInfo('whisperModels')} class="text-slate-400 hover:text-emerald-300 cursor-pointer" title="What does this do?">
                <Info class="w-3.5 h-3.5" />
              </button>
            </div>
            {#if openInfoKey === 'whisperModels'}
              <p class="text-[10px] text-emerald-200/90 bg-emerald-500/10 rounded-lg px-2.5 py-1.5">
                Download once to transcribe speech on this PC. Select a model to switch to offline voice.
                Nemotron processes new audio as you speak. Whisper Base has the smallest download.
                Transcription speed and accuracy depend on your PC, language and audio.
              </p>
            {/if}
            <OfflineVoiceModels
              {onBenchmark}
              paused={controls.paused}
              localOnly={settings.localOnly}
              models={whisperModels}
              selected={draft.localOnly || draft.sttEngine === 'local_whisper' ? draft.whisperModel : undefined}
              {downloadProgress}
              onSelect={(id) => {
                const next = clonePlain(draft);
                selectVoiceModel(next, id);
                commit(next);
              }}
              {onDownloadWhisper}
              {onPauseDownload}
              {onResumeDownload}
              {onCancelDownload}
            />
          </div>
        </div>
