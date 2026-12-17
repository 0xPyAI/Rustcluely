// @vitest-environment node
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
