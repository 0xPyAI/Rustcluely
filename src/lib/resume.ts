import { invoke, isTauri } from '@tauri-apps/api/core';

export const resumeAccept = '.pdf,.docx,.doc,.txt,.md,.markdown';
const maxBytes = 10 * 1024 * 1024;

export async function importResume(file: File): Promise<string> {
  const format = file.name.match(/\.([a-z]+)$/i)?.[1]?.toLowerCase();
  if (!format || !resumeAccept.split(',').includes('.' + format)) {
    throw new Error('Choose a PDF, DOCX, DOC, TXT or Markdown file.');
  }
  if (file.size === 0) throw new Error('This file is empty. Choose a different resume.');
  if (file.size > maxBytes) throw new Error('Choose a resume file up to 10 MB.');
  if (!isTauri()) throw new Error('Open Rustcluely on Windows to import a resume.');

  // The desktop parser only needs the file contents and format, never its name or path.
  const data = await file.arrayBuffer();
  return invoke<string>('import_resume', data, { headers: { 'x-resume-format': format } });
}
