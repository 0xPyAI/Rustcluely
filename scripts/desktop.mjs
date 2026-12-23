// Keep compiler settings local to the build. No global Rust or PATH changes.
import { execFileSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { availableParallelism } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { updateConfig } from './update-config.mjs';

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const crate = join(root, 'src-tauri');
const [action, ...flags] = process.argv.slice(2);
const env = { ...process.env };

function run(exe, args, cwd = root) {
  execFileSync(exe, args, { env, cwd, windowsHide: true, stdio: 'inherit' });
}

function output(exe, args) {
  return execFileSync(exe, args, { env, cwd: crate, windowsHide: true, encoding: 'utf8' }).trim();
}

function configureMinGW() {
  const gcc = output('where.exe', ['gcc.exe']).split(/\r?\n/)[0];
  const headers = resolve(dirname(gcc), '..', 'x86_64-w64-mingw32', 'include');
  const builtins = output('gcc', ['-print-file-name=include']);
  if (!existsSync(join(headers, 'stdio.h'))) {
    throw new Error('Install WinLibs x64 with MinGW-w64 headers and put its bin directory on PATH.');
  }
  env.CMAKE_GENERATOR = 'Ninja';
  env.CMAKE_PROJECT_INCLUDE_BEFORE = join(root, 'scripts', 'whisper-mingw.cmake').replaceAll('\\', '/');
  env.BINDGEN_EXTRA_CLANG_ARGS ??= [
    '--target=x86_64-w64-windows-gnu',
    ...[headers, builtins].map((p) => '-isystem "' + p.replaceAll('\\', '/') + '"'),
  ].join(' ');
  const jobs = Math.max(1, Math.min(16, availableParallelism() - 1));
  env.CARGO_BUILD_JOBS ??= String(jobs);
  if (!env.LIBCLANG_PATH) {
    try {
      // uv caches this wheel in an isolated environment, independent of system Python.
      env.LIBCLANG_PATH = output('uv', [
        'run', '--no-project', '--with', 'libclang==18.1.1', 'python', '-c',
        "import clang, pathlib; print(pathlib.Path(clang.__file__).parent / 'native')",
      ]);
    } catch (error) {
      throw new Error(
        'MinGW libclang setup needs uv on PATH or set LIBCLANG_PATH to a folder containing libclang.dll. ' +
          'Install uv (winget install astral-sh.uv) or set LIBCLANG_PATH. ' +
          `Original error: ${error.message}`,
      );
    }
  }
}

try {
  if (!['check', 'dev', 'build'].includes(action)) throw new Error('Expected check, dev or build.');
  if (output('rustc', ['-vV']).includes('host: x86_64-pc-windows-gnu')) configureMinGW();

  if (action === 'check') {
    run('cargo', ['fmt', '--all', '--check'], crate);
    run('cargo', ['clippy', '--locked', '--all-targets', '--', '-D', 'warnings'], crate);
    run('cargo', ['test', '--locked', ...flags], crate);
  } else {
    const args = ['node_modules/@tauri-apps/cli/tauri.js', action];
    if (action === 'build') {
      const config = updateConfig(env);
      if (config) args.push('--config', JSON.stringify(config));
      run(process.execPath, ['scripts/fetch-sherpa-onnx.mjs']);
    }
    run(process.execPath, [...args, ...flags]);
  }
} catch (err) {
  console.error(err.message);
  process.exitCode = err.status || 1;
}
