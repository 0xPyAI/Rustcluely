import { describe, expect, it } from 'vitest';
import {
  MAX_EXTRA_BODY_BYTES,
  MAX_EXTRA_HEADERS,
  MAX_HEADER_VALUE_CHARS,
  defaultCustomAdvanced,
  firstCustomAdvancedError,
  isDefaultCustomAdvanced,
  normalizeCustomAdvanced,
  parseTimeoutInput,
  toolNameHint,
  trimLikeRust,
  validateCustomAdvanced,
} from './customAdvanced';
import type { CustomAdvanced } from './types';

function advanced(changes: Partial<CustomAdvanced>): CustomAdvanced {
  return { ...defaultCustomAdvanced(), ...changes };
}

function headers(...rows: [string, string][]): CustomAdvanced {
  return advanced({ extraHeaders: rows.map(([name, value]) => ({ name, value })) });
}

describe('custom route advanced values', () => {
  it('accepts the defaults and settings without advanced values', () => {
    expect(firstCustomAdvancedError(validateCustomAdvanced(defaultCustomAdvanced()))).toBeNull();
    expect(firstCustomAdvancedError(validateCustomAdvanced(undefined))).toBeNull();
    expect(isDefaultCustomAdvanced(undefined)).toBe(true);
    expect(isDefaultCustomAdvanced({ keyHeader: 'bearer' })).toBe(true);
    expect(isDefaultCustomAdvanced({ timeoutSecs: 30 })).toBe(false);
    expect(isDefaultCustomAdvanced({ userAgent: '' })).toBe(true);
    expect(isDefaultCustomAdvanced({ userAgent: 'my-app/1.0' })).toBe(false);
    expect(normalizeCustomAdvanced({ keyHeader: 'none' }).userAgent).toBe('');
    expect(normalizeCustomAdvanced({ extraHeaders: [{ name: 'X-Name' } as never] }).extraHeaders).toEqual([
      { name: 'X-Name', value: '' },
    ]);
  });

  it('checks the tool name like a header value', () => {
    for (const ok of ['', '   ', 'my-app/1.0', ' my-app/1.0 ', 'my\tapp', 'app \u00e9', 'v'.repeat(MAX_HEADER_VALUE_CHARS)]) {
      expect(validateCustomAdvanced(advanced({ userAgent: ok })).userAgent).toBeUndefined();
    }
    // An emoji is one character, as in Rust.
    expect(validateCustomAdvanced(advanced({ userAgent: '\u{1F600}'.repeat(MAX_HEADER_VALUE_CHARS) })).userAgent).toBeUndefined();
    for (const bad of ['my-app\r\nX-Other: b', 'my-app\nb', 'my-app\u007f', 'my-app\ud800']) {
      const problem = validateCustomAdvanced(advanced({ userAgent: bad })).userAgent;
      expect(problem).toMatch(/tool name has a character that a header cannot have/);
      expect(problem).not.toContain('my-app');
    }
    expect(validateCustomAdvanced(advanced({ userAgent: 'v'.repeat(MAX_HEADER_VALUE_CHARS + 1) })).userAgent).toMatch(
      /tool name is longer than 4096/,
    );
  });

  it('refuses User-Agent as an extra header and as the key header', () => {
    for (const name of ['User-Agent', 'user-agent', ' USER-AGENT ']) {
      const problem = validateCustomAdvanced(headers([name, 'my-app/1.0'])).headers[0];
      expect(problem).toMatch(/cannot be an extra header\. Use the Tool name field\./);
      expect(problem).not.toContain('my-app');
    }
    expect(validateCustomAdvanced(advanced({ keyHeader: 'header', keyHeaderName: 'User-Agent' })).keyHeaderName).toMatch(
      /The key cannot go in User-Agent/,
    );
  });

  it('says what the app sends as the tool name', () => {
    expect(toolNameHint('')).toBe('The app sends no tool name now. Type a name to send it in the User-Agent header.');
    expect(toolNameHint('  ')).toBe('The app sends no tool name now. Type a name to send it in the User-Agent header.');
    expect(toolNameHint(' my-app/1.0 ')).toBe('Sent as: User-Agent: my-app/1.0');
  });

  it('needs a valid name for the key header', () => {
    expect(validateCustomAdvanced(advanced({ keyHeader: 'header' })).keyHeaderName).toMatch(/Enter the name/);
    expect(validateCustomAdvanced(advanced({ keyHeader: 'header', keyHeaderName: 'Bad Name' })).keyHeaderName).toMatch(
      /not a valid header name/,
    );
    expect(validateCustomAdvanced(advanced({ keyHeader: 'header', keyHeaderName: 'Host' })).keyHeaderName).toMatch(
      /set by the app/,
    );
    expect(validateCustomAdvanced(advanced({ keyHeader: 'header', keyHeaderName: ' Key-Name ' })).keyHeaderName).toBeUndefined();
    // The name is not used in the other modes.
    expect(validateCustomAdvanced(advanced({ keyHeader: 'none', keyHeaderName: 'Bad Name' })).keyHeaderName).toBeUndefined();
  });

  it('refuses bad extra header rows and marks the row', () => {
    const cases: [CustomAdvanced, RegExp][] = [
      [headers(['', 'value']), /Extra header 1 has no name/],
      [headers(['Bad Name', 'v']), /not a valid header name/],
      [headers(['X-Bad:', 'v']), /not a valid header name/],
      [headers(['X-Name', 'a\r\nX-Other: b']), /line break/],
      [headers(['X-Name', 'a\nb']), /line break/],
      [headers(['X-Name', 'a\u007f']), /line break/],
      [headers(['X-Name', 'a\ud800']), /line break/],
      [headers(['X-Name', 'x'.repeat(MAX_HEADER_VALUE_CHARS + 1)]), /longer than 4096/],
      [headers(['Authorization', 'v']), /is the key header/],
    ];
    for (const [value, expected] of cases) {
      const errors = validateCustomAdvanced(value);
      expect(errors.headers[0]).toMatch(expected);
      expect(errors.headers[0]).not.toContain('X-Other');
    }
    for (const reserved of ['Host', 'content-length', 'Transfer-Encoding', 'Connection', 'Content-Type']) {
      expect(validateCustomAdvanced(headers([reserved, 'v'])).headers[0]).toMatch(/set by the app/);
    }
    const duplicate = validateCustomAdvanced(headers(['X-Name', '1'], ['x-name', '2']));
    expect(duplicate.headers).toEqual([undefined, expect.stringMatching(/more than once/)]);
  });

  it('allows tabs, empty values and the limits themselves', () => {
    const errors = validateCustomAdvanced(
      headers(['X-Tab', 'a\tb'], ['X-Empty', ''], ['X-Long', 'v'.repeat(MAX_HEADER_VALUE_CHARS)]),
    );
    expect(firstCustomAdvancedError(errors)).toBeNull();
    // An emoji is one character, as in Rust, though it is 2 UTF-16 units.
    expect(validateCustomAdvanced(headers(['X-Emoji', '\u{1F600}'.repeat(MAX_HEADER_VALUE_CHARS)])).headers[0]).toBeUndefined();
    const full = Array.from({ length: MAX_EXTRA_HEADERS }, (_, i): [string, string] => [`X-H${i}`, 'v']);
    expect(validateCustomAdvanced(headers(...full)).headerList).toBeUndefined();
    const tooMany = [...full, ['X-More', 'v'] as [string, string]];
    expect(validateCustomAdvanced(headers(...tooMany)).headerList).toMatch(/at most 20/);
  });

  it('refuses Authorization as an extra header only while it carries the key', () => {
    const named = advanced({ keyHeader: 'header', keyHeaderName: 'Key-Name', extraHeaders: [{ name: 'KEY-NAME', value: 'v' }] });
    expect(validateCustomAdvanced(named).headers[0]).toMatch(/is the key header/);
    for (const keyHeader of ['header', 'none'] as const) {
      const value = advanced({ keyHeader, keyHeaderName: 'Key-Name', extraHeaders: [{ name: 'Authorization', value: 'v' }] });
      expect(firstCustomAdvancedError(validateCustomAdvanced(value))).toBeNull();
    }
  });

  it('accepts an extra body that is a small JSON object', () => {
    for (const body of ['', '  \n', '{}', '{"temperature": 0.7, "nested": {"a": [1, 2]}}', '{"Model": "x"}']) {
      expect(validateCustomAdvanced(advanced({ extraBody: body })).extraBody).toBeUndefined();
    }
  });

  it('refuses an extra body that Rust would refuse', () => {
    const cases: [string, RegExp][] = [
      ['{"model": "other"}', /cannot set model/],
      ['{"messages": []}', /cannot set messages/],
      ['{"stream": false}', /cannot set stream/],
      ['[1, 2]', /JSON object/],
      ['"text"', /JSON object/],
      ['null', /JSON object/],
      ['{not json}', /not valid JSON/],
      ['{"a": 1,}', /not valid JSON/],
      [`{"pad": "${'x'.repeat(MAX_EXTRA_BODY_BYTES)}"}`, /larger than 16 KB/],
      ['{"big": 1e400}', /too large/],
      ['{"bad": "\\ud800"}', /broken/],
      [`${'{"a":'.repeat(101)}1${'}'.repeat(101)}`, /nested levels/],
    ];
    for (const [body, expected] of cases) {
      expect(validateCustomAdvanced(advanced({ extraBody: body })).extraBody).toMatch(expected);
    }
    // The size counts bytes, not characters.
    const multiByte = `{"pad": "${'\u00e9'.repeat(MAX_EXTRA_BODY_BYTES / 2)}"}`;
    expect(validateCustomAdvanced(advanced({ extraBody: multiByte })).extraBody).toMatch(/16 KB/);
  });

  it('accepts a response wait of 5 to 600 whole seconds, or none', () => {
    for (const ok of [null, undefined, 5, 30, 600]) {
      expect(validateCustomAdvanced(advanced({ timeoutSecs: ok })).timeoutSecs).toBeUndefined();
    }
    for (const bad of [0, 4, 601, 2.5, Number.NaN]) {
      expect(validateCustomAdvanced(advanced({ timeoutSecs: bad })).timeoutSecs).toMatch(/5 to 600/);
    }
    expect(parseTimeoutInput('')).toBeNull();
    expect(parseTimeoutInput(' 30 ')).toBe(30);
    expect(Number.isNaN(parseTimeoutInput('abc'))).toBe(true);
  });

  it('trims like Rust before it checks', () => {
    expect(trimLikeRust('\u00a0 X-Name \u3000')).toBe('X-Name');
    expect(trimLikeRust('\ufeffX')).toBe('\ufeffX');
    expect(validateCustomAdvanced(headers(['\ufeffX-Name', 'v'])).headers[0]).toMatch(/not a valid header name/);
  });

  it('gives the first problem in the order of the form', () => {
    const errors = validateCustomAdvanced(
      advanced({ keyHeader: 'header', extraBody: '[1]', timeoutSecs: 1, extraHeaders: [{ name: '', value: '' }] }),
    );
    expect(firstCustomAdvancedError(errors)).toMatch(/Enter the name of the key header/);
    // The tool name is the first row of the form.
    const withToolName = validateCustomAdvanced(advanced({ userAgent: 'a\nb', keyHeader: 'header' }));
    expect(firstCustomAdvancedError(withToolName)).toMatch(/tool name has a character/);
  });
});
