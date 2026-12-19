import { invoke, isTauri } from '@tauri-apps/api/core';

export const resumeAccept = '.pdf,.docx,.doc,.txt,.md,.markdown';
const maxBytes = 10 * 1024 * 1024;

// Tauri can fall back to JSON postMessage on Windows. A raw ArrayBuffer then
// becomes an array of numbers, so use one compact, JSON-safe message on both paths.
function readBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    const failed = () => reject(new Error('Could not read the file. Save a local copy and try again.'));
    reader.onerror = failed;
    reader.onabort = failed;
    reader.onload = () => {
      const url = reader.result;
      if (typeof url !== 'string') return failed();
      const comma = url.lastIndexOf(',');
      if (comma < 0 || comma === url.length - 1) return failed();
      resolve(url.slice(comma + 1));
    };
    reader.readAsDataURL(file);
  });
}

export async function importResume(file: File): Promise<string> {
  const format = file.name.match(/\.([a-z]+)$/i)?.[1]?.toLowerCase();
  if (!format || !resumeAccept.split(',').includes('.' + format)) {
    throw new Error('Choose a PDF, DOCX, DOC, TXT or Markdown file.');
  }
  if (file.size === 0) throw new Error('This file is empty. Choose a different resume.');
  if (file.size > maxBytes) throw new Error('Choose a resume file up to 10 MB.');
  if (!isTauri()) throw new Error('Open the desktop app on Windows to import a resume.');

  // The desktop parser only needs the file contents and format, never its name or path.
  const content = await readBase64(file);
  return invoke<string>('import_resume', { format, content });
}
