// @vitest-environment node
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { updateConfig } from './update-config.mjs';

const read = (path) => readFileSync(new URL('../' + path, import.meta.url), 'utf8');
const pkg = JSON.parse(read('package.json'));
const config = JSON.parse(read('src-tauri/tauri.conf.json'));

it('uses one product identity across Windows, Cargo and npm', () => {
  const lock = JSON.parse(read('package-lock.json'));
  const cargo = read('src-tauri/Cargo.toml');
  expect(pkg.name).toBe('rustcluely');
  expect(config.productName).toBe('Rustcluely');
  expect(config.identifier).toBe('io.github.0xpyai.rustcluely');
  expect(config.bundle.publisher).toBe(pkg.author);
  for (const window of config.app.windows) expect(window.title).toMatch(/^Rustcluely\b/);
  for (const manifest of [config, lock, lock.packages['']]) {
    expect(manifest.version).toBe(pkg.version);
  }
  for (const key of ['name', 'version', 'license']) {
    expect(cargo).toContain(key + ' = "' + pkg[key] + '"');
  }
  expect(read('src-tauri/Cargo.lock').replaceAll('\r\n', '\n')).toContain(
    'name = "' + pkg.name + '"\nversion = "' + pkg.version + '"'
  );
});

it('keeps the offline sample, attribution and Windows packages in sync', () => {
  const audio = readFileSync(new URL('../src-tauri/samples/1272-128104-0000.pcm', import.meta.url));
  const filename = 'LibriSpeech-NOTICE.txt';
  const notice = read('src-tauri/samples/' + filename);
  expect(notice).toContain(createHash('sha256').update(audio).digest('hex'));
  expect(notice).toContain('https://creativecommons.org/licenses/by/4.0/');
  expect(read('scripts/package-windows.ps1')).toContain(filename);
  const hooks = read('src-tauri/windows/hooks.nsh');
  expect(hooks.split(/\r?\n/).some(line => line.trim().startsWith('File ') && line.includes(filename))).toBe(true);
  expect(hooks.split(/\r?\n/).some(line => line.trim().startsWith('Delete ') && line.includes(filename))).toBe(true);
});

describe('packaging and vendor hygiene', () => {
  it('renames the undecorated resize helper window title', () => {
    const src = read('src-tauri/vendor/tauri-runtime-wry/src/undecorated_resizing.rs');
    expect(src).toContain('"HostResizeBorders"');
    expect(src).not.toContain('TAURI_DRAG_RESIZE_WINDOW');
  });

  it('keeps neutral install marker, preuninstall hook and launcher process checks', () => {
    const hooks = read('src-tauri/windows/hooks.nsh');
    expect(hooks).toContain('Software\\RuntimeHost');
    expect(hooks).toContain('NSIS_HOOK_PREUNINSTALL');
    expect(hooks).toContain('CheckIfAppIsRunning "$INSTDIR\\HostLauncher.exe"');
  });

  it('ignores spike build target directories', () => {
    expect(read('.gitignore').split(/\r?\n/)).toContain('spikes/**/target/');
  });
});

describe('desktop updates', () => {
  const signing = {
    TAURI_SIGNING_PRIVATE_KEY: 'private-test-value',
    TAURI_SIGNING_PUBLIC_KEY: 'public-test-value',
    RUSTCLUELY_REPOSITORY: 'example/app',
  };

  it('leaves the local build independent of any release feed', () => {
    expect(updateConfig({})).toBeNull();
    expect(updateConfig({ RUSTCLUELY_REPOSITORY: 'example/app' })).toBeNull();
    expect(config.bundle.createUpdaterArtifacts).toBe(false);
    expect(config.plugins?.updater).toBeUndefined();
  });

  it('includes only the public key and the selected release feed in signed builds', () => {
    const overlay = updateConfig(signing);
    expect(overlay.bundle.createUpdaterArtifacts).toBe(true);
    expect(overlay.plugins.updater).toEqual({
      pubkey: signing.TAURI_SIGNING_PUBLIC_KEY,
      endpoints: ['https://github.com/example/app/releases/latest/download/latest.json'],
      requireSignedVersion: true,
    });
    expect(JSON.stringify(overlay)).not.toContain(signing.TAURI_SIGNING_PRIVATE_KEY);
  });

  it('rejects partial signing credentials and invalid repositories', () => {
    for (const key of Object.keys(signing)) {
      expect(() => updateConfig({ ...signing, [key]: ' ' })).toThrow();
    }
    for (const repo of ['user', 'owner/..', 'example/app/git', 'https://github.com/example/app']) {
      expect(() => updateConfig({ ...signing, RUSTCLUELY_REPOSITORY: repo })).toThrow();
    }
  });
});
