import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWebview, type DragDropEvent } from '@tauri-apps/api/webview';
import type {
  AnswerInitPayload,
  BenchmarkResult,
  ProfileSelection,
  ShortcutStatus,
  ImageReview,
  ChatPreview,
  AppSettings,
  AppUpdateState,
  CandidateProfile,
  CaptureRect,
  ChatSession,
  ChatStorePayload,
  CustomAdvanced,
  GitHubRepoStats,
  HudVisibilitySnapshot,
  HudWindowLabel,
  LlmProviderId,
  LogEntry,
  ModelDownloadProgress,
  ProviderRoute,
  RouteTestReport,
  StealthStatus,
  StreamDelta,
  TranscriptLine,
  TyperStatusPayload,
  WhisperModelId,
  WhisperModelSpec,
} from '../lib/types';

export interface AppBootstrapPayload {
  paused?: boolean;
  storageWarning?: string | null;
  shortcutStatus?: ShortcutStatus[];
  voiceShortcut: string | null;
  os: string;
  settings: AppSettings;
  stealth: StealthStatus;
  visibility: HudVisibilitySnapshot;
  apiKeysConfigured: Record<string, boolean>;
  chats?: ChatSession[];
  activeChatId?: string;
  chatRevision?: number;
}

export const defaultSettings: AppSettings = {
  localOnly: false,
  imagePolicy: 'ask',
  shortcuts: {},
  codingLanguage: 'cpp',
  activeSkill: 'dsa',
  audioSourceMode: 'dual',
  sttEngine: 'local_whisper',
  whisperModel: 'small.q5_0',
  geminiLiveModel: 'gemini-3.5-transcribe-live',
  whisperLanguage: 'en',
  vadSilenceMs: 1800,
  liveCaptions: true,
  ocrPreferTextFastPath: true,
  liveWatchEnabled: false,
  liveWatchIntervalMs: 2500,
  stealth: {
    excludeFromCapture: true,
    nonActivating: true,
    opaqueMode: false,
    clickThrough: false,
    lockCursor: true,
    opacity: 0.94,
    evasionMode: true,
  },
  windowGapPx: 10,
  routes: [
    { provider: 'gemini', model: 'gemini-2.5-flash', enabled: true },
    { provider: 'groq', model: 'openai/gpt-oss-120b', enabled: false },
    { provider: 'openrouter', model: 'openrouter/auto', enabled: false },
    { provider: 'openai', model: 'gpt-4.1-mini', enabled: false },
    { provider: 'anthropic', model: 'claude-sonnet-4-20250514', enabled: false },
    {
      provider: 'ollama',
      model: 'qwen2.5-coder:7b',
      baseUrl: 'http://127.0.0.1:11434',
      enabled: false,
    },
    {
      provider: 'custom',
      model: 'llama-3.3-70b-instruct',
      baseUrl: 'https://api.example.com/v1',
      enabled: false,
    },
  ],
  typerWpm: 88,
  typerTrimIndent: true,
  typerDelaySecs: 5,
  typerTapEnabled: false,
  onboardingCompleted: false,
};

export function createHudClient(currentChat: () => string | null = () => null) {
  return {
    async bootstrap(): Promise<AppBootstrapPayload> {
      return invoke<AppBootstrapPayload>('get_app_state');
    },
    async getGitHubStats(): Promise<GitHubRepoStats | null> {
      return invoke<GitHubRepoStats | null>('get_github_repo_stats');
    },
    async updateSettings(next: AppSettings): Promise<StealthStatus> {
      return invoke<StealthStatus>('update_settings', { next });
    },
    async resetSettingsToDefaults(): Promise<AppBootstrapPayload> {
      return invoke<AppBootstrapPayload>('reset_settings_to_defaults');
    },
    async restartOnboarding(): Promise<void> {
      return invoke('restart_onboarding');
    },
    async setProviderApiKey(provider: string, apiKey: string): Promise<Record<string, boolean>> {
      return invoke<Record<string, boolean>>('set_provider_api_key', { provider, apiKey });
    },
    async removeProviderKey(provider: string): Promise<Record<string, boolean>> {
      return invoke('remove_provider_api_key', { provider });
    },
    async setPrivacyPause(paused: boolean): Promise<void> {
      return invoke('set_privacy_pause', { paused });
    },
    async retryChatSave(): Promise<void> {
      return invoke('retry_chat_save');
    },
    async setChatProfile(sessionId: string, fields: ProfileSelection): Promise<ChatStorePayload> {
      return invoke('set_chat_profile', { sessionId, fields });
    },
    async stopAnswer(requestId: string): Promise<void> {
      return invoke('stop_answer', { requestId });
    },
    async reviewImage(requestId: string, allow: boolean): Promise<void> {
      return invoke('review_image', { requestId, allow });
    },
    async previewChat(sessionId: string): Promise<ChatPreview> {
      return invoke('preview_chat_context', { sessionId });
    },
    async benchmarkVoice(modelId: WhisperModelId): Promise<BenchmarkResult> {
      return invoke('benchmark_voice_model', { modelId });
    },
    async setPillPopover(expanded: boolean): Promise<void> {
      return invoke('set_pill_popover', { expanded });
    },
    async setPillBanner(open: boolean): Promise<void> {
      return invoke('set_pill_banner', { open });
    },
    async openAnswerDeck(): Promise<void> {
      return invoke('open_answer_deck');
    },
    async closeAnswerDeck(): Promise<void> {
      return invoke('close_answer_deck');
    },
    async openSnipper(): Promise<void> {
      return invoke('open_snipper');
    },
    async closeSnipper(): Promise<void> {
      return invoke('close_snipper');
    },
    async toggleSettings(open?: boolean, tab?: string): Promise<void> {
      return invoke('toggle_settings_window', {
        open: open ?? null,
        tab: tab ?? null,
      });
    },
    async isSettingsShortcutRegistered(): Promise<boolean> {
      return invoke<boolean>('is_settings_shortcut_registered');
    },
    async toggleClickThrough(): Promise<StealthStatus> {
      return invoke<StealthStatus>('toggle_click_through');
    },
    async toggleVisibility(): Promise<unknown> {
      return invoke('toggle_hud_visibility');
    },
    async panicWipe(): Promise<unknown> {
      return invoke('panic_wipe_hud');
    },
    async setFocusUnlock(windowLabel: string, unlocked: boolean): Promise<StealthStatus> {
      return invoke<StealthStatus>('set_input_focus_unlock', { windowLabel, unlocked });
    },
    async completeOnboarding(next: AppSettings): Promise<void> {
      return invoke('complete_onboarding', { next });
    },
    async startListening(): Promise<void> {
      return invoke('start_listening');
    },
    async stopListening(): Promise<void> {
      return invoke('stop_listening');
    },
    async createChatSession(): Promise<ChatStorePayload> {
      return invoke<ChatStorePayload>('create_chat_session');
    },
    async selectChatSession(sessionId: string): Promise<ChatStorePayload> {
      return invoke<ChatStorePayload>('select_chat_session', { sessionId });
    },
    async deleteChatSession(sessionId: string): Promise<ChatStorePayload> {
      return invoke<ChatStorePayload>('delete_chat_session', { sessionId });
    },
    async clearHistory(): Promise<void> {
      return invoke('clear_session_history');
    },
    async captureAndSolve(
      rect?: CaptureRect,
      customPrompt?: string,
      skipIfUnchanged = false,
      sessionId = currentChat()
    ): Promise<unknown> {
      const requestId = crypto.randomUUID();
      return invoke('capture_and_solve', {
        requestId,
        rect: rect ?? null,
        customPrompt: customPrompt ?? null,
        skipIfUnchanged,
        sessionId,
      });
    },
    async askAiPrompt(
      prompt: string,
      source: 'chat' | 'voice' = 'chat'
    ): Promise<void> {
      const requestId = crypto.randomUUID();
      return invoke('ask_ai_prompt', {
        requestId,
        sessionId: currentChat(),
        prompt,
        source,
      });
    },
    async solveDroppedFile(path: string): Promise<void> {
      const requestId = crypto.randomUUID();
      return invoke('solve_dropped_file', { requestId, path, sessionId: currentChat() });
    },
    async readDroppedText(path: string): Promise<string> {
      return invoke<string>('read_dropped_text', { path });
    },
    async listWhisperModels(): Promise<WhisperModelSpec[]> {
      return invoke<WhisperModelSpec[]>('list_whisper_models');
    },
    async downloadWhisperModel(modelId: WhisperModelId): Promise<string> {
      return invoke<string>('download_whisper_model', { modelId });
    },
    async pauseWhisperDownload(): Promise<void> {
      return invoke('pause_whisper_download');
    },
    async resumeWhisperDownload(): Promise<void> {
      return invoke('resume_whisper_download');
    },
    async cancelWhisperDownload(): Promise<void> {
      return invoke('cancel_whisper_download');
    },
    async verifyProviderKey(
      provider: LlmProviderId,
      apiKey?: string,
      baseUrl?: string,
      advanced?: CustomAdvanced
    ): Promise<string> {
      return invoke<string>('verify_provider_key', {
        provider,
        apiKey: apiKey ?? null,
        baseUrl: baseUrl ?? null,
        advanced: advanced ?? null,
      });
    },
    /** Sends one short prompt through the route; throws with the reason and the address. */
    async testAiRoute(route: ProviderRoute, apiKey?: string): Promise<RouteTestReport> {
      return invoke<RouteTestReport>('test_ai_route', { route, apiKey: apiKey ?? null });
    },
    async getAppLogs(): Promise<LogEntry[]> {
      return invoke<LogEntry[]>('get_app_logs');
    },
    async clearAppLogs(): Promise<void> {
      return invoke('clear_app_logs');
    },
    async logFrontendEvent(level: string, source: string, message: string): Promise<void> {
      // The global rejection handler calls this too. Never turn a logging failure into a loop.
      await invoke('log_frontend_event', { level, source, message }).catch(() => {});
    },
    async openExternalUrl(url: string): Promise<void> {
      return invoke('open_external_url', { url });
    },
    /** Model ids that the provider lists for the typed or stored key; throws with the reason. */
    async listProviderModels(
      provider: LlmProviderId,
      apiKey?: string,
      baseUrl?: string,
      advanced?: CustomAdvanced
    ): Promise<string[]> {
      return invoke<string[]>('list_provider_models', {
        provider,
        apiKey: apiKey ?? null,
        baseUrl: baseUrl ?? null,
        advanced: advanced ?? null,
      });
    },
    async getCandidateProfile(): Promise<CandidateProfile> {
      return invoke<CandidateProfile>('get_candidate_profile');
    },
    async saveCandidateProfile(profile: CandidateProfile): Promise<void> {
      return invoke('save_candidate_profile', { profile });
    },
    async autoTypeText(text: string): Promise<void> {
      return invoke('auto_type_text', { text });
    },
    async pauseAutoType(): Promise<void> {
      return invoke('pause_auto_type');
    },
    async resumeAutoType(): Promise<void> {
      return invoke('resume_auto_type');
    },
    async cancelAutoType(): Promise<void> {
      return invoke('cancel_auto_type');
    },
    async startTapType(text: string): Promise<void> {
      return invoke('start_tap_type', { text });
    },
    async quitApp(): Promise<void> {
      return invoke('quit_app');
    },
    async getUpdateState(): Promise<AppUpdateState> {
      return invoke<AppUpdateState>('get_update_state');
    },
    async checkForUpdate(): Promise<AppUpdateState> {
      return invoke<AppUpdateState>('check_for_update');
    },
    async installAppUpdate(): Promise<AppUpdateState> {
      return invoke<AppUpdateState>('install_app_update');
    },
    async cancelAppUpdate(): Promise<AppUpdateState> {
      return invoke<AppUpdateState>('cancel_app_update');
    },
    onUpdateState(cb: (state: AppUpdateState) => void) {
      return listen<AppUpdateState>('hud:update-state', (e) => cb(e.payload));
    },
    onSettingsTab(cb: (tab: string) => void) {
      return listen<string>('hud:settings-tab', (e) => cb(e.payload));
    },
    onSettingsUpdated(cb: (settings: AppSettings) => void) {
      return listen<AppSettings>('hud:settings-updated', (e) => cb(e.payload));
    },
    onStealthChanged(cb: (stealth: StealthStatus) => void) {
      return listen<StealthStatus>('hud:stealth-changed', (e) => cb(e.payload));
    },
    onPrivacyPaused(cb: (paused: boolean) => void) {
      return listen<boolean>('hud:privacy-paused', (e) => cb(e.payload));
    },
    onStorageWarning(cb: (message: string | null) => void) {
      return listen<string | null>('hud:storage-warning', (e) => cb(e.payload));
    },
    onShortcutsChanged(cb: (status: ShortcutStatus[]) => void) {
      return listen<ShortcutStatus[]>('hud:shortcuts-changed', (e) => cb(e.payload));
    },
    onImageReview(cb: (review: ImageReview) => void) {
      return listen<ImageReview>('hud:image-review', (e) => cb(e.payload));
    },
    onReviewClosed(cb: (requestId: string) => void) {
      return listen<string>('hud:image-review-closed', (e) => cb(e.payload));
    },
    onWatchSkipped(cb: () => void) {
      return listen('hud:watch-image-skipped', cb);
    },
    onAudioOverload(cb: (message: string) => void) {
      return listen<string>('hud:audio-overload', (e) => cb(e.payload));
    },
    onProfileChanged(cb: () => void) {
      return listen('hud:profile-changed', cb);
    },
    onKeysUpdated(cb: (keys: Record<string, boolean>) => void) {
      return listen<Record<string, boolean>>('hud:keys-updated', (e) => cb(e.payload));
    },
    onAnswerInit(cb: (payload: AnswerInitPayload) => void) {
      return listen<AnswerInitPayload>('hud:answer-init', (e) => cb(e.payload));
    },
    onAnswerDelta(cb: (delta: StreamDelta) => void) {
      return listen<StreamDelta>('hud:answer-delta', (e) => cb(e.payload));
    },
    onTranscriptLine(cb: (line: TranscriptLine) => void) {
      return listen<TranscriptLine>('hud:transcript-line', (e) => cb(e.payload));
    },
    onShortcutSnap(cb: () => void) {
      return listen('hud:shortcut-snap', () => cb());
    },
    onShortcutMic(cb: () => void) {
      return listen('hud:shortcut-mic', () => cb());
    },
    onPanicWipe(cb: () => void) {
      return listen('hud:panic-wipe', () => cb());
    },
    onCollapsePopovers(cb: () => void) {
      return listen('hud:collapse-popovers', () => cb());
    },
    onTyperState(cb: (payload: TyperStatusPayload) => void) {
      return listen<TyperStatusPayload>('hud:typer-state', (e) => cb(e.payload));
    },
    onSnipperOpened(cb: () => void) {
      return listen('hud:snipper-opened', () => cb());
    },
    onListeningChanged(cb: (listening: boolean) => void) {
      return listen<boolean>('hud:listening-changed', (e) => cb(e.payload));
    },
    onAudioError(cb: (message: string) => void) {
      return listen<string>('hud:audio-error', (e) => cb(e.payload));
    },
    onVisibilityChanged(cb: (snap: HudVisibilitySnapshot) => void) {
      return listen<HudVisibilitySnapshot>('hud:visibility-changed', (e) => cb(e.payload));
    },
    onVoiceModelProgress(target: HudWindowLabel, cb: (progress: ModelDownloadProgress) => void) {
      // The backend targets Setup and Preferences individually. An untargeted listener
      // would receive both events in every window.
      return listen<ModelDownloadProgress>('hud:voice-model-progress', (e) => cb(e.payload), { target });
    },
    onWhisperModelsUpdated(cb: (models: WhisperModelSpec[]) => void) {
      return listen<WhisperModelSpec[]>('hud:whisper-models-updated', (e) => cb(e.payload));
    },
    onFeatureError(cb: (message: string) => void) {
      return listen<string>('hud:feature-error', (e) => cb(e.payload));
    },
    onHistoryCleared(cb: () => void) {
      return listen('hud:history-cleared', () => cb());
    },
    onChatsUpdated(cb: (payload: ChatStorePayload) => void) {
      return listen<ChatStorePayload>('hud:chats-updated', (e) => cb(e.payload));
    },
    onFocusFollowup(cb: () => void) {
      return listen('hud:focus-followup', () => cb());
    },
    onOnboardingReset(cb: () => void) {
      return listen('hud:onboarding-reset', () => cb());
    },
    onDragDrop(cb: (payload: DragDropEvent) => void) {
      return getCurrentWebview().onDragDropEvent((event) => cb(event.payload));
    },
  };
}
