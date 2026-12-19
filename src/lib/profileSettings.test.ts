// @vitest-environment jsdom
import { flushSync, mount, unmount } from 'svelte';
import { describe, expect, it, onTestFinished, vi } from 'vitest';
import { defaultSettings } from '../stores/app.svelte';
import SettingsDrawer from '../windows/SettingsDrawer.svelte';
import desktopConfig from '../../src-tauri/tauri.conf.json';
import type { CandidateProfile } from './types';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', async (original) => ({
  ...(await original<typeof import('@tauri-apps/api/core')>()),
  isTauri: () => true,
  invoke,
}));

function mountSkillsProfileTab(initialProfile: CandidateProfile) {
  invoke.mockReset();
  const target = document.createElement('div');
  document.body.appendChild(target);
  const onSaveProfile = vi.fn();

  const instance = mount(SettingsDrawer, {
    target,
    props: {
      settings: structuredClone(defaultSettings),
      stealth: { captureExcluded: true, nonActivating: true, layeredStripped: true, summary: 'ok' },
      apiKeysConfigured: {},
      whisperModels: [],
      downloadProgress: null,
      profile: structuredClone(initialProfile),
      onSave: vi.fn(),
      onSaveKey: vi.fn(),
      onDownloadWhisper: vi.fn(),
      onSaveProfile,
      onClose: vi.fn(),
      onQuit: vi.fn(),
    },
  });
  flushSync();

  onTestFinished(async () => {
    await unmount(instance);
    target.remove();
  });

  function click(text: string) {
    const button = Array.from(target.querySelectorAll('button')).find((b) => b.textContent?.includes(text))!;
    button.click();
    flushSync();
  }
  click('Skills & Profile');
  return {
    target,
    onSaveProfile,
    click,
    resume: () => target.querySelector<HTMLTextAreaElement>('textarea[aria-label="Resume Summary"]')!,
    picker: () => target.querySelector<HTMLInputElement>('input[type=file]')!,
  };
}

function drop(...files: File[]) {
  const event = new Event('drop', { bubbles: true, cancelable: true });
  Object.defineProperty(event, 'dataTransfer', { value: { types: ['Files'], files } });
  window.dispatchEvent(event);
  flushSync();
  expect(event.defaultPrevented).toBe(true);
}

const initial = {
  targetRole: 'Data Engineer',
  resumeSummary: 'Original resume',
  jobDescription: 'Design pipelines',
};

describe('Candidate profile Job Description in Settings', () => {
  it('renders and saves jobDescription alongside targetRole and resumeSummary', () => {
    const ui = mountSkillsProfileTab({
      targetRole: 'Backend Engineer',
      resumeSummary: 'Built distributed Rust queues',
      jobDescription: 'Design low-latency streaming pipelines',
    });

    const roleInput = ui.target.querySelector('input[aria-label="Target Role"]') as HTMLInputElement;
    const resumeInput = ui.target.querySelector(
      'textarea[aria-label="Resume Summary"]'
    ) as HTMLTextAreaElement;
    const jdInput = ui.target.querySelector(
      'textarea[aria-label="Job Description"]'
    ) as HTMLTextAreaElement;

    expect(roleInput.value).toBe('Backend Engineer');
    expect(resumeInput.value).toBe('Built distributed Rust queues');
    expect(jdInput.value).toBe('Design low-latency streaming pipelines');

    jdInput.value = 'Own Rust + Tauri desktop capture and low-latency audio routing';
    jdInput.dispatchEvent(new Event('input', { bubbles: true }));
    flushSync();

    const saveBtn = Array.from(ui.target.querySelectorAll('button')).find((b) =>
      b.textContent?.includes('Save Local Profile')
    ) as HTMLButtonElement;
    saveBtn.click();
    flushSync();

    expect(ui.onSaveProfile).toHaveBeenCalledTimes(1);
    expect(ui.onSaveProfile).toHaveBeenCalledWith({
      targetRole: 'Backend Engineer',
      resumeSummary: 'Built distributed Rust queues',
      jobDescription: 'Own Rust + Tauri desktop capture and low-latency audio routing',
    });
    expect(ui.target.textContent).toContain('Saved profile locally');
  });
});

describe('Resume file import', () => {
  it('lets the Preferences webview handle file drops without changing chat drop handling', () => {
    const domDropWindows = desktopConfig.app.windows
      .filter((window) => window.dragDropEnabled === false)
      .map((window) => window.label);
    expect(domDropWindows).toEqual(['settings']);
  });

  it('blocks duplicate drops and prevents saving until the file has finished loading', async () => {
    const ui = mountSkillsProfileTab(initial);
    let finish!: (text: string) => void;
    invoke.mockReturnValueOnce(new Promise<string>((resolve) => { finish = resolve; }));
    drop(new File(['first'], 'first.pdf'));
    drop(new File(['second'], 'second.pdf'));
    ui.click('Save Local Profile');
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledOnce());
    expect(ui.resume().disabled).toBe(true);
    expect(ui.onSaveProfile).not.toHaveBeenCalled();
    finish('First resume');
    await vi.waitFor(() => expect(ui.resume().value).toBe('First resume'));
    expect(ui.resume().disabled).toBe(false);
  });

  it('opens Skills & Profile on drop, keeps other drafts, and only saves on request', async () => {
    const ui = mountSkillsProfileTab(initial);
    const role = ui.target.querySelector<HTMLInputElement>('[aria-label="Target Role"]')!;
    role.value = 'Updated role';
    role.dispatchEvent(new Event('input', { bubbles: true }));
    ui.click('AI Models');
    expect(ui.resume()).toBeNull();

    invoke.mockResolvedValueOnce('Sample Candidate\nSystems Engineer');
    const bytes = new Uint8Array([0x25, 0x50, 0x44, 0x46, 0x00, 0x80, 0xff]);
    const file = new File([bytes], 'sample.PDF', { type: 'application/pdf' });
    drop(file);
    await vi.waitFor(() => expect(ui.resume().value).toBe('Sample Candidate\nSystems Engineer'));
    // The Windows postMessage fallback serializes the request through JSON.
    const [command, payload] = JSON.parse(JSON.stringify(invoke.mock.calls[0]));
    expect(command).toBe('import_resume');
    expect(payload).toEqual({ format: 'pdf', content: btoa(String.fromCharCode(...bytes)) });
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(ui.target.textContent).toContain('sample.PDF');
    expect(ui.onSaveProfile).not.toHaveBeenCalled();

    ui.resume().value = 'Reviewed summary';
    ui.resume().dispatchEvent(new Event('input', { bubbles: true }));
    ui.click('AI Models');
    ui.click('Skills & Profile');
    expect(ui.resume().value).toBe('Reviewed summary');
    ui.click('Save Local Profile');
    expect(ui.onSaveProfile).toHaveBeenCalledWith({
      ...initial, targetRole: 'Updated role', resumeSummary: 'Reviewed summary',
    });
    expect(ui.target.textContent).not.toContain('Undo import');
  });

  it.each(['docx', 'doc', 'txt', 'md', 'markdown'])('accepts .%s via Browse files and supports undo', async (format) => {
    const ui = mountSkillsProfileTab(initial);
    ui.resume().value = 'Uncommitted highlights';
    ui.resume().dispatchEvent(new Event('input', { bubbles: true }));
    const picker = ui.picker();
    const click = vi.spyOn(picker, 'click').mockImplementation(() => {});
    ui.click('Browse files');
    expect(click).toHaveBeenCalledOnce();
    expect(picker.accept.split(',')).toContain('.' + format);
    const file = new File(['test'], 'sample.' + format);
    Object.defineProperty(picker, 'files', { value: [file] });
    invoke.mockResolvedValueOnce('Extracted text');
    picker.dispatchEvent(new Event('change', { bubbles: true }));
    await vi.waitFor(() => expect(ui.resume().value).toBe('Extracted text'));
    expect(invoke).toHaveBeenCalledWith('import_resume', { format, content: btoa('test') });
    ui.click('Undo import');
    expect(ui.resume().value).toBe('Uncommitted highlights');
    expect(ui.onSaveProfile).not.toHaveBeenCalled();
  });

  it('keeps the draft if Windows cannot read the dropped file', async () => {
    const ui = mountSkillsProfileTab(initial);
    const reader = vi.spyOn(FileReader.prototype, 'readAsDataURL').mockImplementationOnce(function (this: FileReader) {
      this.dispatchEvent(new ProgressEvent('error'));
    });
    onTestFinished(() => { reader.mockRestore(); });
    drop(new File(['test'], 'resume.docx'));
    await vi.waitFor(() => expect(ui.target.textContent).toContain('Save a local copy'));
    expect(ui.resume().value).toBe(initial.resumeSummary);
    expect(ui.resume().disabled).toBe(false);
    expect(invoke).not.toHaveBeenCalled();
    expect(ui.onSaveProfile).not.toHaveBeenCalled();
  });

  it('rejects multiple, oversized, empty and unsupported files before reading any bytes', async () => {
    const ui = mountSkillsProfileTab(initial);
    const sample = new File(['text'], 'one.txt');
    const large = new File(['text'], 'large.pdf');
    Object.defineProperty(large, 'size', { value: 10 * 1024 * 1024 + 1 });
    drop(sample, sample);
    expect(ui.target.textContent).toContain('one resume file');
    for (const [file, message] of [
      [new File(['x'], 'cv.exe'), 'Choose a PDF'],
      [new File([], 'cv.docx'), 'file is empty'],
      [large, '10 MB'],
    ] as const) {
      drop(file);
      await vi.waitFor(() => expect(ui.target.querySelector('[role=alert]')?.textContent).toContain(message));
    }
    expect(invoke).not.toHaveBeenCalled();
    expect(ui.resume().value).toBe(initial.resumeSummary);
    expect(ui.onSaveProfile).not.toHaveBeenCalled();
  });

  it('keeps current text on a failed parse and shows a save failure without clearing the draft', async () => {
    const ui = mountSkillsProfileTab(initial);
    invoke.mockRejectedValueOnce('No readable text found.');
    drop(new File(['image'], 'scan.pdf'));
    await vi.waitFor(() => expect(ui.target.textContent).toContain('No readable text'));
    expect(ui.resume().value).toBe(initial.resumeSummary);
    expect(ui.onSaveProfile).not.toHaveBeenCalled();

    invoke.mockResolvedValueOnce('Reviewed text');
    drop(new File(['word'], 'cv.docx'));
    await vi.waitFor(() => expect(ui.resume().value).toBe('Reviewed text'));
    ui.onSaveProfile.mockRejectedValueOnce(new Error('Save failed'));
    ui.click('Save Local Profile');
    await vi.waitFor(() => expect(ui.target.textContent).toContain('Save failed'));
    expect(ui.target.textContent).not.toContain('Saved profile locally');
    expect(ui.resume().value).toBe('Reviewed text');
    ui.click('Save Local Profile');
    expect(ui.target.textContent).toContain('Saved profile locally');
    expect(ui.onSaveProfile).toHaveBeenLastCalledWith({ ...initial, resumeSummary: 'Reviewed text' });
  });
});
