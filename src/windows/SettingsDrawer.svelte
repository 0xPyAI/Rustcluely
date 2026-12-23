<script lang="ts">
  import { brand } from '../lib/brand.svelte';
  import { defaultControls, type Controls } from '../lib/controls';
  import PauseControl from '../components/PauseControl.svelte';
  import ProjectByline from '../components/ProjectByline.svelte';
  import logo from '../assets/app-logo.svg';
  import AboutTab from '../components/settings/AboutTab.svelte';
  import LogsTab from '../components/settings/LogsTab.svelte';
  import ModelsTab from '../components/settings/ModelsTab.svelte';
  import ProfileEditor from '../components/settings/ProfileEditor.svelte';
  import SkillsTab from '../components/settings/SkillsTab.svelte';
  import StealthTab from '../components/settings/StealthTab.svelte';
  import VoiceTab from '../components/settings/VoiceTab.svelte';
  import { onDestroy, onMount, untrack } from 'svelte';
  import {
    BookOpen,
    Cpu,
    Download,
    Keyboard,
    Mic,
    Power,
    RefreshCw,
    RotateCcw,
    ShieldCheck,
    Sparkles,
    Star,
    X,
  } from 'lucide-svelte';
  import { version as packageVersion } from '../../package.json';
  import { clonePlain } from '../lib/clone';
  import { handleDragRegionMouseDown } from '../lib/drag';
  import { PROVIDER_PRESETS } from '../lib/catalog';
  import type {
    AppSettings,
    AppUpdateState,
    CandidateProfile,
    CustomAdvanced,
    GitHubRepoStats,
    LlmProviderId,
    LogEntry,
    ModelDownloadProgress,
    ProviderRoute,
    RouteTestReport,
    StealthStatus,
    WhisperModelId,
    WhisperModelSpec,
  } from '../lib/types';

  interface Props {
    controls?: Controls;
    settings: AppSettings;
    voiceShortcut?: string | null;
    stealth: StealthStatus;
    apiKeysConfigured: Record<string, boolean>;
    whisperModels: WhisperModelSpec[];
    downloadProgress: ModelDownloadProgress | null;
    profile: CandidateProfile;
    githubStats?: GitHubRepoStats | null;
    updateState?: AppUpdateState | null;
    requestedTab?: { tab: 'about'; tick: number } | null;
    logs?: LogEntry[];
    profileReady?: boolean;
    dropFeedback?: string | null;
    onSave: (next: AppSettings) => void;
    onRemoveKey?: (id: string) => Promise<void>;
    onSaveKey: (provider: string, key: string) => void | Promise<void>;
    /** `advanced` is passed only for the Custom route: its Advanced values as the form shows them. */
    onVerifyKey?: (
      provider: LlmProviderId,
      key?: string,
      baseUrl?: string,
      advanced?: CustomAdvanced
    ) => Promise<string>;
    onBenchmark?: (id: WhisperModelId) => Promise<import('../lib/types').BenchmarkResult>;
    onDownloadWhisper: (modelId: WhisperModelId) => void;
    onPauseDownload?: () => void;
    onResumeDownload?: () => void;
    onCancelDownload?: () => void;
    onCheckForUpdate?: () => void;
    onInstallUpdate?: () => void;
    onCancelUpdate?: () => void;
    /** Model ids that the provider lists; throws with the reason on failure. */
    onListModels?: (
      provider: LlmProviderId,
      key?: string,
      baseUrl?: string,
      advanced?: CustomAdvanced
    ) => Promise<string[]>;
    onRefreshLogs?: () => void;
    onClearLogs?: () => void;
    onCopyText?: (text: string) => void;
    onOpenUrl?: (url: string) => void;
    /** Sends one short prompt through a route; throws with the reason on failure. */
    onTestRoute?: (route: ProviderRoute, key?: string) => Promise<RouteTestReport>;
    onSaveProfile: (profile: CandidateProfile) => void | Promise<void>;
    onResetDefaults?: () => void;
    onRestartOnboarding?: () => void;
    onClose: () => void;
    onQuit: () => void;
  }

  let {
    controls = defaultControls,
    settings,
    voiceShortcut = 'Alt+R',
    stealth,
    apiKeysConfigured,
    whisperModels,
    downloadProgress,
    profile,
    githubStats = null,
    updateState = null,
    requestedTab = null,
    logs = [],
    profileReady = true,
    dropFeedback = null,
    onSave,
    onRemoveKey,
    onSaveKey,
    onVerifyKey,
    onBenchmark,
    onDownloadWhisper,
    onPauseDownload,
    onResumeDownload,
    onCancelDownload,
    onCheckForUpdate,
    onInstallUpdate,
    onCancelUpdate,
    onListModels,
    onRefreshLogs,
    onClearLogs,
    onCopyText,
    onOpenUrl,
    onTestRoute,
    onSaveProfile,
    onResetDefaults,
    onRestartOnboarding,
    onClose,
    onQuit,
  }: Props = $props();

  let settingsBody: HTMLDivElement;
  let activeTab = $state<'models' | 'voice' | 'skills' | 'stealth' | 'logs' | 'about'>('models');
  let openInfoKey = $state<string | null>(null);
  let resetBanner = $state<string | null>(null);
  let draft = $state<AppSettings>(untrack(() => clonePlain(settings)));

  function handleResetDefaults() {
    onResetDefaults?.();
    resetBanner = 'All settings restored to factory defaults (API keys kept safe).';
    setTimeout(() => {
      resetBanner = null;
    }, 3500);
  }

  function toggleInfo(key: string) {
    openInfoKey = openInfoKey === key ? null : key;
  }

  let keyInputs = $state<Record<string, string>>({});
  let keyStatus = $state<string | null>(null);
  let keyStatusError = $state(false);
  let keyStatusTimer: ReturnType<typeof setTimeout> | null = null;
  let lastSettingsJson = '';
  let lastTabTick = 0;

  function clearKeyStatusTimer() {
    if (keyStatusTimer !== null) {
      clearTimeout(keyStatusTimer);
      keyStatusTimer = null;
    }
  }

  function setKeyStatus(message: string | null, error = false, autoClearMs?: number) {
    clearKeyStatusTimer();
    keyStatusError = error;
    keyStatus = message;
    if (message !== null && autoClearMs !== undefined && autoClearMs > 0) {
      const expected = message;
      keyStatusTimer = setTimeout(() => {
        keyStatusTimer = null;
        if (keyStatus === expected) keyStatus = null;
      }, autoClearMs);
    }
  }

  $effect(() => {
    if (requestedTab && requestedTab.tick !== lastTabTick) {
      lastTabTick = requestedTab.tick;
      activeTab = requestedTab.tab;
    }
  });

  function normalizeRoutes(routes: AppSettings['routes']): AppSettings['routes'] {
    const out = clonePlain(routes);
    for (const preset of PROVIDER_PRESETS) {
      if (!out.some((r) => r.provider === preset.id)) {
        out.push({
          provider: preset.id,
          model: preset.defaultModel,
          baseUrl: preset.defaultBaseUrl,
          enabled: false,
        });
      }
    }
    return out;
  }

  $effect(() => {
    const incoming = JSON.stringify(settings);
    if (incoming !== lastSettingsJson) {
      lastSettingsJson = incoming;
      const cloned = clonePlain(settings);
      cloned.routes = normalizeRoutes(cloned.routes);
      draft = cloned;
    }
  });

  async function saveKeyInput(provider: string, label: string) {
    let raw = (keyInputs[provider] ?? '').trim();
    if (!raw) {
      setKeyStatus(`Enter a valid ${label} key before clicking Save`, true);
      return;
    }
    try {
      await onSaveKey(provider, raw);
    } catch (err) {
      setKeyStatus(err instanceof Error ? err.message : String(err), true);
      return;
    }
    const savedRaw = raw;
    if (keyInputs[provider]?.trim() === savedRaw) {
      for (const key of Object.keys(keyInputs)) {
        if ((keyInputs[key] ?? '').trim() === savedRaw) keyInputs[key] = '';
      }
    }
    raw = '';
    setKeyStatus(`Saved ${label} key in Windows Credential Manager`, false, 3200);
  }

  function clearKeyInputs() {
    keyInputs = {};
  }

  function handleClose() {
    clearKeyStatusTimer();
    clearKeyInputs();
    onClose();
  }

  onDestroy(() => {
    clearKeyStatusTimer();
  });

  onMount(() => {
    const handleVisibilityChange = () => {
      if (document.visibilityState === 'hidden') clearKeyInputs();
    };
    document.addEventListener('visibilitychange', handleVisibilityChange);
    return () => document.removeEventListener('visibilitychange', handleVisibilityChange);
  });

  $effect(() => {
    if (draft.localOnly && Object.keys(keyInputs).length > 0) clearKeyInputs();
  });

  function commit(next: AppSettings) {
    draft = next;
    lastSettingsJson = JSON.stringify(next);
    onSave(clonePlain(next));
  }
</script>
<svelte:window
  onkeydown={(e) => {
    if (e.defaultPrevented || e.repeat || e.isComposing) return;
    if (e.key === 'Escape') {
      e.preventDefault();
      handleClose();
    }
  }}
/>

<div class="w-full h-full p-2">
  <div
    class="hud-surface w-full h-full rounded-2xl flex flex-col overflow-hidden text-slate-100 {draft.stealth.opaqueMode ? 'opaque-mode' : ''}"
  >
    <!-- Header -->
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div
      onmousedown={handleDragRegionMouseDown}
      class="px-4 py-3 border-b border-white/10 bg-white/[0.03] flex items-center justify-between select-none cursor-grab active:cursor-grabbing shrink-0"
    >
      <div class="flex items-center gap-2 min-w-0">
        <img src={logo} alt={brand.name} draggable="false" class="size-5 shrink-0 pointer-events-none" />
        <h1 class="text-xs font-semibold tracking-wide uppercase text-slate-200 pointer-events-none shrink-0">
          Preferences
        </h1>
        <span class="text-[10px] font-mono px-2 py-0.5 rounded-full bg-white/10 text-slate-300 pointer-events-none shrink-0">
          {stealth.captureExcluded ? 'Capture filter on' : 'Capture filter off'}
        </span>
        {#if githubStats}
          <button
            type="button"
            onclick={() => onOpenUrl?.(githubStats.repoUrl)}
            class="inline-flex items-center gap-1 rounded-full border border-amber-400/30 bg-amber-500/10 hover:bg-amber-500/20 px-2 py-0.5 text-[10px] font-mono text-amber-200 transition-colors cursor-pointer shrink-0"
            title={'Open ' + brand.name + ' on GitHub'}
          >
            <Star class="w-3 h-3 text-amber-300 fill-amber-300" />
            <span>{githubStats.stars.toLocaleString()}</span>
          </button>
        {/if}
      </div>

      <div class="flex items-center gap-1.5">
        {#if updateState?.status === 'available' && onInstallUpdate}
          <button
            type="button"
            disabled={settings.localOnly}
            onclick={() => onInstallUpdate?.()}
            class="inline-flex items-center gap-1 rounded-lg bg-emerald-500/20 hover:bg-emerald-500/30 disabled:opacity-50 border border-emerald-400/35 px-2 py-1 text-[10px] font-medium text-emerald-100 transition-colors cursor-pointer disabled:cursor-not-allowed"
            title={settings.localOnly
              ? 'Turn off Local only in AI Models to check for updates'
              : 'New version available: click to download, install, and restart'}
          >
            <Download class="w-3 h-3 text-emerald-300" />
            <span>Install v{updateState.availableVersion}</span>
          </button>
        {:else if updateState?.status === 'downloading'}
          <div class="inline-flex items-center gap-1 rounded-lg bg-emerald-500/15 border border-emerald-400/30 px-2 py-1 text-[10px] font-mono text-emerald-200">
            <span>Updating {updateState.percent}%</span>
            {#if updateState.canCancel && onCancelUpdate}
              <button
                type="button"
                onclick={() => onCancelUpdate?.()}
                aria-label="Cancel update download"
                class="rounded p-0.5 hover:bg-white/15 text-slate-300 hover:text-white cursor-pointer"
                title="Cancel update download"
              >
                <X class="w-3 h-3" />
              </button>
            {/if}
          </div>
        {:else if updateState?.status === 'installing'}
          <span class="inline-flex items-center rounded-lg bg-emerald-500/15 border border-emerald-400/30 px-2 py-1 text-[10px] font-mono text-emerald-200 shrink-0">
            Installing...
          </span>
        {:else if onCheckForUpdate && updateState && updateState.status !== 'disabled'}
          <button
            type="button"
            disabled={settings.localOnly || updateState?.status === 'checking'}
            onclick={() => onCheckForUpdate?.()}
            class="inline-flex items-center gap-1 rounded-lg bg-white/10 hover:bg-white/20 disabled:opacity-50 px-2 py-1 text-[10px] font-medium text-slate-200 transition-colors cursor-pointer disabled:cursor-not-allowed shrink-0"
            title={settings.localOnly
              ? 'Turn off Local only in AI Models to check for updates'
              : updateState?.status === 'error'
                ? (updateState.error ?? 'Update check failed. Click to retry')
                : updateState?.status === 'up_to_date'
                  ? `On latest version (v${updateState.currentVersion}). Click to check again`
                  : 'Check for the latest ' + brand.name + ' version'}
          >
            <RefreshCw class="w-3 h-3 {updateState?.status === 'checking' ? 'animate-spin' : ''}" />
            <span>
              {#if updateState?.status === 'checking'}
                Checking...
              {:else if updateState?.status === 'up_to_date'}
                Up to date
              {:else}
                Check Updates
              {/if}
            </span>
          </button>
        {/if}
        <PauseControl {controls} />
        {#if onResetDefaults}
          <button
            type="button"
            onclick={handleResetDefaults}
            class="inline-flex items-center gap-1 rounded-lg bg-white/10 hover:bg-white/20 px-2 py-1 text-[10px] font-medium text-slate-200 transition-colors cursor-pointer"
            title="Reset all settings to default values"
          >
            <RotateCcw class="w-3 h-3" />
            <span>Reset Defaults</span>
          </button>
        {/if}
        <button
          type="button"
          onclick={onQuit}
          class="inline-flex items-center gap-1 rounded-lg bg-rose-500/20 hover:bg-rose-500/35 px-2.5 py-1 text-[11px] font-medium text-rose-200 transition-colors cursor-pointer"
        >
          <Power class="w-3 h-3" />
          Quit
        </button>
        <button
          type="button"
          onclick={handleClose}
          aria-label="Close preferences"
          class="rounded-lg p-1 text-slate-400 hover:bg-white/10 hover:text-white transition-colors cursor-pointer"
        >
          <X class="w-4 h-4" />
        </button>
      </div>
    </div>

    {#if controls.paused || controls.storageWarning}
      <div role="status" class="px-4 py-1.5 text-[11px] text-amber-200 bg-amber-500/10 flex items-center gap-3">
        {#if controls.storageWarning}
          <span class="flex-1 truncate" title={controls.storageWarning}>{controls.storageWarning}</span>
          <button type="button" class="cursor-pointer underline" onclick={controls.retrySave}>Save again</button>
        {:else}
          Paused · Voice, Auto-Watch and typing stay off after you resume.
        {/if}
      </div>
    {/if}
    {#if resetBanner}
      <div class="px-4 py-1.5 bg-emerald-500/15 border-b border-emerald-400/30 text-[11px] text-emerald-200 flex items-center justify-between shrink-0">
        <span>{resetBanner}</span>
      </div>
    {:else if updateState?.status === 'error' && updateState.error && activeTab !== 'about'}
      <div class="px-4 py-1.5 bg-amber-500/10 border-b border-amber-400/25 text-[11px] text-amber-200 flex items-center justify-between gap-2 shrink-0">
        <span class="truncate" title={updateState.error}>{updateState.error}</span>
        <button
          type="button"
          onclick={() => (activeTab = 'about')}
          class="shrink-0 rounded bg-white/10 hover:bg-white/20 px-2 py-0.5 text-[10px] font-medium text-white cursor-pointer"
        >
          About
        </button>
      </div>
    {/if}

    {#if dropFeedback}
      <div class="px-4 py-1.5 bg-emerald-500/10 border-b border-emerald-400/20 text-[11px] text-emerald-200 shrink-0">
        {dropFeedback}
      </div>
    {/if}

    <!-- Navigation Pills -->
    <div class="px-4 py-2 border-b border-white/10 flex items-center gap-1 overflow-x-auto shrink-0">
      {#each [
        { id: 'models', label: 'AI Models', icon: Cpu },
        { id: 'voice', label: 'Audio & Whisper', icon: Mic },
        { id: 'skills', label: 'Skills & Profile', icon: Keyboard },
        { id: 'stealth', label: 'Stealth & Keys', icon: ShieldCheck },
        { id: 'logs', label: 'Guide & Logs', icon: BookOpen },
        { id: 'about', label: 'About', icon: Sparkles },
      ] as tab (tab.id)}
        {@const Icon = tab.icon}
        <button
          type="button"
          onclick={() => {
            activeTab = tab.id as typeof activeTab;
            settingsBody.scrollTop = 0;
            if (tab.id === 'logs') onRefreshLogs?.();
          }}
          class="inline-flex items-center gap-1.5 rounded-lg px-2.5 py-1.5 text-[11px] font-medium transition-colors cursor-pointer shrink-0 {activeTab === tab.id
            ? 'bg-orange-500/15 text-orange-200 border border-orange-400/30'
            : 'text-slate-400 hover:text-slate-100 hover:bg-white/5'}"
        >
          <Icon class="w-3.5 h-3.5" />
          {tab.label}
        </button>
      {/each}
    </div>

    <!-- Body -->
    <div bind:this={settingsBody} class="flex-1 overflow-y-auto hud-scroll p-4 space-y-4 text-xs">
      <!-- Keep the draft mounted when switching tabs. Windows file drops use DOM File objects here. -->
      <ProfileEditor
        visible={activeTab === 'skills'}
        {profile}
        {profileReady}
        {onSaveProfile}
        onReveal={() => {
          activeTab = 'skills';
          settingsBody.scrollTop = 0;
        }}
      />
      {#if activeTab === 'models'}
        <ModelsTab
          {draft}
          {apiKeysConfigured}
          bind:keyInputs
          bind:keyStatus
          bind:keyStatusError
          {saveKeyInput}
          {onSaveKey}
          {onRemoveKey}
          {onVerifyKey}
          {onListModels}
          {onTestRoute}
          onKeyStatus={setKeyStatus}
          {commit}
        />
      {:else if activeTab === 'voice'}
        <VoiceTab
          {draft}
          {settings}
          {controls}
          {openInfoKey}
          {toggleInfo}
          {apiKeysConfigured}
          {keyInputs}
          {saveKeyInput}
          {whisperModels}
          {downloadProgress}
          {onBenchmark}
          {onDownloadWhisper}
          {onPauseDownload}
          {onResumeDownload}
          {onCancelDownload}
          {commit}
        />
      {:else if activeTab === 'skills'}
        <SkillsTab {draft} {commit} {controls} {openInfoKey} {toggleInfo} />
      {:else if activeTab === 'stealth'}
        <StealthTab {draft} {commit} {controls} {openInfoKey} {toggleInfo} />
      {:else if activeTab === 'logs'}
        <LogsTab
          {logs}
          {controls}
          {voiceShortcut}
          {onRefreshLogs}
          {onClearLogs}
          {onCopyText}
          {onRestartOnboarding}
          onResetDefaults={onResetDefaults ? handleResetDefaults : undefined}
        />
      {:else}
        <AboutTab
          localOnly={settings.localOnly}
          {updateState}
          {githubStats}
          {onCheckForUpdate}
          {onInstallUpdate}
          {onCancelUpdate}
          {onOpenUrl}
        />
      {/if}
    </div>

    <!-- Footer -->
    <div class="px-4 py-2 border-t border-white/10 bg-black/25 flex items-center justify-between text-[10px] text-slate-500 shrink-0">
      <ProjectByline {onOpenUrl} />
      <span class="font-mono text-slate-400">v{updateState?.currentVersion ?? packageVersion}</span>
    </div>
  </div>
</div>
