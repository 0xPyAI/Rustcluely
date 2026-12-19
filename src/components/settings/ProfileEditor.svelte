<script lang="ts">
  import { FileText, FileUp, Undo2 } from 'lucide-svelte';
  import { importResume, resumeAccept } from '../../lib/resume';
  import type { CandidateProfile } from '../../lib/types';

  interface Props {
    visible: boolean;
    profile: CandidateProfile;
    profileReady: boolean;
    onReveal: () => void;
    onSaveProfile: (profile: CandidateProfile) => void | Promise<void>;
  }

  let { visible, profile, profileReady, onReveal, onSaveProfile }: Props = $props();
  let picker = $state<HTMLInputElement>();
  let edits = $state<Partial<CandidateProfile>>({});
  let draft = $derived({ ...profile, ...edits });
  let imported = $state<{ name: string; previous: string } | null>(null);
  let dragging = $state(false);
  let reading = $state(false);
  let saving = $state(false);
  let saved = $state(false);
  let error = $state('');
  let busy = $derived(reading || saving || !profileReady);

  function edit(key: keyof CandidateProfile, value: string) {
    edits[key] = value;
    saved = false;
  }

  function drag(event: DragEvent) {
    if (!event.dataTransfer?.types.includes('Files')) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = busy ? 'none' : 'copy';
    dragging = !busy;
  }

  function drop(event: DragEvent) {
    dragging = false;
    if (!event.dataTransfer?.types.includes('Files')) return;
    // Prevent WebView2 from navigating to a dropped document, even on an invalid drop.
    event.preventDefault();
    onReveal();
    void readFiles(event.dataTransfer.files);
  }

  async function readFiles(files: FileList | null) {
    if (busy || !files) return;
    saved = false;
    if (files.length !== 1) {
      error = 'Choose one resume file at a time.';
      return;
    }
    const file = files[0];
    reading = true;
    error = '';
    try {
      const text = await importResume(file);
      imported = { name: file.name, previous: draft.resumeSummary };
      edit('resumeSummary', text);
    } catch (err) {
      error = err instanceof Error ? err.message : String(err);
    } finally {
      reading = false;
    }
  }

  async function save() {
    if (busy) return;
    saving = true;
    error = '';
    saved = false;
    try {
      const pending = onSaveProfile({ ...draft });
      if (pending) await pending;
      saved = true;
      imported = null;
    } catch (err) {
      error = err instanceof Error ? err.message : String(err);
    } finally {
      saving = false;
    }
  }
</script>

<svelte:window
  ondragenter={drag}
  ondragover={drag}
  ondragleave={(event) => { if (!event.relatedTarget) dragging = false; }}
  ondrop={drop}
  ondragend={() => dragging = false}
/>

{#if dragging}
  <div class="pointer-events-none fixed inset-3 z-50 flex flex-col items-center justify-center gap-2 rounded-xl border-2 border-dashed border-emerald-400 bg-slate-950/95 text-emerald-200" role="status">
    <FileUp class="h-7 w-7" />
    <span class="text-sm font-medium">Drop your resume to review it in Skills & Profile</span>
    <span class="text-xs text-slate-300">PDF, DOCX, DOC, TXT or Markdown · Up to 10 MB</span>
  </div>
{/if}

{#if visible}
  <section aria-label="Candidate profile" class="space-y-2.5 rounded-xl border border-white/10 bg-white/[0.03] p-3.5">
    <div class="flex items-center gap-2 font-medium">
      <FileText class="h-4 w-4 text-emerald-300" />
      <span>Your Resume & Role Context <span class="font-normal text-slate-400">(Optional)</span></span>
    </div>

    <input
      bind:this={picker}
      type="file"
      hidden
      aria-label="Choose resume file"
      accept={resumeAccept}
      onchange={(event) => {
        void readFiles(event.currentTarget.files);
        event.currentTarget.value = '';
      }}
    />
    <button
      type="button"
      disabled={busy}
      onclick={() => picker?.click()}
      class="flex w-full cursor-pointer items-center gap-3 rounded-lg border border-dashed border-emerald-400/40 bg-emerald-400/5 px-3 py-2.5 text-left transition-colors hover:border-emerald-300/70 hover:bg-emerald-400/10 focus-visible:outline-emerald-400 disabled:cursor-wait disabled:opacity-70"
    >
      <FileUp class="h-5 w-5 shrink-0 text-emerald-300" />
      <span class="flex-1">
        <span class="block font-medium text-slate-100">
          {!profileReady ? 'Loading profile…' : reading ? 'Reading resume…' : 'Drag and drop your resume'}
        </span>
        <span class="block text-[11px] text-slate-400">PDF, DOCX, DOC, TXT or Markdown · Up to 10 MB</span>
      </span>
      <span class="rounded-md bg-emerald-400/10 px-2.5 py-1.5 text-[11px] font-medium text-emerald-200">Browse files</span>
    </button>

    {#if error}
      <p role="alert" class="text-[11px] text-rose-300">{error}</p>
    {/if}
    {#if imported}
      <div class="flex items-center gap-2 text-[11px] text-emerald-200" role="status">
        <span class="min-w-0 truncate" title={imported.name}>{imported.name}</span>
        <span class="shrink-0 text-slate-300">· Review the text before saving</span>
        <button
          type="button"
          disabled={busy}
          class="ml-auto flex shrink-0 cursor-pointer items-center gap-1 hover:underline"
          onclick={() => {
            if (imported) edit('resumeSummary', imported.previous);
            imported = null;
            error = '';
          }}
        >
          <Undo2 class="h-3 w-3" /> Undo import
        </button>
      </div>
    {/if}

    <label class="block space-y-1 text-[11px] text-slate-300">
      <span>Resume summary</span>
      <textarea
        rows="5"
        aria-label="Resume Summary"
        disabled={busy}
        value={draft.resumeSummary}
        oninput={(event) => edit('resumeSummary', event.currentTarget.value)}
        placeholder="Import a file above, or type or paste your resume here…"
        class="hud-scroll block w-full resize-y rounded-lg border border-white/10 bg-black/35 px-2.5 py-1.5 text-slate-100 outline-none focus:border-emerald-400/50"
      ></textarea>
    </label>
    <div class="grid grid-cols-2 gap-2.5 text-[11px] text-slate-300">
      <label class="space-y-1">
        <span>Target role</span>
        <input
          type="text"
          aria-label="Target Role"
          disabled={!profileReady || saving}
          value={draft.targetRole}
          oninput={(event) => edit('targetRole', event.currentTarget.value)}
          placeholder="e.g. Senior Systems Engineer"
          class="block w-full rounded-lg border border-white/10 bg-black/35 px-2.5 py-1.5 text-slate-100 outline-none focus:border-emerald-400/50"
        />
      </label>
      <label class="space-y-1">
        <span>Job description</span>
        <textarea
          rows="2"
          aria-label="Job Description"
          disabled={!profileReady || saving}
          value={draft.jobDescription}
          oninput={(event) => edit('jobDescription', event.currentTarget.value)}
          placeholder="Paste the job description or requirements…"
          class="hud-scroll block w-full resize-y rounded-lg border border-white/10 bg-black/35 px-2.5 py-1.5 text-slate-100 outline-none focus:border-emerald-400/50"
        ></textarea>
      </label>
    </div>
    <div class="flex items-center gap-3">
      <button
        type="button"
        disabled={busy}
        onclick={save}
        class="shrink-0 cursor-pointer rounded-lg bg-emerald-500/20 px-3 py-1.5 text-[11px] font-medium text-emerald-200 hover:bg-emerald-500/35 disabled:opacity-50"
      >
        {saving ? 'Saving…' : 'Save Local Profile'}
      </button>
      {#if saved}
        <span role="status" class="text-[11px] text-emerald-300">Saved profile locally</span>
      {:else}
        <p class="text-[10px] leading-4 text-slate-400">Files are read on this PC. Only the text is saved. Choose what to share in each chat using Review.</p>
      {/if}
    </div>
  </section>
{/if}
