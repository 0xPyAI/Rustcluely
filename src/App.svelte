<script lang="ts">
  import { onMount } from 'svelte';
  import { isTauri } from '@tauri-apps/api/core';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { writeText } from '@tauri-apps/plugin-clipboard-manager';
  import type { Controls } from './lib/controls';
  import { createHudClient, defaultSettings } from './stores/app.svelte';
  import { previewVoiceModels } from './lib/voiceModels';
  import { clonePlain } from './lib/clone';
  import { setProductMask } from './lib/productMask';
  import { brand, setBrand } from './lib/brand.svelte';
  import { applyAnswerDelta, mergeBackendChats, upsertAnswerInit } from './lib/chatSync';
  import { checkAiReadiness, checkVoiceReadiness } from './lib/readiness';
  import { createSingleFlight } from './lib/singleFlight';
  import type {
    AppSettings,
    ImageReview,
    ShortcutStatus,
    AppUpdateState,
    AudioSourceMode,
    CandidateProfile,
    CaptureRect,
    ChatSession,
    GitHubRepoStats,
    HudWindowLabel,
    LogEntry,
    ModelDownloadProgress,
    StealthStatus,
    StreamDelta,
    TranscriptLine,
    TyperStatusPayload,
    WhisperModelId,
    WhisperModelSpec,
  } from './lib/types';
  import CommandPill from './windows/CommandPill.svelte';
  import SnipperOverlay from './windows/SnipperOverlay.svelte';
  import SettingsDrawer from './windows/SettingsDrawer.svelte';
  import Onboarding from './windows/Onboarding.svelte';

  function resolveSurface(): HudWindowLabel {
    try {
      const label = getCurrentWindow().label;
      if (label === 'answer' || label === 'snipper' || label === 'settings' || label === 'onboarding') {
        return label;
      }
    } catch {
      const hash = window.location.hash.replace('#', '');
      if (hash === 'answer' || hash === 'snipper' || hash === 'settings' || hash === 'onboarding') {
        return hash;
      }
    }
    return 'pill';
  }

  const surface = resolveSurface();
  const hud = createHudClient(() => bootLoaded ? activeChatId : null);
  const desktop = isTauri();
  const previewNotice = `Desktop preview. Open ${brand.name} on Windows to use this action.`;

  let settings = $state<AppSettings>(clonePlain(defaultSettings));
  let stealth = $state<StealthStatus>({
    captureExcluded: true,
    nonActivating: true,
    layeredStripped: false,
    summary: 'Initializing Windows stealth...',
  });
  let apiKeysConfigured = $state<Record<string, boolean>>({});
  let whisperModels = $state<WhisperModelSpec[]>(
    !desktop && (surface === 'onboarding' || surface === 'settings') ? previewVoiceModels() : []
  );
  let downloadProgress = $state<ModelDownloadProgress | null>(null);
  let appLogs = $state<LogEntry[]>([]);
  let profileReady = $state(!desktop);
  let profile = $state<CandidateProfile>({ resumeSummary: '', targetRole: '', jobDescription: '' });
  let listening = $state(false);
  let answerOpen = $state(false);
  let chatSessions = $state<ChatSession[]>([
    {
      id: 'default-chat',
      title: 'Chat 1',
      createdAt: Date.now(),
      updatedAt: Date.now(),
      entries: [],
    },
  ]);
  let activeChatId = $state('default-chat');
  const activeSession = $derived(
    chatSessions.find((s) => s.id === activeChatId) ?? chatSessions[0] ?? null
  );
  const entries = $derived(activeSession?.entries ?? []);
  let activeIndex = $state(0);
  let onboardingResetTick = $state(0);
  let snipperOpenTick = $state(0);
  let focusFollowupTick = $state(0);
  let panicWipeTick = $state(0);
  let githubStats = $state<GitHubRepoStats | null>(null);
  let liveTranscript = $state<TranscriptLine | null>(null);
  let fileDragActive = $state(false);
  let dropFeedback = $state<string | null>(null);
  let collapsePopoversTick = $state(0);
  let voiceShortcut = $state<string | null>('Alt+R');
  let shortcutStatus = $state<ShortcutStatus[]>([]);
  let paused = $state(false);
  let storageWarning = $state<string | null>(null);
  let reviews = $state<ImageReview[]>([]);
  let finalTranscript = $state<TranscriptLine | null>(null);
  let pauseEpoch = 0;
  const controls = $derived<Controls>({
    paused, storageWarning, shortcuts: shortcutStatus,
    togglePause: () => {
      if (desktop) runDesktopAction(() => hud.setPrivacyPause(!paused));
      else applyPause(!paused);
    },
    retrySave: () => runDesktopAction(hud.retryChatSave),
  });

  function applyPause(next: boolean) {
    paused = next;
    if (next) {
      pauseEpoch += 1;
      reviews = [];
      listening = false;
      liveTranscript = null;
      typerStatus = { state: 'idle', typedChars: 0, totalChars: 0 };
      settings.liveWatchEnabled = false;
      if (downloadProgress && !downloadProgress.done) {
        downloadProgress = { ...downloadProgress, done: true, status: 'cancelled' };
      }
    }
  }

  function applyShortcuts(next: ShortcutStatus[]) {
    shortcutStatus = next;
    voiceShortcut = next.find(s => s.id === 'voice')?.registered ?? null;
  }

  function syncProductIdentity(evasion: boolean) {
    if (!desktop) return;
    document.title = evasion ? 'Notes' : brand.name;
    setProductMask(evasion);
  }

  let highestSettingsRevision = -1;

  function applyBoot(boot: Awaited<ReturnType<typeof hud.bootstrap>>) {
    if (
      boot.settings.settingsRevision === undefined ||
      settings.settingsRevision === undefined ||
      boot.settings.settingsRevision >= settings.settingsRevision
    ) {
      settings = boot.settings;
    }
    if (boot.settings.settingsRevision !== undefined) {
      highestSettingsRevision = Math.max(highestSettingsRevision, boot.settings.settingsRevision);
    }
    setBrand(boot.brandName, boot.brandHandle);
    syncProductIdentity(boot.settings.stealth.evasionMode);
    stealth = boot.stealth;
    answerOpen = boot.visibility.answerOpen;
    apiKeysConfigured = boot.apiKeysConfigured;
    storageWarning = boot.storageWarning ?? null;
    if (boot.shortcutStatus) applyShortcuts(boot.shortcutStatus);
    else voiceShortcut = boot.voiceShortcut;
    if (paused !== Boolean(boot.paused)) applyPause(Boolean(boot.paused));
    syncChatsFromBackend(boot.chats, boot.activeChatId, boot.chatRevision);
    bootLoaded = true;
  }
  let typerStatus = $state<TyperStatusPayload>({
    state: 'idle',
    typedChars: 0,
    totalChars: 0,
  });
  let updateState = $state<AppUpdateState | null>(null);
  let requestedSettingsTab = $state<{ tab: 'about'; tick: number } | null>(null);
  let dropFeedbackTimer: ReturnType<typeof setTimeout> | null = null;
  let bootLoaded = $state(false);
  let voiceRuntimeError = $state<string | null>(null);
  let lastVoiceConfigSig = '';

  const voiceReadiness = $derived(checkVoiceReadiness(settings, apiKeysConfigured, whisperModels));
  const aiReadiness = $derived(checkAiReadiness(settings, apiKeysConfigured));
  const voiceBlockedReason = $derived(
    bootLoaded ? (!voiceReadiness.ready ? voiceReadiness.message : voiceRuntimeError) : null
  );
  const aiBlockedReason = $derived(bootLoaded && !aiReadiness.ready ? aiReadiness.message : null);

  $effect(() => {
    const installed = whisperModels.find((m) => m.id === settings.whisperModel)?.installed ?? false;
    const sig = [
      settings.localOnly,
      settings.sttEngine,
      settings.whisperModel,
      settings.geminiLiveModel,
      settings.audioSourceMode,
      installed,
      Boolean(apiKeysConfigured.gemini),
      Boolean(apiKeysConfigured.groq),
      Boolean(apiKeysConfigured.deepgram),
      Boolean(apiKeysConfigured.azure_speech),
      Boolean(apiKeysConfigured.azure_region),
    ].join('|');
    if (sig !== lastVoiceConfigSig) {
      lastVoiceConfigSig = sig;
      voiceRuntimeError = null;
    }
  });

  $effect(() => {
    if (desktop && surface === 'pill') {
      void hud.setPillBanner(Boolean(dropFeedback || storageWarning)).catch(() => {});
    }
  });

  function handleWindowKeydown(e: KeyboardEvent) {
    if (!desktop || e.isComposing || e.repeat) return;
    if (e.defaultPrevented) return;
    if (surface === 'settings' && e.key === 'Escape' && !(e.target instanceof HTMLSelectElement)) {
      e.preventDefault();
      void hud.toggleSettings(false);
    }
  }

  function showDropFeedback(message: string) {
    dropFeedback = message;
    if (dropFeedbackTimer) clearTimeout(dropFeedbackTimer);
    dropFeedbackTimer = setTimeout(() => {
      dropFeedback = null;
    }, 6000);
  }

  // Running Vite alone renders a window without the Tauri bridge. Don't issue
  // native commands there. In the app, show a failed action in its own window.
  function runDesktopAction(action: () => Promise<unknown>) {
    if (!desktop) {
      showDropFeedback(previewNotice);
      return;
    }
    void action().catch((err) => showDropFeedback(err instanceof Error ? err.message : String(err)));
  }

  async function saveProviderKey(provider: string, key: string) {
    if (!desktop) throw new Error(previewNotice);
    apiKeysConfigured = await hud.setProviderApiKey(provider, key);
  }

  function dismissFeedback() {
    dropFeedback = null;
    voiceRuntimeError = null;
    if (dropFeedbackTimer) {
      clearTimeout(dropFeedbackTimer);
      dropFeedbackTimer = null;
    }
  }

  async function handleDroppedFiles(paths: string[]) {
    const firstPath = paths[0];
    if (!firstPath || paused || (surface !== 'pill' && surface !== 'answer')) return;

    try {
      await hud.solveDroppedFile(firstPath);
    } catch (err) {
      showDropFeedback(err instanceof Error ? err.message : String(err));
    }
  }

  let chatRevision = -1;
  function syncChatsFromBackend(
    incomingSessions: ChatSession[] | undefined,
    incomingActiveId?: string,
    revision?: number,
    jumpToLatestOnChange = false
  ) {
    if (!incomingSessions || incomingSessions.length === 0) return;
    if (revision !== undefined) {
      if (revision < chatRevision) return;
      chatRevision = revision;
    }
    const synced = mergeBackendChats(
      chatSessions,
      activeChatId,
      activeIndex,
      incomingSessions,
      incomingActiveId,
      { jumpToLatestOnChange }
    );
    chatSessions = synced.sessions;
    activeChatId = synced.activeChatId;
    activeIndex = synced.activeIndex;
  }

  function applyDelta(delta: StreamDelta) {
    const next = applyAnswerDelta(
      chatSessions,
      activeChatId,
      activeIndex,
      delta,
      settings.activeSkill,
      !bootLoaded
    );
    chatSessions = next.sessions;
    activeChatId = next.activeChatId;
    activeIndex = next.activeIndex;
    if (next.missedInit && delta.kind !== 'done') {
      // Recover missing Question prompt if WebView2 woke up after hud:answer-init already fired.
      void refreshLiveReadiness();
    }
  }

  let micActionSeq = 0;
  let micPending = false;

  async function toggleMicListening() {
    if (paused || micPending) return;
    const seq = ++micActionSeq;
    const next = !listening;
    micPending = true;
    listening = next;
    try {
      if (next) {
        await hud.startListening();
        if (seq === micActionSeq) voiceRuntimeError = null;
      } else {
        await hud.stopListening();
      }
    } catch (err) {
      if (seq === micActionSeq) {
        if (next) listening = false;
        const msg = err instanceof Error ? err.message : String(err);
        voiceRuntimeError = msg;
        showDropFeedback(msg);
        void hud.logFrontendEvent('ERROR', surface, `Audio listen error: ${msg}`);
      }
    } finally {
      if (seq === micActionSeq) micPending = false;
    }
  }

  async function handleSnapAction() {
    try {
      await hud.captureAndSolve(undefined, undefined, false);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      showDropFeedback(msg);
    }
  }

  async function handleSnipAction() {
    try {
      await hud.openSnipper();
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      showDropFeedback(msg);
    }
  }

  async function handleAskAiPrompt(prompt: string, source: 'chat' | 'voice') {
    try {
      await hud.askAiPrompt(prompt, source);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      showDropFeedback(msg);
    }
  }

  async function refreshLogs() {
    try {
      appLogs = await hud.getAppLogs();
    } catch {
      // Ignore outside native Tauri context
    }
  }

  async function handleRegionSnip(rect: CaptureRect) {
    const chat = activeChatId;
    const epoch = pauseEpoch;
    try {
      if (!paused && epoch === pauseEpoch) await hud.captureAndSolve(rect, undefined, false, chat);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      showDropFeedback(msg);
      void hud.logFrontendEvent('ERROR', 'snipper', `Snip capture error: ${msg}`).catch(() => {});
    }
  }

  // One Auto-Watch capture and answer at a time; a tick that comes while one runs is skipped.
  const autoWatchTicks = createSingleFlight();

  $effect(() => {
    if (!desktop || !bootLoaded || paused || surface !== 'pill' || !settings.liveWatchEnabled) return;
    const ms = Math.max(1200, settings.liveWatchIntervalMs || 2500);
    const id = setInterval(() => {
      void autoWatchTicks
        .run(() => hud.captureAndSolve(undefined, undefined, true))
        .catch((err) => {
          const msg = err instanceof Error ? err.message : String(err);
          void hud.logFrontendEvent('ERROR', surface, `Auto-Watch error: ${msg}`);
        });
    }, ms);
    return () => clearInterval(id);
  });

  // Focus, visibility and settings events can overlap a slow initial IPC
  // read. Never let an earlier response undo a newer Pause or key removal.
  let desktopRead = 0;
  let modelRead = 0;
  function invalidateSnapshot() {
    desktopRead++;
    if (!bootLoaded) void refreshLiveReadiness();
  }

  async function readDesktopState() {
    const request = ++desktopRead;
    const wasBootLoaded = bootLoaded;
    const prevWhisperModel = settings.whisperModel;
    const boot = await hud.bootstrap();
    if (request !== desktopRead) return;
    applyBoot(boot);
    if (
      surface !== 'snipper' &&
      (!wasBootLoaded || prevWhisperModel !== settings.whisperModel)
    ) {
      const check = ++modelRead;
      const models = await hud.listWhisperModels();
      if (check === modelRead) whisperModels = models;
    }
  }

  let readinessInFlight: Promise<void> | null = null;
  let readinessQueued = false;

  function refreshLiveReadiness(): Promise<void> {
    if (readinessInFlight) {
      readinessQueued = true;
      return readinessInFlight;
    }
    const run = (async () => {
      do {
        readinessQueued = false;
        try {
          await readDesktopState();
        } catch {
          // Keep the last usable state during a transient IPC failure.
        }
      } while (readinessQueued);
    })();
    readinessInFlight = run;
    void run.then(() => {
      if (readinessInFlight === run) readinessInFlight = null;
    });
    return run;
  }

  onMount(() => {
    // Browser previews use the URL hash and defaults. There is no native event bridge there.
    if (!desktop) return dismissFeedback;
    let disposed = false;
    let unlisteners: Array<() => void> = [];
    let lastHudVisible = true;
    let profileLoading = false;

    function runUnlisten(unlisten: () => void) {
      try {
        void Promise.resolve(unlisten()).catch(() => {});
      } catch {
        // Never let one unlisten failure block the others.
      }
    }

    async function loadProfile() {
      if (surface !== 'settings' || profileReady || profileLoading || disposed) return;
      profileLoading = true;
      try {
        const nextProfile = await hud.getCandidateProfile();
        if (disposed) return;
        profile = nextProfile;
        profileReady = true;
      } catch {
        if (!disposed) showDropFeedback('Could not load your profile. Reopen Preferences to retry.');
      } finally {
        profileLoading = false;
      }
    }
    void loadProfile();
    const onWindowFocus = () => {
      void loadProfile();
      void refreshLiveReadiness();
    };
    const onDocumentVisibility = () => {
      if (document.visibilityState === 'visible') {
        void refreshLiveReadiness();
      }
    };
    window.addEventListener('focus', onWindowFocus);
    document.addEventListener('visibilitychange', onDocumentVisibility);

    const onWindowError = (e: ErrorEvent) => {
      void hud.logFrontendEvent('ERROR', surface, `${e.message} (${e.filename}:${e.lineno})`);
    };
    const onUnhandledRejection = (e: PromiseRejectionEvent) => {
      void hud.logFrontendEvent('ERROR', surface, `Unhandled rejection: ${String(e.reason)}`);
    };
    window.addEventListener('error', onWindowError);
    window.addEventListener('unhandledrejection', onUnhandledRejection);

    const listenerSetups = [
      hud.onPrivacyPaused((next) => {
        invalidateSnapshot();
        applyPause(next);
      }),
      hud.onStorageWarning((message) => {
        invalidateSnapshot();
        storageWarning = message;
      }),
      hud.onShortcutsChanged((next) => {
        invalidateSnapshot();
        applyShortcuts(next);
      }),
      hud.onAudioOverload(showDropFeedback),
      hud.onWatchSkipped(() => {
        if (surface === 'pill') showDropFeedback('Auto-Watch skipped an image. Use Snap to review it.');
      }),
      hud.onProfileChanged(() => {
        if (surface === 'answer') {
          void hud
            .getCandidateProfile()
            .then((next) => {
              if (!disposed) profile = next;
            })
            .catch((err) => {
              console.error('Could not refresh candidate profile', err);
            });
        }
      }),
      hud.onImageReview((review) => {
        if (!paused && surface === 'answer') reviews = [...reviews, review];
      }),
      hud.onReviewClosed((requestId) => reviews = reviews.filter(item => item.requestId !== requestId)),
      hud.onSettingsUpdated((next) => {
        if (
          next.settingsRevision !== undefined &&
          settings.settingsRevision !== undefined &&
          next.settingsRevision < settings.settingsRevision
        ) {
          return;
        }
        if (next.settingsRevision !== undefined && next.settingsRevision < highestSettingsRevision) {
          return;
        }
        if (next.settingsRevision !== undefined) {
          highestSettingsRevision = Math.max(highestSettingsRevision, next.settingsRevision);
        }
        const prev = settings;
        if (prev.sttEngine !== next.sttEngine || prev.localOnly !== next.localOnly
          || prev.whisperModel !== next.whisperModel) liveTranscript = null;
        if (outstandingSettingsWrites === 0) {
          deferredSettingsEvent = null;
          settings = next;
        } else {
          deferredSettingsEvent = next;
        }
        syncProductIdentity(settings.stealth.evasionMode);
        const readinessChanged =
          prev.localOnly !== next.localOnly ||
          prev.sttEngine !== next.sttEngine ||
          prev.whisperModel !== next.whisperModel ||
          JSON.stringify(prev.routes) !== JSON.stringify(next.routes);
        if (readinessChanged) void refreshLiveReadiness();
      }),
      hud.onStealthChanged((next) => {
        stealth = next;
      }),
      hud.onKeysUpdated((keys) => {
        invalidateSnapshot();
        apiKeysConfigured = keys;
      }),
      hud.onListeningChanged((nextListening) => {
        listening = nextListening;
        if (!listening) liveTranscript = null;
      }),
      hud.onAudioError((msg) => {
        // An error does not always end listening (a failed turn, or one of two sources lost),
        // so keep `listening`; the backend sends hud:listening-changed when capture really ends.
        voiceRuntimeError = msg;
        showDropFeedback(msg);
      }),
      hud.onVoiceModelProgress(surface, (progress) => {
        downloadProgress = progress;
      }),
      hud.onWhisperModelsUpdated((models) => {
        modelRead++;
        whisperModels = models;
      }),
      hud.onFeatureError((msg) => {
        showDropFeedback(msg);
      }),
      hud.onVisibilityChanged((snap) => {
        answerOpen = snap.answerOpen;
        const becameVisible = snap.hudVisible && !lastHudVisible;
        lastHudVisible = snap.hudVisible;
        if (becameVisible && !bootLoaded) {
          void refreshLiveReadiness();
        }
      }),
      hud.onSnipperOpened(() => {
        snipperOpenTick += 1;
      }),
      hud.onHistoryCleared(() => {
        activeIndex = 0;
      }),
      hud.onChatsUpdated((payload) => {
        syncChatsFromBackend(payload.sessions, payload.activeSessionId, payload.revision, true);
      }),
      hud.onFocusFollowup(() => {
        if (surface === 'answer') {
          answerOpen = true;
          focusFollowupTick += 1;
          void hud.setFocusUnlock('answer', true);
        }
      }),
      hud.onOnboardingReset(() => {
        onboardingResetTick += 1;
      }),
      hud.onUpdateState((nextUpdate) => {
        updateState = nextUpdate;
      }),
      hud.onSettingsTab((tab) => {
        if (tab === 'about') {
          requestedSettingsTab = { tab: 'about', tick: (requestedSettingsTab?.tick ?? 0) + 1 };
        }
      }),
      hud.onAnswerInit((init) => {
        const next = upsertAnswerInit(chatSessions, activeChatId, init, activeIndex, !bootLoaded);
        chatSessions = next.sessions;
        activeChatId = next.activeChatId;
        activeIndex = next.activeIndex;
        answerOpen = true;
      }),
      hud.onAnswerDelta((delta) => {
        applyDelta(delta);
      }),
      hud.onTranscriptLine((line) => {
        if (paused) return;
        liveTranscript = line.isFinal ? null : line;
        if (line.isFinal) finalTranscript = line;
      }),
      hud.onShortcutSnap(() => {
        if (surface === 'pill') {
          void handleSnapAction();
        }
      }),
      hud.onShortcutMic(() => {
        if (surface === 'pill') {
          void toggleMicListening();
        }
      }),
      hud.onPanicWipe(() => {
        liveTranscript = null;
        finalTranscript = null;
        reviews = [];
        listening = false;
        answerOpen = false;
        activeIndex = 0;
        dropFeedback = null;
        voiceRuntimeError = null;
        panicWipeTick += 1;
      }),
      hud.onCollapsePopovers(() => {
        collapsePopoversTick += 1;
      }),
      hud.onTyperState((payload) => {
        if (payload.state === 'done' || payload.state === 'cancelled') {
          typerStatus = { state: 'idle', typedChars: 0, totalChars: 0, remainingSecs: null };
        } else if (payload.state === 'countdown') {
          typerStatus = {
            state: 'countdown',
            typedChars: 0,
            totalChars: payload.totalChars,
            remainingSecs: payload.remainingSecs ?? null,
          };
        } else if (payload.state === 'paused' && payload.typedChars === 0 && payload.totalChars === 0) {
          typerStatus = {
            ...typerStatus,
            state: 'paused',
            remainingSecs: null,
          };
        } else {
          typerStatus = {
            state: payload.state,
            typedChars: payload.typedChars,
            totalChars: payload.totalChars || typerStatus.totalChars,
            remainingSecs: payload.remainingSecs ?? null,
          };
        }
      }),
      hud.onDragDrop((payload) => {
        if (payload.type === 'enter' || payload.type === 'over') {
          fileDragActive = true;
        } else if (payload.type === 'leave') {
          fileDragActive = false;
        } else if (payload.type === 'drop') {
          fileDragActive = false;
          void handleDroppedFiles(payload.paths);
        }
      }),
    ];

    void (async () => {
      // Subscribe to Tauri events before snapshotting state so early startup answers cannot slip past.
      const settled = await Promise.allSettled(listenerSetups);
      const collected: Array<() => void> = [];
      const failures: unknown[] = [];
      for (const result of settled) {
        if (result.status === 'fulfilled') collected.push(result.value);
        else failures.push(result.reason);
      }
      if (failures.length > 0) {
        console.error('Some app event listeners failed to subscribe', failures);
        void hud.logFrontendEvent(
          'ERROR',
          surface,
          `Failed to subscribe to ${failures.length} app event listener(s)`
        );
      }
      if (disposed) {
        for (const unlisten of collected) runUnlisten(unlisten);
        return;
      }
      unlisteners = collected;

      try {
        await readDesktopState();
        if (disposed) return;
        if (surface === 'answer') {
          try {
            const nextProfile = await hud.getCandidateProfile();
            if (disposed) return;
            profile = nextProfile;
          } catch (err) {
            console.error('Could not load candidate profile', err);
          }
        }
        if (disposed) return;
        if (surface === 'settings') {
          const nextLogs = await hud.getAppLogs();
          if (disposed) return;
          appLogs = nextLogs;
        }
        if (disposed) return;
        if (surface === 'settings' || surface === 'onboarding') {
          void hud.getGitHubStats().then((stats) => {
            if (!disposed) githubStats = stats;
          }).catch(() => {});
        }
        if (surface === 'pill' || surface === 'settings') {
          void hud.getUpdateState().then((st) => {
            if (!disposed) updateState = st;
          }).catch(() => {});
        }
      } catch (err) {
        if (disposed) return;
        void hud.logFrontendEvent('ERROR', surface, 'Could not load app state: ' + String(err));
      }
    })();

    return () => {
      disposed = true;
      desktopRead++;
      modelRead++;
      dismissFeedback();
      window.removeEventListener('focus', onWindowFocus);
      document.removeEventListener('visibilitychange', onDocumentVisibility);
      window.removeEventListener('error', onWindowError);
      window.removeEventListener('unhandledrejection', onUnhandledRejection);
      const fns = unlisteners;
      unlisteners = [];
      for (const unlisten of fns) runUnlisten(unlisten);
    };
  });

  function handleTyperError(source: string, err: unknown) {
    const msg = err instanceof Error ? err.message : String(err);
    if (msg === 'Auto-typing stopped' || msg === 'Tap-to-Type stopped') {
      return;
    }
    showDropFeedback(msg);
    void hud.logFrontendEvent('ERROR', source, msg);
  }

  let settingsWriteChain: Promise<unknown> = Promise.resolve();
  let settingsWriteSeq = 0;
  let outstandingSettingsWrites = 0;
  let deferredSettingsEvent: AppSettings | null = null;

  async function saveSettings(next: AppSettings) {
    const knownRevision = settings.settingsRevision;
    settings =
      next.settingsRevision === undefined && knownRevision !== undefined
        ? { ...next, settingsRevision: knownRevision }
        : next;
    if (!desktop) return;
    const snapshot = clonePlain(next);
    const writeId = ++settingsWriteSeq;
    outstandingSettingsWrites += 1;
    settingsWriteChain = settingsWriteChain.catch(() => {}).then(async () => {
      try {
        // The backend restarts a running listener when a voice setting changes, for every window.
        const result = await hud.updateSettings(snapshot);
        if (writeId === settingsWriteSeq) stealth = result;
      } catch (err) {
        if (writeId === settingsWriteSeq) void refreshLiveReadiness();
        showDropFeedback(err instanceof Error ? err.message : String(err));
      } finally {
        outstandingSettingsWrites = Math.max(0, outstandingSettingsWrites - 1);
        if (outstandingSettingsWrites === 0 && deferredSettingsEvent) {
          const saved = deferredSettingsEvent;
          deferredSettingsEvent = null;
          settings = saved;
          syncProductIdentity(saved.stealth.evasionMode);
        }
      }
    });
    await settingsWriteChain;
  }

  async function handleCopy(text: string): Promise<boolean> {
    try {
      await writeText(text);
      return true;
    } catch {
      try {
        await navigator.clipboard.writeText(text);
        return true;
      } catch {
        showDropFeedback('Could not copy to clipboard.');
        return false;
      }
    }
  }

  const downloadControls = {
    onBenchmark: desktop ? hud.benchmarkVoice : undefined,
    onDownloadWhisper: (id: WhisperModelId) => runDesktopAction(() => handleDownloadWhisper(id)),
    onPauseDownload: () => runDesktopAction(hud.pauseWhisperDownload),
    onResumeDownload: () => runDesktopAction(hud.resumeWhisperDownload),
    onCancelDownload: () => runDesktopAction(hud.cancelWhisperDownload),
  };

  async function handleDownloadWhisper(modelId: WhisperModelId) {
    if (downloadProgress && !downloadProgress.done) return;
    downloadProgress = {
      modelId,
      downloadedBytes: 0,
      percent: 0,
      done: false,
      status: 'downloading',
    };
    try {
      await hud.downloadWhisperModel(modelId);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      const cancelled = msg.toLowerCase().includes('cancel') || msg === "Stopped.";
      downloadProgress = {
        modelId,
        downloadedBytes: 0,
        percent: 0,
        done: true,
        status: cancelled ? 'cancelled' : 'error',
        error: cancelled ? null : msg,
      };
      void hud.logFrontendEvent(cancelled ? 'INFO' : 'ERROR', 'whisper', `Download ${modelId}: ${msg}`);
    }
  }
</script>

<svelte:window onkeydown={handleWindowKeydown} />

{#if surface === 'pill'}
  <CommandPill
    {controls}
    {settings}
    {voiceShortcut}
    {stealth}
    {listening}
    {answerOpen}
    {voiceBlockedReason}
    {aiBlockedReason}
    {fileDragActive}
    {dropFeedback}
    {collapsePopoversTick}
    {updateState}
    onSnap={() => runDesktopAction(handleSnapAction)}
    onSnip={() => runDesktopAction(handleSnipAction)}
    onToggleMic={() => runDesktopAction(toggleMicListening)}
    onCycleAudioMode={(mode: AudioSourceMode) =>
      void saveSettings({ ...settings, audioSourceMode: mode })}
    onSelectSkill={(activeSkill) => void saveSettings({ ...settings, activeSkill })}
    onSelectLanguage={(codingLanguage) => void saveSettings({ ...settings, codingLanguage })}
    onToggleAnswer={() => runDesktopAction(() => {
      answerOpen = !answerOpen;
      return answerOpen ? hud.openAnswerDeck() : hud.closeAnswerDeck();
    })}
    onToggleClickThrough={() => runDesktopAction(() => hud.toggleClickThrough())}
    onOpenSettings={() => runDesktopAction(() => hud.toggleSettings())}
    onOpenUpdateSettings={() => runDesktopAction(() => hud.toggleSettings(true, 'about'))}
    onHideAll={() => runDesktopAction(() => hud.toggleVisibility())}
    onPopoverStateChange={(open) => {
      if (desktop) runDesktopAction(() => hud.setPillPopover(open));
    }}
    onDismissFeedback={dismissFeedback}
  />
{:else if surface === 'answer'}
  <!-- Only the answer window needs Markdown and KaTeX. -->
  {#await import('./windows/AnswerDeck.svelte') then { default: AnswerDeck }}
    <AnswerDeck
      {controls}
      {profile}
      {apiKeysConfigured}
      {finalTranscript}
      review={reviews.find(r => r.sessionId === activeChatId)}
      onStopAnswer={(id) => runDesktopAction(() => hud.stopAnswer(id))}
      onDecideImage={(idOrToken, allow) => {
        const token = reviews.find((r) => r.requestId === idOrToken)?.reviewToken ?? idOrToken;
        runDesktopAction(() => hud.reviewImage(token, allow));
      }}
      onPreviewChat={desktop ? hud.previewChat : undefined}
      onShareProfile={(id, fields) => runDesktopAction(() => hud.setChatProfile(id, fields))}
      {settings}
      {voiceShortcut}
      sessions={chatSessions}
      activeSessionId={activeChatId}
      {entries}
      {activeIndex}
      {liveTranscript}
      {listening}
      {voiceBlockedReason}
      {aiBlockedReason}
      {fileDragActive}
      {dropFeedback}
      onDismissFeedback={dismissFeedback}
      onSelectSession={(sessionId) => {
        activeChatId = sessionId;
        const target = chatSessions.find((s) => s.id === sessionId);
        activeIndex = Math.max(0, (target?.entries.length ?? 1) - 1);
        runDesktopAction(() => hud.selectChatSession(sessionId));
      }}
      onCreateSession={() => runDesktopAction(() => hud.createChatSession())}
      onDeleteSession={(sessionId) => runDesktopAction(() => hud.deleteChatSession(sessionId))}
      onChangeIndex={(idx) => (activeIndex = idx)}
      onSubmitFollowUp={(prompt) => runDesktopAction(() => handleAskAiPrompt(prompt, 'chat'))}
      onSolveTranscript={(text) => runDesktopAction(() => handleAskAiPrompt(text, 'voice'))}
      onToggleMic={() => runDesktopAction(toggleMicListening)}
      onOpenSettings={() => runDesktopAction(() => hud.toggleSettings(true))}
      onOpenUrl={(url) => runDesktopAction(() => hud.openExternalUrl(url))}
      onCopyText={handleCopy}
      onAutoTypeText={(code) =>
        void hud.autoTypeText(code).catch((err) => handleTyperError('typer', err))}
      onStartTapType={(code) =>
        void hud.startTapType(code).catch((err) => handleTyperError('tap-typer', err))}
      {typerStatus}
      {focusFollowupTick}
      {panicWipeTick}
      onPauseAutoType={() => void hud.pauseAutoType()}
      onResumeAutoType={() => void hud.resumeAutoType()}
      onStopAutoType={() => void hud.cancelAutoType()}
      onClearHistory={() => runDesktopAction(() => hud.createChatSession())}
      onClose={() => {
        answerOpen = false;
        runDesktopAction(() => hud.closeAnswerDeck());
      }}
      onInputFocusChange={(focused) => {
        if (desktop) runDesktopAction(() => hud.setFocusUnlock('answer', focused));
      }}
    />
  {:catch}
    <div role="alert" class="hud-surface p-4 text-slate-100">
      {brand.name} couldn’t open the chat. Restart the app to try again.
    </div>
  {/await}
{:else if surface === 'snipper'}
  <SnipperOverlay
    openTick={snipperOpenTick}
    onConfirmRegion={(rect) => void handleRegionSnip(rect)}
    onCancel={() => runDesktopAction(() => hud.closeSnipper())}
  />
{:else if surface === 'settings'}
  <SettingsDrawer
    {controls}
    onRemoveKey={async (provider) => {
      if (!desktop) throw new Error(previewNotice);
      apiKeysConfigured = await hud.removeProviderKey(provider);
    }}
    {settings}
    {voiceShortcut}
    {stealth}
    {apiKeysConfigured}
    {whisperModels}
    {downloadProgress}
    {profile}
    {githubStats}
    {updateState}
    requestedTab={requestedSettingsTab}
    logs={appLogs}
    {profileReady}
    {dropFeedback}
    onCheckForUpdate={() => {
      if (!desktop) {
        showDropFeedback(previewNotice);
        return;
      }
      if (settings.localOnly) return;
      void hud.checkForUpdate()
        .then((st) => (updateState = st))
        .catch((err) => showDropFeedback(err instanceof Error ? err.message : String(err)));
    }}
    onInstallUpdate={() => {
      if (!desktop) {
        showDropFeedback(previewNotice);
        return;
      }
      if (settings.localOnly) return;
      void hud.installAppUpdate()
        .then((st) => (updateState = st))
        .catch((err) => showDropFeedback(err instanceof Error ? err.message : String(err)));
    }}
    onCancelUpdate={() => {
      if (!desktop) {
        showDropFeedback(previewNotice);
        return;
      }
      void hud.cancelAppUpdate()
        .then((st) => (updateState = st))
        .catch((err) => showDropFeedback(err instanceof Error ? err.message : String(err)));
    }}
    onListModels={desktop ? hud.listProviderModels : undefined}
    onSave={saveSettings}
    onSaveKey={saveProviderKey}
    onVerifyKey={desktop ? hud.verifyProviderKey : undefined}
    {...downloadControls}
    onRefreshLogs={() => void refreshLogs()}
    onClearLogs={() => {
      appLogs = [];
      if (desktop) {
        void hud.clearAppLogs().catch((err) => {
          showDropFeedback(err instanceof Error ? err.message : String(err));
          void refreshLogs();
        });
      }
    }}
    onCopyText={handleCopy}
    onOpenUrl={(url) => runDesktopAction(() => hud.openExternalUrl(url))}
    onTestRoute={desktop ? hud.testAiRoute : undefined}
    onSaveProfile={async (nextProfile) => {
      if (!desktop) throw new Error(previewNotice);
      await hud.saveCandidateProfile(nextProfile);
      profile = nextProfile;
    }}
    onResetDefaults={() =>
      runDesktopAction(() => hud.resetSettingsToDefaults().then((boot) => {
        applyBoot(boot);
      }))}
    onRestartOnboarding={() => runDesktopAction(() => hud.restartOnboarding())}
    onClose={() => runDesktopAction(() => hud.toggleSettings(false))}
    onQuit={() => runDesktopAction(() => hud.quitApp())}
  />
{:else}
  <Onboarding
    {controls}
    {settings}
    {whisperModels}
    {downloadProgress}
    {...downloadControls}
    {voiceShortcut}
    {stealth}
    {apiKeysConfigured}
    {githubStats}
    notice={dropFeedback}
    resetTick={onboardingResetTick}
    onSaveKey={saveProviderKey}
    onVerifyKey={desktop ? hud.verifyProviderKey : undefined}
    onOpenUrl={(url) => runDesktopAction(() => hud.openExternalUrl(url))}
    onFinish={(next) => runDesktopAction(() => hud.completeOnboarding(next))}
  />
{/if}
