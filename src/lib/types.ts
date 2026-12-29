export type HudWindowLabel = 'pill' | 'answer' | 'snipper' | 'settings' | 'onboarding';

export type AudioSourceMode = 'mic' | 'loopback' | 'dual';

export type LlmProviderId =
  | 'gemini'
  | 'groq'
  | 'openrouter'
  | 'openai'
  | 'anthropic'
  | 'ollama'
  | 'custom';

export type SttEngineMode =
  | 'local_whisper'
  | 'groq_whisper'
  | 'deepgram'
  | 'azure_rest'
  | 'gemini_live';

export type WhisperModelId =
  | 'base.en.q5_1'
  | 'small.q5_0'
  | 'large-v3-turbo-q5_0'
  | 'nemotron-streaming-en-0.6b';

export interface StealthConfig {
  excludeFromCapture: boolean;
  nonActivating: boolean;
  opaqueMode: boolean;
  clickThrough: boolean;
  lockCursor: boolean;
  opacity: number;
  evasionMode: boolean;
}

export interface StealthStatus {
  captureExcluded: boolean;
  nonActivating: boolean;
  layeredStripped: boolean;
  summary: string;
}

export interface HudVisibilitySnapshot {
  hudVisible: boolean;
  answerOpen: boolean;
  settingsOpen: boolean;
  snipperOpen: boolean;
  onboardingOpen: boolean;
  focusUnlocked: boolean;
}

export interface PlatformInfo {
  os: string;
  stealth: StealthStatus;
}

export interface CodingLanguageMeta {
  id: string;
  label: string;
  shortLabel: string;
  shikiLang: string;
}

export interface SkillMeta {
  id: string;
  name: string;
  shortLabel: string;
  description: string;
  requiresCodeLanguage?: boolean;
}

export interface ProviderRoute {
  provider: LlmProviderId;
  model: string;
  baseUrl?: string;
  enabled: boolean;
  /** Custom route only. Absent means the defaults. */
  advanced?: CustomAdvanced;
}

/** How the Custom route sends the stored API key. */
export type CustomKeyHeader = 'bearer' | 'header' | 'none';

/** One extra header for the Custom Base URL. */
export interface CustomHeader {
  name: string;
  value: string;
}

/**
 * Advanced request options of the Custom route. They change only the requests to the Custom
 * Base URL and are saved in settings protected for this Windows user; the API key stays in the
 * credential store.
 */
export interface CustomAdvanced {
  /** The tool name that goes in the User-Agent header; '' sends no User-Agent. */
  userAgent: string;
  keyHeader: CustomKeyHeader;
  /** Header name for the key when `keyHeader` is 'header'. */
  keyHeaderName: string;
  extraHeaders: CustomHeader[];
  /** A JSON object whose fields go at the top level of each chat request; '' for none. */
  extraBody: string;
  /** Seconds to wait for an answer; null or absent keeps the default timeouts. */
  timeoutSecs?: number | null;
}

/** Reply of one short test prompt sent through a route. */
export interface RouteTestReport {
  reply: string;
  elapsedMs: number;
}

export interface AnswerEntry {
  id: string;
  prompt: string;
  source: 'screen' | 'snip' | 'voice' | 'chat';
  skillId: string;
  provider?: string;
  model?: string;
  latencyMs?: number;
  ocrElapsedMs?: number;
  content: string;
  streaming: boolean;
  error?: string;
  createdAt: number;
}

export interface ChatSession {
  profileFields?: ProfileSelection;
  id: string;
  title: string;
  createdAt: number;
  updatedAt: number;
  entries: AnswerEntry[];
}

export interface ChatStorePayload {
  revision?: number;
  sessions: ChatSession[];
  activeSessionId: string;
}

export interface GitHubRepoStats {
  stars: number;
  downloads: number;
  forks: number;
  repoUrl: string;
}

export interface TranscriptLine {
  id: string;
  speaker: 'you' | 'interviewer';
  text: string;
  timestamp: number;
  isFinal: boolean;
}

export interface StreamDelta {
  sessionId?: string;
  requestId: string;
  kind: 'start' | 'chunk' | 'done' | 'error';
  provider?: string;
  model?: string;
  text?: string;
  error?: string;
  latencyMs?: number;
}

export interface BenchmarkResult {
  modelId: WhisperModelId;
  sample: string;
  reference: string;
  transcript: string;
  cpu: string;
  language: string;
  liveCaptions: boolean;
  durationMs: number;
  warmUpMs: number;
  captionMs: number | null;
  updates: number;
  finalMs: number;
  wordErrorRate: number;
}

export interface ChatPreview {
  destinations: string[];
  history: { role: string; text: string }[];
  system: string;
}

export interface WhisperModelSpec {
  repairFiles?: string[];
  id: WhisperModelId;
  filename: string;
  url: string;
  approxMb: number;
  installed: boolean;
  /** Extra facts shown under the model, for example its language and license. */
  note?: string | null;
}

export interface ModelDownloadProgress {
  modelId: WhisperModelId;
  downloadedBytes: number;
  totalBytes?: number;
  percent: number;
  done: boolean;
  status: 'downloading' | 'verifying' | 'paused' | 'cancelled' | 'error' | 'done';
  error?: string | null;
}

export interface LogEntry {
  id: number;
  timestampMs: number;
  level: string;
  source: string;
  message: string;
}

export type ProfileSelection = Record<keyof CandidateProfile, boolean>;

export interface CandidateProfile {
  resumeSummary: string;
  targetRole: string;
  jobDescription: string;
}

export interface CaptureRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface AnswerInitPayload {
  sessionId?: string;
  requestId: string;
  prompt: string;
  source: 'screen' | 'snip' | 'voice' | 'chat';
  skillId: string;
  ocrElapsedMs?: number;
}

export interface TyperStatusPayload {
  state: 'idle' | 'countdown' | 'typing' | 'paused' | 'tap' | 'done' | 'cancelled';
  typedChars: number;
  totalChars: number;
  remainingSecs?: number | null;
}

export type AppUpdateStatus =
  | 'disabled'
  | 'idle'
  | 'checking'
  | 'available'
  | 'up_to_date'
  | 'downloading'
  | 'installing'
  | 'error';

export interface AppUpdateState {
  currentVersion: string;
  status: AppUpdateStatus;
  availableVersion?: string | null;
  releaseNotes?: string | null;
  pubDate?: string | null;
  downloadedBytes: number;
  totalBytes?: number | null;
  percent: number;
  error?: string | null;
  canCancel: boolean;
}

export type ImagePolicy = 'ask' | 'text_only' | 'allow';
export interface ShortcutStatus {
  id: string;
  requested: string;
  registered: string | null;
  error?: string | null;
}

export interface ImageReview {
  requestId: string;
  reviewToken?: string;
  sessionId: string;
  image: string;
  destinations: string[];
  profile: CandidateProfile;
  prompt: string;
}

export interface AppSettings {
  localOnly: boolean;
  imagePolicy: ImagePolicy;
  shortcuts: Record<string,string>;
  codingLanguage: string;
  activeSkill: string;
  audioSourceMode: AudioSourceMode;
  sttEngine: SttEngineMode;
  whisperModel: WhisperModelId;
  /** Live API model for the Gemini Live voice engine. */
  geminiLiveModel: string;
  whisperLanguage: string;
  vadSilenceMs: number;
  liveCaptions: boolean;
  /** Auto-send final speech-to-text turns to AI without clicking Answer or pressing Enter. */
  voiceAutoSend: boolean;
  ocrPreferTextFastPath: boolean;
  liveWatchEnabled: boolean;
  liveWatchIntervalMs: number;
  stealth: StealthConfig;
  windowGapPx: number;
  routes: ProviderRoute[];
  typerWpm: number;
  typerTrimIndent: boolean;
  typerDelaySecs: number;
  typerTapEnabled: boolean;
  onboardingCompleted: boolean;
  settingsRevision?: number;
}
