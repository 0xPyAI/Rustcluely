<script lang="ts">
  import { brand } from '../lib/brand.svelte';
  import { defaultControls, assigned, withKey, type Controls } from '../lib/controls';
  import logo from '../assets/app-logo.svg';
  import OfflineVoiceModels from '../components/OfflineVoiceModels.svelte';
  import { selectVoiceModel } from '../lib/voiceModels';
  import ProjectByline from '../components/ProjectByline.svelte';
  import { onDestroy, onMount, untrack } from 'svelte';
  import {
    ArrowRight,
    AudioLines,
    Check,
    Cpu,
    Download,
    ExternalLink,
    ScanText,
    GripHorizontal,
    MessagesSquare,
    KeyRound,
    Mic,
    Shield,
    Star,
  } from 'lucide-svelte';
  import { handleDragRegionMouseDown } from '../lib/drag';
  import { clonePlain } from '../lib/clone';
  import type {
    AppSettings, GitHubRepoStats, LlmProviderId, ModelDownloadProgress, StealthStatus,
    WhisperModelId, WhisperModelSpec,
  } from '../lib/types';

  interface Props {
    controls?: Controls;
    settings: AppSettings;
    whisperModels?: WhisperModelSpec[];
    downloadProgress?: ModelDownloadProgress | null;
    onBenchmark?: (id: WhisperModelId) => Promise<import('../lib/types').BenchmarkResult>;
    onDownloadWhisper?: (id: WhisperModelId) => void;
    onPauseDownload?: () => void;
    onResumeDownload?: () => void;
    onCancelDownload?: () => void;
    voiceShortcut?: string | null;
    notice?: string | null;
    stealth: StealthStatus;
    apiKeysConfigured?: Record<string, boolean>;
    githubStats?: GitHubRepoStats | null;
    resetTick?: number;
    skipLoader?: boolean;
    onSaveKey?: (provider: string, key: string) => void | Promise<void>;
    onVerifyKey?: (provider: LlmProviderId, key?: string) => Promise<string>;
    onOpenUrl?: (url: string) => void;
    onFinish: (next: AppSettings) => void;
  }

  let {
    controls = defaultControls,
    settings,
    whisperModels = [],
    downloadProgress = null,
    onBenchmark,
    onDownloadWhisper,
    onPauseDownload,
    onResumeDownload,
    onCancelDownload,
    voiceShortcut = 'Alt+R',
    notice = null,
    stealth,
    apiKeysConfigured = {},
    githubStats = null,
    resetTick = 0,
    skipLoader = false,
    onSaveKey,
    onVerifyKey,
    onOpenUrl,
    onFinish,
  }: Props = $props();

  let showLoader = $state(untrack(() => !skipLoader));
  let step = $state(1);
  let draft = $state<AppSettings>(untrack(() => clonePlain(settings)));
  // The onboarding can mount before the saved settings load. Until the user picks a provider
  // or a model here, the draft follows them, or Finish would save the defaults over them.
  let draftEdited = false;
  let requestedModel = $state<WhisperModelId>();
  let apiKeyDraft = $state('');
  let apiKeyInput = $state<HTMLInputElement | undefined>();
  let keySavedNotice = $state<string | null>(null);
  let verifyState = $state<{ ok: boolean; msg: string } | null>(null);
  let verifying = $state(false);
  let loaderDoneTimer: ReturnType<typeof setTimeout> | null = null;
  let handledResetTick = 0;

  const activeProvider = $derived(
    (draft.routes.find((r) => r.enabled)?.provider ?? 'gemini') as LlmProviderId
  );

  const stepsMeta = [
    { id: 1, label: 'Privacy' },
    { id: 2, label: 'Provider' },
    { id: 3, label: 'Voice' },
  ];

  function clearLoaderTimer() {
    if (loaderDoneTimer) clearTimeout(loaderDoneTimer);
    loaderDoneTimer = null;
  }

  function startLoaderSequence() {
    clearLoaderTimer();
    showLoader = !skipLoader;
    if (showLoader) loaderDoneTimer = setTimeout(skipIntroLoader, 950);
  }

  onMount(() => {
    startLoaderSequence();
  });

  onDestroy(() => {
    clearLoaderTimer();
  });

  $effect(() => {
    const latest = clonePlain(settings);
    if (!draftEdited) draft = latest;
  });

  $effect(() => {
    if (resetTick > handledResetTick) {
      handledResetTick = resetTick;
      step = 1;
      draft = clonePlain(settings);
      draftEdited = false;
      requestedModel = undefined;
      apiKeyDraft = '';
      keySavedNotice = null;
      verifyState = null;
      startLoaderSequence();
    }
  });

  function skipIntroLoader() {
    clearLoaderTimer();
    showLoader = false;
  }

  async function saveInlineKey() {
    const trimmed = apiKeyDraft.trim();
    if (!trimmed || !onSaveKey) return;
    const targetProvider = activeProvider;
    keySavedNotice = null;
    try {
      await onSaveKey(targetProvider, trimmed);
    } catch (err) {
      if (activeProvider === targetProvider) {
        verifyState = { ok: false, msg: err instanceof Error ? err.message : String(err) };
      }
      return;
    }
    if (activeProvider !== targetProvider || apiKeyDraft.trim() !== trimmed) return;
    apiKeyDraft = '';
    if (apiKeyInput) apiKeyInput.value = '';
    verifyState = null;
    keySavedNotice = `Saved ${activeProvider.toUpperCase()} key to Windows Credential Manager`;
    setTimeout(() => {
      keySavedNotice = null;
    }, 3000);
  }

  async function testInlineKey() {
    if (!onVerifyKey) return;
    const targetProvider = activeProvider;
    let typed: string | undefined = apiKeyDraft.trim() || undefined;
    verifying = true;
    verifyState = null;
    try {
      const msg = await onVerifyKey(targetProvider, typed);
      if (typed && onSaveKey) {
        await onSaveKey(targetProvider, typed);
        if (activeProvider === targetProvider && apiKeyDraft.trim() === typed) {
          apiKeyDraft = '';
          if (apiKeyInput) apiKeyInput.value = '';
        }
      }
      if (activeProvider === targetProvider) {
        verifyState = { ok: true, msg };
      }
    } catch (err) {
      if (activeProvider === targetProvider) {
        verifyState = { ok: false, msg: err instanceof Error ? err.message : String(err) };
      }
    } finally {
      typed = undefined;
      verifying = false;
    }
  }

  onMount(() => {
    const handleVisibilityChange = () => {
      if (document.visibilityState === 'hidden') {
        apiKeyDraft = '';
        if (apiKeyInput) apiKeyInput.value = '';
      }
    };
    document.addEventListener('visibilitychange', handleVisibilityChange);
    return () => document.removeEventListener('visibilitychange', handleVisibilityChange);
  });

  $effect(() => {
    if (settings.localOnly) {
      if (apiKeyDraft) apiKeyDraft = '';
      if (apiKeyInput?.value) apiKeyInput.value = '';
    }
  });

  // A failed or cancelled download must not replace a working speech engine.
  $effect(() => {
    if (!requestedModel || downloadProgress?.modelId !== requestedModel || !downloadProgress.done) return;
    if (downloadProgress.status === 'done') chooseModel(requestedModel);
    else requestedModel = undefined;
  });

  function chooseModel(id: WhisperModelId) {
    requestedModel = undefined;
    draftEdited = true;
    selectVoiceModel(draft, id, settings.whisperLanguage);
  }

  function finish() {
    // The download can continue in Preferences. Keep the working engine until it succeeds.
    requestedModel = undefined;
    draft.onboardingCompleted = true;
    onFinish(clonePlain(draft));
  }
</script>

<div class="w-full h-full p-2">
  <div
    class="hud-surface opaque-mode relative w-full h-full rounded-2xl overflow-hidden flex flex-col justify-between text-slate-100 border border-white/15 shadow-2xl"
    style="background: radial-gradient(ellipse 250px 185px at 0% 0%, #ed76271a, transparent), radial-gradient(ellipse 240px 168px at 100% 100%, #ffaf4110, transparent), #11141b;"
  >
    {#if showLoader}
      <div class="relative z-10 flex-1 flex flex-col justify-between p-6">
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div onmousedown={handleDragRegionMouseDown} class="flex items-center justify-between cursor-grab">
          <GripHorizontal class="size-4 text-slate-500" />
          <button type="button" onclick={skipIntroLoader} class="text-xs text-slate-400 hover:text-orange-300 cursor-pointer">
            Skip →
          </button>
        </div>
        <div class="flex flex-col items-center text-center gap-3">
          <img src={logo} alt="" draggable="false" class="size-20 shadow-xl shadow-orange-950/20" />
          <h1 class="text-3xl font-semibold tracking-tight text-white">{brand.name}</h1>
          <p class="text-sm text-slate-400">Code, screen text and voice in one workspace.</p>
        </div>
        <div class="flex justify-center"><ProjectByline {onOpenUrl} /></div>
      </div>
    {:else}
      <div class="relative z-10 flex-1 flex flex-col justify-between p-6 min-h-0 gap-3">
        <div class="space-y-4 overflow-y-auto hud-scroll">
        <!-- Top Bar & Interactive Stepper -->
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <div
            onmousedown={handleDragRegionMouseDown}
            class="flex items-center justify-between pb-3 border-b border-white/10 select-none cursor-grab active:cursor-grabbing gap-3"
          >
            <div class="flex items-center gap-2 pointer-events-none shrink-0">
              <GripHorizontal class="w-3.5 h-3.5 text-slate-500" />
              <img src={logo} alt="" draggable="false" class="size-8" />
              <div>
                <div class="text-sm font-semibold tracking-tight text-white leading-tight">{brand.name}</div>
                <div class="text-[9px] font-mono text-slate-400 leading-tight">Setup</div>
              </div>
            </div>

            <div class="flex items-center gap-1.5">
              {#each stepsMeta as item (item.id)}
                <button
                  type="button"
                  onclick={() => {
                    if (item.id < step) step = item.id;
                  }}
                  disabled={item.id >= step}
                  aria-current={step === item.id ? 'step' : undefined}
                  class="inline-flex items-center gap-1 rounded-full px-2.5 py-1 text-[10px] font-medium transition-colors enabled:cursor-pointer {step === item.id
                    ? 'bg-orange-500/20 text-orange-200 border border-orange-400/40'
                    : step > item.id
                      ? 'bg-white/10 text-orange-300 hover:bg-white/15'
                      : 'bg-white/[0.03] text-slate-500'}"
                >
                  {#if step > item.id}
                    <Check class="w-2.5 h-2.5" />
                  {:else}
                    <span class="font-mono">{item.id}</span>
                  {/if}
                  <span>{item.label}</span>
                </button>
              {/each}
            </div>
          </div>

          {#if step === 1}
            <div class="space-y-4">
              <div class="space-y-2">
                <div class="flex items-center justify-between">
                  <h1 class="text-[22px] font-semibold tracking-tight text-white">Welcome to {brand.name}</h1>
                  {#if githubStats}
                    <button
                      type="button"
                      onclick={() => onOpenUrl?.(githubStats.repoUrl)}
                      class="inline-flex items-center gap-1.5 text-[11px] text-slate-300 hover:text-orange-200 cursor-pointer"
                      title="Open {brand.name} on GitHub"
                    >
                      <Star class="size-3 text-amber-300" /> {githubStats.stars.toLocaleString()}
                      <Download class="size-3 ml-1" /> {githubStats.downloads.toLocaleString()}
                      <ExternalLink class="size-2.5" />
                    </button>
                  {/if}
                </div>
                <p class="text-[13px] text-slate-300 leading-relaxed">
                  Ask about a screenshot, a file or a conversation. Choose a local model to keep prompts on this PC, or connect a cloud provider.
                </p>
              </div>
              <div class="space-y-3.5">
                {#each [
                  { icon: ScanText, title: 'Read a region', detail: 'Select part of the screen. Windows OCR can extract the text locally.' },
                  { icon: AudioLines, title: 'Transcribe speech', detail: 'Start listening when you’re ready. Whisper and Nemotron run on this PC.' },
                  { icon: MessagesSquare, title: 'Keep the context', detail: 'Chats are stored on this PC. Your chosen provider receives recent turns with each question.' },
                ] as feature (feature.title)}
                  <div class="flex items-center gap-3">
                    <div class="flex size-9 shrink-0 items-center justify-center rounded-xl bg-orange-400/10">
                      <feature.icon class="size-[18px] text-orange-300" />
                    </div>
                    <div>
                      <h2 class="text-xs font-semibold text-slate-100">{feature.title}</h2>
                      <p class="mt-0.5 text-[11px] text-slate-400">{feature.detail}</p>
                    </div>
                  </div>
                {/each}
              </div>
              <div class="rounded-xl border border-white/10 bg-black/20 p-3 flex items-start gap-2.5" title={stealth.summary}>
                <Shield class="size-4 text-slate-300 shrink-0 mt-0.5" />
                <div>
                  <div class="text-xs font-medium text-slate-200">Screen capture filter is {stealth.captureExcluded ? 'on' : 'off'}</div>
                  <p class="text-[11px] text-slate-400 mt-1">Capture support varies by app. Preview your screen share before sharing sensitive content.</p>
                </div>
              </div>
            </div>
          {:else if step === 2}
            <div class="space-y-2.5">
              <div class="flex items-start justify-between gap-3">
                <div>
                  <h1 class="text-lg font-semibold text-white">Choose an AI provider</h1>
                  <p class="text-xs text-slate-400 mt-0.5">
                    All seven providers are available in {withKey(controls, "settings", "Preferences")}.
                  </p>
                </div>
                <div class="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-orange-500/15 border border-orange-400/30">
                  <Cpu class="w-4 h-4 text-orange-300" />
                </div>
              </div>

              <div class="grid grid-cols-2 gap-2">
                {#each [
                  { id: 'gemini', title: 'Google Gemini', sub: 'Text and image prompts' },
                  { id: 'groq', title: 'Groq', sub: 'Chat and cloud transcription' },
                  { id: 'openrouter', title: 'OpenRouter', sub: 'Multiple models with one key' },
                  { id: 'ollama', title: 'Local Ollama', sub: 'Use a model on this PC' },
                ] as item (item.id)}
                  <button
                    type="button"
                    onclick={() => {
                      draftEdited = true;
                      draft.routes = draft.routes.map((r) => ({
                        ...r,
                        enabled: r.provider === item.id,
                      }));
                      apiKeyDraft = '';
                      keySavedNotice = null;
                      verifyState = null;
                    }}
                    class="rounded-xl border p-3 text-left text-xs transition-all cursor-pointer {draft.routes.find((r) => r.provider === item.id)?.enabled
                      ? 'border-orange-400/55 bg-orange-500/15 text-orange-100 shadow-sm shadow-orange-950/40'
                      : 'border-white/10 bg-white/[0.03] text-slate-300 hover:bg-white/[0.07]'}"
                  >
                    <div class="flex items-center justify-between gap-2">
                      <span class="font-semibold">{item.title}</span>
                      {#if apiKeysConfigured[item.id]}
                        <span class="inline-flex items-center gap-0.5 rounded-full bg-orange-500/20 px-1.5 py-0.5 text-[9px] font-mono text-orange-200">
                          <Check class="w-2.5 h-2.5" /> Saved
                        </span>
                      {/if}
                    </div>
                    <div class="text-[10px] text-slate-400 mt-1">{item.sub}</div>
                  </button>
                {/each}
              </div>

              {#if activeProvider === 'ollama'}
                <div class="rounded-xl border border-white/10 bg-black/30 px-3.5 py-3 text-[11px] text-slate-300">
                  Start Ollama and load <span class="font-mono text-orange-300">{draft.routes.find((r) => r.provider === 'ollama')?.model}</span>.
                  {brand.name} connects to <span class="font-mono text-orange-300 break-all">{draft.routes.find((r) => r.provider === 'ollama')?.baseUrl || 'http://127.0.0.1:11434'}</span>.
                </div>
              {:else}
                <div class="rounded-xl border border-white/10 bg-black/30 p-3.5 space-y-2">
                  <div class="flex items-center justify-between text-[11px]">
                    <span class="inline-flex items-center gap-1.5 font-medium text-slate-200 capitalize">
                      <KeyRound class="w-3.5 h-3.5 text-orange-300" />
                      {activeProvider} API Key
                    </span>
                    {#if apiKeysConfigured[activeProvider]}
                      <span class="text-[10px] font-mono text-orange-300">Key Stored Securely</span>
                    {/if}
                  </div>
                  <div class="flex items-center gap-1.5">
                    <input
                      type="password"
                      bind:this={apiKeyInput}
                      bind:value={apiKeyDraft}
                      disabled={settings.localOnly}
                      onkeydown={(e) => {
                        if (e.key === 'Enter') saveInlineKey();
                      }}
                      placeholder={apiKeysConfigured[activeProvider] ? '•••••••••••• (enter new to replace)' : `Paste ${activeProvider} API key...`}
                      class="flex-1 rounded-lg border border-white/10 bg-black/50 px-2.5 py-1.5 text-[11px] font-mono text-slate-100 outline-none focus:border-orange-400/50 select-text"
                    />
                    <button
                      type="button"
                      disabled={settings.localOnly || !apiKeyDraft.trim()}
                      onclick={saveInlineKey}
                      class="rounded-lg bg-orange-500/25 hover:bg-orange-500/35 disabled:opacity-40 px-3 py-1.5 text-[11px] font-medium text-orange-100 cursor-pointer"
                    >
                      Save Key
                    </button>
                    {#if onVerifyKey}
                      <button
                        type="button"
                        disabled={verifying || (!apiKeyDraft.trim() && !apiKeysConfigured[activeProvider])}
                        onclick={() => void testInlineKey()}
                        class="rounded-lg bg-white/10 hover:bg-white/15 disabled:opacity-40 px-2.5 py-1.5 text-[11px] text-slate-200 cursor-pointer"
                      >
                        {verifying ? '...' : 'Test'}
                      </button>
                    {/if}
                  </div>
                  <p class="text-[10px] text-slate-400">
                    {#if activeProvider === 'gemini'}
                      Stored locally in Windows Credential Manager · Starts with <span class="font-mono text-slate-300">AIza...</span>
                    {:else if activeProvider === 'groq'}
                      Stored locally in Windows Credential Manager · Starts with <span class="font-mono text-slate-300">gsk_...</span>
                    {:else if activeProvider === 'openrouter'}
                      Stored locally in Windows Credential Manager · Starts with <span class="font-mono text-slate-300">sk-or-...</span>
                    {:else}
                      Stored locally in Windows Credential Manager · Optional URL & extra options in Settings
                    {/if}
                  </p>
                  {#if keySavedNotice}
                    <div class="text-[10px] text-orange-300">{keySavedNotice}</div>
                  {/if}
                  {#if verifyState}
                    <div class="text-[10px] {verifyState.ok ? 'text-orange-300' : 'text-rose-300'}">
                      {verifyState.msg}
                    </div>
                  {/if}
                </div>
              {/if}
            </div>
          {:else}
            <div class="space-y-2.5">
              <div class="flex items-start justify-between gap-3">
                <div>
                  <h1 class="text-lg font-semibold text-white">Choose an offline voice model</h1>
                  <p class="text-xs text-slate-400 mt-0.5">
                    {#if downloadProgress && !downloadProgress.done}
                      Wait for Ready, or launch now and select this model later in Preferences.
                    {:else}
                      Download to select a model, or skip voice and set it up later in Preferences.
                    {/if}
                  </p>
                </div>
                <div class="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-orange-500/15 border border-orange-400/30">
                  <Mic class="w-4 h-4 text-orange-300" />
                </div>
              </div>

              <OfflineVoiceModels
              {onBenchmark}
              paused={controls.paused}
              localOnly={settings.localOnly}
                compact
                models={whisperModels}
                selected={requestedModel ?? (draft.sttEngine === 'local_whisper' ? draft.whisperModel : undefined)}
                {downloadProgress}
                onSelect={(id) => {
                  if (whisperModels.some((model) => model.id === id && model.installed)) chooseModel(id);
                  else requestedModel = id;
                }}
                onDownloadWhisper={(id) => {
                  requestedModel = id;
                  onDownloadWhisper?.(id);
                }}
                {onPauseDownload}
                {onResumeDownload}
                {onCancelDownload}
              />

              {#if !downloadProgress || downloadProgress.status === 'done'}
                <div class="rounded-xl border border-white/10 bg-black/30 p-3 grid grid-cols-2 gap-x-4 gap-y-1.5 text-[10px]">
                  <div class="flex items-center justify-between">
                    <span class="text-slate-400">Whole Screen</span>
                    <kbd class="font-mono px-1.5 py-0.5 rounded bg-white/10 text-orange-200">{assigned(controls,'snap') || 'Snap button'}</kbd>
                  </div>
                  <div class="flex items-center justify-between">
                    <span class="text-slate-400">Select Area</span>
                    <kbd class="font-mono px-1.5 py-0.5 rounded bg-white/10 text-orange-200">{assigned(controls,'snip') || 'Snip button'}</kbd>
                  </div>
                  <div class="flex items-center justify-between">
                    <span class="text-slate-400">Toggle voice</span>
                    <kbd class="font-mono px-1.5 py-0.5 rounded bg-white/10 text-orange-200">{voiceShortcut ?? 'Mic button'}</kbd>
                  </div>
                  <div class="flex items-center justify-between">
                    <span class="text-slate-400">Settings</span>
                    <kbd class="font-mono px-1.5 py-0.5 rounded bg-white/10 text-slate-200">{assigned(controls,'settings') || 'Settings button'}</kbd>
                  </div>
                </div>
              {/if}
            </div>
          {/if}
        </div>

        {#if notice}
          <p role="alert" class="text-[11px] text-orange-200 break-words">{notice}</p>
        {/if}
        <!-- Bottom Nav & Links -->
        <div class="flex items-center justify-between pt-3.5 border-t border-white/10 shrink-0">
          <div class="flex items-center gap-3">
            {#if step > 1}
              <button
                type="button"
                onclick={() => (step = Math.max(1, step - 1))}
                class="rounded-lg py-1.5 text-xs text-slate-300 hover:text-white cursor-pointer"
              >
                Back
              </button>
            {:else}
              <ProjectByline {onOpenUrl} />
            {/if}
          </div>

          {#if step < 3}
            <button
              type="button"
              onclick={() => (step += 1)}
              class="inline-flex items-center gap-1.5 rounded-xl bg-orange-300 hover:bg-orange-200 px-4 py-2 text-xs font-semibold text-slate-950 transition-colors cursor-pointer"
            >
              Continue <ArrowRight class="w-3.5 h-3.5" />
            </button>
          {:else}
            <button
              type="button"
              onclick={finish}
              class="inline-flex items-center gap-1.5 rounded-xl bg-orange-300 hover:bg-orange-200 px-4 py-2 text-xs font-semibold text-slate-950 transition-colors cursor-pointer"
            >
              Launch {brand.name} <ArrowRight class="w-3.5 h-3.5" />
            </button>
          {/if}
        </div>
      </div>
    {/if}
  </div>
</div>
