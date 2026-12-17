import type { CustomAdvanced } from './types';

// The same rules as src-tauri/src/ai/custom_request.rs, which checks again on save and before
// each request. These checks give feedback while the user types; keep the two in step.

export const MAX_EXTRA_HEADERS = 20;
export const MAX_HEADER_VALUE_CHARS = 4096;
export const MAX_EXTRA_BODY_BYTES = 16 * 1024;
export const MIN_TIMEOUT_SECS = 5;
export const MAX_TIMEOUT_SECS = 600;

/** Headers that the HTTP client or the app sets. */
const RESERVED_HEADERS = ['host', 'content-length', 'transfer-encoding', 'connection', 'content-type'];
/** The tool name has its own field, so this name is refused as an extra header or key header. */
const USER_AGENT = 'user-agent';
/** Chat fields that the app sets. */
const RESERVED_BODY_KEYS = ['model', 'messages', 'stream'];
/** Token characters of an HTTP header name (RFC 9110), as the Rust `http` crate accepts them. */
const HEADER_NAME = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;
/** The longest header name that the Rust `http` crate accepts. */
const MAX_HEADER_NAME_CHARS = 65535;
/** Characters that a header value cannot have: control characters other than tab, and DEL. */
const BAD_VALUE_CHAR = /[\u0000-\u0008\u000a-\u001f\u007f]/;
/** Lone UTF-16 surrogates. The Rust JSON parser refuses them. */
const LONE_SURROGATE = /[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/;
/** The Rust JSON parser stops at 128 levels; stay below it. */
const MAX_BODY_DEPTH = 100;
/** Unicode White_Space, which Rust's `str::trim` removes (JavaScript's trim differs a little). */
const EDGE_SPACE =
  /^[\t-\r \u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+|[\t-\r \u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+$/g;

export interface CustomAdvancedErrors {
  userAgent?: string;
  keyHeaderName?: string;
  /** One entry per extra header row: the problem of the row, or undefined. */
  headers: (string | undefined)[];
  /** A problem of the list as a whole, for example too many rows. */
  headerList?: string;
  extraBody?: string;
  timeoutSecs?: string;
}

export function trimLikeRust(text: string): string {
  return text.replace(EDGE_SPACE, '');
}

export function defaultCustomAdvanced(): CustomAdvanced {
  return { userAgent: '', keyHeader: 'bearer', keyHeaderName: '', extraHeaders: [], extraBody: '', timeoutSecs: null };
}

/** Gives every field a value; settings without Advanced values get the defaults. */
export function normalizeCustomAdvanced(value?: Partial<CustomAdvanced> | null): CustomAdvanced {
  return {
    userAgent: value?.userAgent ?? '',
    keyHeader: value?.keyHeader ?? 'bearer',
    keyHeaderName: value?.keyHeaderName ?? '',
    extraHeaders: (value?.extraHeaders ?? []).map((h) => ({ name: h?.name ?? '', value: h?.value ?? '' })),
    extraBody: value?.extraBody ?? '',
    timeoutSecs: value?.timeoutSecs ?? null,
  };
}

/** True when nothing differs from the defaults (the app then leaves it out of settings.json). */
export function isDefaultCustomAdvanced(value?: Partial<CustomAdvanced> | null): boolean {
  return JSON.stringify(normalizeCustomAdvanced(value)) === JSON.stringify(defaultCustomAdvanced());
}

/** The line under the Tool name field: what the app sends in the User-Agent header. */
export function toolNameHint(userAgent: string): string {
  const name = trimLikeRust(userAgent);
  return name
    ? `Sent as: User-Agent: ${name}`
    : 'The app sends no tool name now. Type a name to send it in the User-Agent header.';
}

/** Reads the response wait field: empty means the default (null). */
export function parseTimeoutInput(text: string): number | null {
  const trimmed = text.trim();
  return trimmed === '' ? null : Number(trimmed);
}

/** A header name for a message: at most 64 characters. */
function shown(name: string): string {
  return name.length > 64 ? `${name.slice(0, 64)}...` : name;
}

function headerNameProblem(name: string): string | undefined {
  if (!HEADER_NAME.test(name) || name.length > MAX_HEADER_NAME_CHARS) {
    return `${shown(name)} is not a valid header name.`;
  }
  if (RESERVED_HEADERS.includes(name.toLowerCase())) {
    return `${shown(name)} is set by the app and cannot be changed here.`;
  }
  return undefined;
}

function jsonValueProblem(value: unknown, depth: number): string | undefined {
  if (depth > MAX_BODY_DEPTH) return 'The extra body has too many nested levels.';
  if (typeof value === 'number' && !Number.isFinite(value)) {
    return 'The extra body has a number that is too large.';
  }
  if (typeof value === 'string' && LONE_SURROGATE.test(value)) {
    return 'The extra body has a broken \\u escape.';
  }
  if (value !== null && typeof value === 'object') {
    for (const [key, item] of Object.entries(value)) {
      if (LONE_SURROGATE.test(key)) return 'The extra body has a broken \\u escape.';
      const problem = jsonValueProblem(item, depth + 1);
      if (problem) return problem;
    }
  }
  return undefined;
}

function extraBodyProblem(text: string): string | undefined {
  const body = trimLikeRust(text);
  if (!body) return undefined;
  if (new TextEncoder().encode(body).length > MAX_EXTRA_BODY_BYTES) {
    return 'The extra body is larger than 16 KB.';
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(body);
  } catch {
    // The parser message can quote the text, so it is not shown.
    return 'The extra body is not valid JSON.';
  }
  if (parsed === null || typeof parsed !== 'object' || Array.isArray(parsed)) {
    return 'The extra body must be a JSON object, in braces { }.';
  }
  const reserved = RESERVED_BODY_KEYS.find((key) => Object.prototype.hasOwnProperty.call(parsed, key));
  if (reserved) return `The extra body cannot set ${reserved}, because the app sets it.`;
  return jsonValueProblem(parsed, 1);
}

/** Checks the Advanced values of the Custom route. Each field gets its own message. */
export function validateCustomAdvanced(value: Partial<CustomAdvanced> | null | undefined): CustomAdvancedErrors {
  const advanced = normalizeCustomAdvanced(value);
  const errors: CustomAdvancedErrors = { headers: advanced.extraHeaders.map(() => undefined) };

  const toolName = trimLikeRust(advanced.userAgent);
  if ([...toolName].length > MAX_HEADER_VALUE_CHARS) {
    errors.userAgent = `The tool name is longer than ${MAX_HEADER_VALUE_CHARS} characters.`;
  } else if (BAD_VALUE_CHAR.test(toolName) || LONE_SURROGATE.test(toolName)) {
    errors.userAgent = 'The tool name has a character that a header cannot have, for example a line break.';
  }

  let activeKeyHeader: string | null = null;
  if (advanced.keyHeader === 'bearer') {
    activeKeyHeader = 'authorization';
  } else if (advanced.keyHeader === 'header') {
    const name = trimLikeRust(advanced.keyHeaderName);
    let problem = name
      ? headerNameProblem(name)
      : 'Enter the name of the key header, or choose another key header.';
    if (!problem && name.toLowerCase() === USER_AGENT) {
      problem = 'The key cannot go in User-Agent. Choose another key header name.';
    }
    if (problem) errors.keyHeaderName = problem;
    else activeKeyHeader = name.toLowerCase();
  }

  if (advanced.extraHeaders.length > MAX_EXTRA_HEADERS) {
    errors.headerList = `Use at most ${MAX_EXTRA_HEADERS} extra headers.`;
  }
  const seen = new Set<string>();
  advanced.extraHeaders.forEach((header, index) => {
    const name = trimLikeRust(header.name);
    let problem = name
      ? headerNameProblem(name)
      : `Extra header ${index + 1} has no name. Enter a name or remove the row.`;
    if (!problem) {
      const lower = name.toLowerCase();
      if (lower === USER_AGENT) {
        problem = `${shown(name)} cannot be an extra header. Use the Tool name field.`;
      } else if (lower === activeKeyHeader) {
        problem = `${shown(name)} is the key header. Remove it from the extra headers or choose another key header.`;
      } else if (seen.has(lower)) {
        problem = `${shown(name)} is in the extra headers more than once.`;
      }
      seen.add(lower);
    }
    if (!problem) {
      const headerValue = trimLikeRust(header.value);
      if ([...headerValue].length > MAX_HEADER_VALUE_CHARS) {
        problem = `The value of ${shown(name)} is longer than ${MAX_HEADER_VALUE_CHARS} characters.`;
      } else if (BAD_VALUE_CHAR.test(headerValue) || LONE_SURROGATE.test(headerValue)) {
        problem = `The value of ${shown(name)} has a character that a header cannot have, for example a line break.`;
      }
    }
    errors.headers[index] = problem;
  });

  errors.extraBody = extraBodyProblem(advanced.extraBody);

  const wait = advanced.timeoutSecs;
  if (wait !== null && wait !== undefined) {
    if (!Number.isInteger(wait) || wait < MIN_TIMEOUT_SECS || wait > MAX_TIMEOUT_SECS) {
      errors.timeoutSecs = `Enter ${MIN_TIMEOUT_SECS} to ${MAX_TIMEOUT_SECS} whole seconds, or leave it empty for the default.`;
    }
  }
  return errors;
}

/** The first problem, or null when the values can be saved. */
export function firstCustomAdvancedError(errors: CustomAdvancedErrors): string | null {
  return (
    errors.userAgent ??
    errors.keyHeaderName ??
    errors.headerList ??
    errors.headers.find((problem) => problem !== undefined) ??
    errors.extraBody ??
    errors.timeoutSecs ??
    null
  );
}
