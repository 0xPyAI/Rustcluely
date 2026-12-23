<script lang="ts">
  import { onDestroy } from 'svelte';
  import { Check, ChevronDown, Trash2 } from 'lucide-svelte';
  import DropdownMenu from '../DropdownMenu.svelte';
  import ModelPicker from '../ModelPicker.svelte';
  import PrivacySettings from '../PrivacySettings.svelte';
  import { clonePlain } from '../../lib/clone';
  import {
    MAX_EXTRA_HEADERS,
    defaultCustomAdvanced,
    firstCustomAdvancedError,
    isDefaultCustomAdvanced,
    normalizeCustomAdvanced,
    parseTimeoutInput,
    toolNameHint,
    validateCustomAdvanced,
  } from '../../lib/customAdvanced';
  import { PROVIDER_PRESETS } from '../../lib/catalog';
  import type {
    AppSettings,
    CustomAdvanced,
    CustomKeyHeader,
    LlmProviderId,
    ProviderRoute,
    RouteTestReport,
  } from '../../lib/types';

  interface Props {
    draft: AppSettings;
    apiKeysConfigured: Record<string, boolean>;
    keyInputs: Record<string, string>;
    keyStatus: string | null;
    keyStatusError: boolean;
    saveKeyInput: (provider: string, label: string) => Promise<void>;
    onSaveKey: (provider: string, key: string) => void | Promise<void>;
    onRemoveKey?: (id: string) => Promise<void>;
    onVerifyKey?: (
      provider: LlmProviderId,
      key?: string,
      baseUrl?: string,
      advanced?: CustomAdvanced
    ) => Promise<string>;
    onListModels?: (
      provider: LlmProviderId,
      key?: string,
      baseUrl?: string,
      advanced?: CustomAdvanced
    ) => Promise<string[]>;
    onTestRoute?: (route: ProviderRoute, key?: string) => Promise<RouteTestReport>;
    onKeyStatus?: (message: string | null, error?: boolean, autoClearMs?: number) => void;
    commit: (next: AppSettings) => void;
  }

  let {
    draft,
    apiKeysConfigured,
    keyInputs = $bindable(),
    keyStatus = $bindable(),
    keyStatusError = $bindable(),
    saveKeyInput,
    onSaveKey,
    onRemoveKey,
    onVerifyKey,
    onListModels,
    onTestRoute,
    onKeyStatus,
    commit,
  }: Props = $props();

  let verifyingProvider = $state<string | null>(null);
  let routeTests = $state<Record<string, { ok: boolean; text: string }>>({});
  let keyEditSeq = $state(0);
  let testSeq = 0;

  function reportKeyStatus(message: string | null, error = false, autoClearMs?: number) {
    if (onKeyStatus) {
      onKeyStatus(message, error, autoClearMs);
    } else {
      keyStatusError = error;
      keyStatus = message;
    }
  }

  function clearMatchingKeyInputs(raw: string) {
    for (const key of Object.keys(keyInputs)) {
      if ((keyInputs[key] ?? '').trim() === raw) keyInputs[key] = '';
    }
  }

  // Advanced values of the Custom route as the form shows them. Only values without errors go
  // into `draft` and settings.json, because the app refuses to save the others.
  const KEY_HEADER_OPTIONS: { id: CustomKeyHeader; label: string }[] = [
    { id: 'bearer', label: 'Authorization: Bearer' },
    { id: 'header', label: 'Other header name' },
    { id: 'none', label: 'No key header' },
  ];
  let advancedOpen = $state(false);
  let advancedEdit = $state<CustomAdvanced>(defaultCustomAdvanced());
  let timeoutText = $state('');
  let lastAdvancedJson = JSON.stringify(defaultCustomAdvanced());
  const advancedErrors = $derived(validateCustomAdvanced(formAdvanced()));

  function formAdvanced(): CustomAdvanced {
    return { ...clonePlain(advancedEdit), timeoutSecs: parseTimeoutInput(timeoutText) };
  }

  function loadAdvanced(saved: CustomAdvanced) {
    advancedEdit = { ...saved, timeoutSecs: null };
    timeoutText = saved.timeoutSecs == null ? '' : String(saved.timeoutSecs);
    // Saved values with an error (a settings file changed by hand) block every save: show them.
    if (firstCustomAdvancedError(validateCustomAdvanced(saved)) !== null) advancedOpen = true;
  }

  /** Saves the Advanced values when none of them has an error. */
  function commitAdvanced() {
    const value = formAdvanced();
    if (firstCustomAdvancedError(validateCustomAdvanced(value)) !== null) return;
    const json = JSON.stringify(normalizeCustomAdvanced(value));
    if (json === lastAdvancedJson) return;
    const next = clonePlain(draft);
    const route = next.routes.find((r) => r.provider === 'custom');
    if (!route) return;
    if (isDefaultCustomAdvanced(value)) delete route.advanced;
    else route.advanced = value;
    lastAdvancedJson = json;
    commit(next);
  }

  /** The form's Advanced values for a key test, a route test or the model list. */
  function draftAdvanced(): CustomAdvanced {
    const value = formAdvanced();
    const problem = firstCustomAdvancedError(validateCustomAdvanced(value));
    if (problem) throw new Error(`Advanced: ${problem}`);
    return value;
  }

  function customKeyPlaceholder(): string {
    if (advancedEdit.keyHeader === 'none') return 'API key is not sent (No key header)';
    if (advancedEdit.keyHeader === 'header') {
      const name = advancedEdit.keyHeaderName.trim();
      return name ? `Optional API Key, sent in ${name}` : 'Optional API Key';
    }
    return 'Optional Bearer API Key';
  }

  // A valid edit that did not get its change event (the drawer closed first) is still saved.
  onDestroy(() => {
    testSeq += 1;
    commitAdvanced();
  });

  $effect(() => {
    const saved = normalizeCustomAdvanced(
      draft.routes.find((r) => r.provider === 'custom')?.advanced
    );
    const savedJson = JSON.stringify(saved);
    if (savedJson !== lastAdvancedJson) {
      lastAdvancedJson = savedJson;
      loadAdvanced(saved);
    }
  });

  async function testKeyInput(provider: LlmProviderId, label: string, baseUrl?: string) {
    if (!onVerifyKey || verifyingProvider !== null) return;
    const runId = ++testSeq;
    verifyingProvider = provider;
    reportKeyStatus(`Testing ${label}...`, false);
    let typed: string | undefined = (keyInputs[provider] ?? '').trim() || undefined;
    let verified = false;
    try {
      const okMsg =
        provider === 'custom'
          ? await onVerifyKey(provider, typed, baseUrl, draftAdvanced())
          : await onVerifyKey(provider, typed, baseUrl);
      if (runId !== testSeq) return;
      verified = true;
      if (typed) {
        const savedKey = typed;
        await onSaveKey(provider, savedKey);
        if (runId !== testSeq) return;
        if (keyInputs[provider]?.trim() === savedKey) clearMatchingKeyInputs(savedKey);
      }
      reportKeyStatus(okMsg, false);
    } catch (err) {
      if (runId !== testSeq) return;
      reportKeyStatus(`${label}: ${err instanceof Error ? err.message : String(err)}`, true);
    }
    try {
      const routeOk = await testRoute(provider, typed);
      if (runId !== testSeq) return;
      if (!verified && routeOk && typed) {
        const savedKey = typed;
        await onSaveKey(provider, savedKey);
        if (runId !== testSeq) return;
        if (keyInputs[provider]?.trim() === savedKey) clearMatchingKeyInputs(savedKey);
        reportKeyStatus(`${label} chat verified and key saved`, false);
      }
    } catch (err) {
      if (runId !== testSeq) return;
      reportKeyStatus(err instanceof Error ? err.message : String(err), true);
    } finally {
      typed = undefined;
      if (runId === testSeq) verifyingProvider = null;
    }
  }

  /**
   * A key check only reads the model list. One short prompt with the route's model shows the
   * real chat result: no credits, a retired model, or a Base URL that is not a chat API.
   */
  async function testRoute(provider: LlmProviderId, typedKey?: string): Promise<boolean> {
    const route = draft.routes.find((r) => r.provider === provider);
    if (!route || !onTestRoute) return false;
    routeTests[provider] = { ok: true, text: `Sending a short prompt to ${route.model}...` };
    try {
      const sent = clonePlain(route);
      if (provider === 'custom') sent.advanced = draftAdvanced();
      const report = await onTestRoute(sent, typedKey);
      const seconds = (report.elapsedMs / 1000).toFixed(1);
      routeTests[provider] = {
        ok: true,
        text: `Chat OK: ${route.model} replied "${report.reply}" in ${seconds} s`,
      };
      return true;
    } catch (err) {
      routeTests[provider] = {
        ok: false,
        text: `Chat failed: ${err instanceof Error ? err.message : String(err)}`,
      };
      return false;
    }
  }
</script>

        <PrivacySettings settings={draft} keys={apiKeysConfigured}
          onChange={(patch) => commit({ ...clonePlain(draft), ...patch })}
          onRemove={onRemoveKey ? async (id) => {
            await onRemoveKey?.(id);
            keyInputs[id] = '';
            delete routeTests[id];
            reportKeyStatus(null);
          } : undefined}
        />
        <div class="space-y-2.5">
          <div class="flex items-center justify-between gap-2">
            <p class="text-[11px] text-slate-400">
              Only enabled providers receive prompts and fallback requests. Keys stay in Windows Credential Manager.
            </p>
            {#if keyStatus}
              <span class="text-[10px] font-medium truncate max-w-[320px] {keyStatusError ? 'text-rose-300' : 'text-emerald-300'}">{keyStatus}</span>
            {/if}
          </div>
          {#each draft.routes as route, idx (route.provider)}
            {@const preset = PROVIDER_PRESETS.find((p) => p.id === route.provider)}
            {@const hasStoredKey = apiKeysConfigured[route.provider] ?? false}
            <div class="rounded-xl border border-white/10 bg-white/[0.03] p-3 flex flex-col gap-2">
              <div class="flex items-center justify-between">
                <div>
                  <div class="flex items-center gap-2">
                    <span class="font-medium text-slate-100">{preset?.name ?? route.provider}</span>
                    {#if hasStoredKey}
                      <span class="inline-flex items-center gap-1 text-[10px] font-mono px-1.5 py-0.5 rounded bg-emerald-500/15 text-emerald-300">
                        <Check class="w-3 h-3" /> Key Stored
                      </span>
                    {/if}
                  </div>
                  <p class="text-[10px] text-slate-400">{preset?.hint}</p>
                </div>
                <label class="inline-flex items-center gap-2 cursor-pointer">
                  <input
                    type="checkbox"
                    checked={route.enabled}
                    onchange={(e) => {
                      const next = clonePlain(draft);
                      next.routes[idx].enabled = e.currentTarget.checked;
                      commit(next);
                    }}
                    class="accent-emerald-400"
                  />
                  <span class="text-[11px] text-slate-300">Active</span>
                </label>
              </div>

              <div class="grid grid-cols-1 sm:grid-cols-2 gap-2">
                <ModelPicker
                  value={route.model}
                  providerName={preset?.name ?? route.provider}
                  listSource={`${route.baseUrl ?? ''}|${hasStoredKey}|${keyEditSeq}${route.provider === 'custom' ? `|${JSON.stringify(formAdvanced())}` : ''}`}
                  loadModels={onListModels
                    ? async () =>
                        route.provider === 'custom'
                          ? onListModels(
                              route.provider,
                              (keyInputs[route.provider] ?? '').trim() || undefined,
                              route.baseUrl,
                              draftAdvanced()
                            )
                          : onListModels(
                              route.provider,
                              (keyInputs[route.provider] ?? '').trim() || undefined,
                              route.baseUrl
                            )
                    : undefined}
                  onChange={(model) => {
                    const next = clonePlain(draft);
                    next.routes[idx].model = model;
                    commit(next);
                  }}
                />
                {#if route.provider === 'ollama' || route.provider === 'custom'}
                  <div class="flex items-center gap-1.5">
                    <input
                      type="text"
                      value={route.baseUrl ?? preset?.defaultBaseUrl ?? ''}
                      onchange={(e) => {
                        const next = clonePlain(draft);
                        next.routes[idx].baseUrl = e.currentTarget.value.trim();
                        commit(next);
                      }}
                      placeholder="Base URL"
                      aria-label="{preset?.name ?? route.provider} Base URL"
                      class="flex-1 rounded-lg border border-white/10 bg-black/35 px-2.5 py-1.5 text-[11px] font-mono text-slate-100 outline-none focus:border-emerald-400/50"
                    />
                    {#if route.provider === 'ollama' && onVerifyKey}
                      <button
                        type="button"
                        disabled={verifyingProvider !== null}
                        onclick={() => void testKeyInput(route.provider, preset?.name ?? route.provider, route.baseUrl)}
                        title="Checks the key, then sends one short prompt with this route's model"
                        class="rounded-lg bg-white/10 hover:bg-cyan-500/25 disabled:opacity-40 px-2 py-1.5 text-[11px] text-slate-200 cursor-pointer"
                      >
                        {verifyingProvider === route.provider ? '...' : 'Test'}
                      </button>
                    {/if}
                    {#if route.provider === 'custom'}
                      <button
                        type="button"
                        aria-expanded={advancedOpen}
                        aria-controls="custom-advanced"
                        onclick={() => (advancedOpen = !advancedOpen)}
                        title="Tool name, key header, extra headers, extra body and response wait for this Base URL"
                        class="inline-flex items-center gap-1 rounded-lg bg-white/10 hover:bg-white/15 px-2 py-1.5 text-[11px] text-slate-200 cursor-pointer"
                      >
                        Advanced
                        <ChevronDown class="w-3 h-3 transition-transform {advancedOpen ? 'rotate-180' : ''}" />
                      </button>
                    {/if}
                  </div>
                {:else}
                  <div class="flex items-center gap-1.5">
                    <input
                      type="password"
                      value={keyInputs[route.provider] ?? ''}
                      disabled={draft.localOnly}
                      oninput={(e) => {
                        keyInputs[route.provider] = e.currentTarget.value;
                        keyEditSeq += 1;
                      }}
                      onkeydown={(e) => {
                        if (e.key === 'Enter') saveKeyInput(route.provider, preset?.name ?? route.provider);
                      }}
                      placeholder={hasStoredKey ? '•••••••••••• (enter new to replace)' : 'Paste API Key'}
                      aria-label="{preset?.name ?? route.provider} API Key"
                      class="flex-1 rounded-lg border border-white/10 bg-black/35 px-2.5 py-1.5 text-[11px] font-mono text-slate-200 outline-none focus:border-emerald-400/50"
                    />
                    <button
                      type="button"
                      disabled={draft.localOnly}
                      onclick={() => saveKeyInput(route.provider, preset?.name ?? route.provider)}
                      class="rounded-lg bg-white/10 hover:bg-emerald-500/25 px-2.5 py-1.5 text-[11px] font-medium text-slate-200 cursor-pointer"
                    >
                      Save
                    </button>
                    {#if onVerifyKey}
                      <button
                        type="button"
                        disabled={verifyingProvider !== null}
                        onclick={() => void testKeyInput(route.provider, preset?.name ?? route.provider, route.baseUrl)}
                        title="Checks the key, then sends one short prompt with this route's model"
                        class="rounded-lg bg-white/10 hover:bg-cyan-500/25 disabled:opacity-40 px-2 py-1.5 text-[11px] text-slate-200 cursor-pointer"
                      >
                        {verifyingProvider === route.provider ? '...' : 'Test'}
                      </button>
                    {/if}
                  </div>
                {/if}
              </div>
              {#if route.provider === 'custom'}
                <div class="flex items-center gap-1.5">
                  <input
                    type="password"
                    value={keyInputs.custom ?? ''}
                    disabled={draft.localOnly}
                    oninput={(e) => {
                      keyInputs.custom = e.currentTarget.value;
                      keyEditSeq += 1;
                    }}
                    onkeydown={(e) => {
                      if (e.key === 'Enter') saveKeyInput('custom', 'OpenAI-Compatible');
                    }}
                    placeholder={hasStoredKey ? '•••••••••••• (enter new to replace)' : customKeyPlaceholder()}
                    aria-label="Custom API Key"
                    class="flex-1 rounded-lg border border-white/10 bg-black/35 px-2.5 py-1.5 text-[11px] font-mono text-slate-200 outline-none focus:border-emerald-400/50"
                  />
                  <button
                    type="button"
                    disabled={draft.localOnly}
                    onclick={() => saveKeyInput('custom', 'OpenAI-Compatible')}
                    class="rounded-lg bg-white/10 hover:bg-emerald-500/25 px-2.5 py-1.5 text-[11px] font-medium text-slate-200 cursor-pointer"
                  >
                    Save
                  </button>
                  {#if onVerifyKey}
                    <button
                      type="button"
                      disabled={verifyingProvider !== null}
                      onclick={() => void testKeyInput('custom', 'OpenAI-Compatible', route.baseUrl)}
                      title="Checks the key, then sends one short prompt with this route's model"
                      class="rounded-lg bg-white/10 hover:bg-cyan-500/25 disabled:opacity-40 px-2 py-1.5 text-[11px] text-slate-200 cursor-pointer"
                    >
                      {verifyingProvider === 'custom' ? '...' : 'Test'}
                    </button>
                  {/if}
                </div>
                {#if advancedOpen}
                  <div
                    id="custom-advanced"
                    data-testid="custom-advanced"
                    class="rounded-lg border border-white/10 bg-black/20 p-2.5 flex flex-col gap-2"
                  >
                    <span class="text-[11px] text-slate-300">Tool name (User-Agent)</span>
                    <input
                      type="text"
                      value={advancedEdit.userAgent}
                      oninput={(e) => (advancedEdit.userAgent = e.currentTarget.value)}
                      onchange={commitAdvanced}
                      placeholder="Not sent"
                      aria-label="Tool name (User-Agent)"
                      title="The name that the app sends in the User-Agent header to this Base URL"
                      spellcheck="false"
                      class="rounded-lg border border-white/10 bg-black/35 px-2.5 py-1.5 text-[11px] font-mono text-slate-100 outline-none focus:border-emerald-400/50"
                    />
                    {#if advancedErrors.userAgent}
                      <p class="text-[10px] leading-snug break-words text-rose-300">{advancedErrors.userAgent}</p>
                    {:else}
                      <p data-testid="custom-tool-name-hint" class="text-[10px] leading-snug break-words text-slate-400">
                        {toolNameHint(advancedEdit.userAgent)}
                      </p>
                    {/if}

                    <div class="flex items-center justify-between gap-2">
                      <span class="text-[11px] text-slate-300">Key header</span>
                      <DropdownMenu
                        compact={false}
                        align="right"
                        value={advancedEdit.keyHeader}
                        options={KEY_HEADER_OPTIONS}
                        onSelect={(id) => {
                          advancedEdit.keyHeader = id as CustomKeyHeader;
                          commitAdvanced();
                        }}
                      />
                    </div>
                    {#if advancedEdit.keyHeader === 'header'}
                      <input
                        type="text"
                        value={advancedEdit.keyHeaderName}
                        oninput={(e) => (advancedEdit.keyHeaderName = e.currentTarget.value)}
                        onchange={commitAdvanced}
                        placeholder="Header name"
                        aria-label="Key header name"
                        spellcheck="false"
                        class="rounded-lg border border-white/10 bg-black/35 px-2.5 py-1.5 text-[11px] font-mono text-slate-100 outline-none focus:border-emerald-400/50"
                      />
                      {#if advancedErrors.keyHeaderName}
                        <p class="text-[10px] leading-snug break-words text-rose-300">{advancedErrors.keyHeaderName}</p>
                      {/if}
                    {/if}

                    <div class="flex items-center justify-between gap-2">
                      <span class="text-[11px] text-slate-300">Extra headers</span>
                      <button
                        type="button"
                        disabled={advancedEdit.extraHeaders.length >= MAX_EXTRA_HEADERS}
                        onclick={() => advancedEdit.extraHeaders.push({ name: '', value: '' })}
                        class="rounded-lg bg-white/10 hover:bg-emerald-500/25 disabled:opacity-40 px-2 py-1 text-[11px] text-slate-200 cursor-pointer"
                      >
                        Add header
                      </button>
                    </div>
                    {#each advancedEdit.extraHeaders as header, row}
                      <div class="flex items-center gap-1.5">
                        <input
                          type="text"
                          value={header.name}
                          oninput={(e) => (advancedEdit.extraHeaders[row].name = e.currentTarget.value)}
                          onchange={commitAdvanced}
                          placeholder="Header name"
                          aria-label="Extra header {row + 1} name"
                          spellcheck="false"
                          class="w-2/5 min-w-0 rounded-lg border border-white/10 bg-black/35 px-2.5 py-1.5 text-[11px] font-mono text-slate-100 outline-none focus:border-emerald-400/50"
                        />
                        <input
                          type="text"
                          value={header.value}
                          oninput={(e) => (advancedEdit.extraHeaders[row].value = e.currentTarget.value)}
                          onchange={commitAdvanced}
                          placeholder="Value"
                          aria-label="Extra header {row + 1} value"
                          spellcheck="false"
                          class="flex-1 min-w-0 rounded-lg border border-white/10 bg-black/35 px-2.5 py-1.5 text-[11px] font-mono text-slate-100 outline-none focus:border-emerald-400/50"
                        />
                        <button
                          type="button"
                          onclick={() => {
                            advancedEdit.extraHeaders.splice(row, 1);
                            commitAdvanced();
                          }}
                          title="Remove this header"
                          aria-label="Remove extra header {row + 1}"
                          class="rounded-lg bg-white/10 hover:bg-rose-500/25 p-1.5 text-slate-300 cursor-pointer"
                        >
                          <Trash2 class="w-3.5 h-3.5" />
                        </button>
                      </div>
                      {#if advancedErrors.headers[row]}
                        <p class="text-[10px] leading-snug break-words text-rose-300">{advancedErrors.headers[row]}</p>
                      {/if}
                    {/each}
                    {#if advancedErrors.headerList}
                      <p class="text-[10px] leading-snug text-rose-300">{advancedErrors.headerList}</p>
                    {/if}
                    <p class="text-[10px] text-slate-400">
                      Saved in settings protected for this Windows user. Put account secrets in the API key field.
                    </p>

                    <span class="text-[11px] text-slate-300">Extra body JSON</span>
                    <textarea
                      rows="3"
                      value={advancedEdit.extraBody}
                      oninput={(e) => (advancedEdit.extraBody = e.currentTarget.value)}
                      onchange={commitAdvanced}
                      placeholder={'{ "key": "value" }'}
                      aria-label="Extra body JSON"
                      title="Fields added at the top level of each chat request"
                      spellcheck="false"
                      class="w-full rounded-lg border border-white/10 bg-black/35 px-2.5 py-1.5 text-[11px] font-mono text-slate-100 outline-none focus:border-emerald-400/50 resize-y"
                    ></textarea>
                    {#if advancedErrors.extraBody}
                      <p class="text-[10px] leading-snug break-words text-rose-300">{advancedErrors.extraBody}</p>
                    {/if}

                    <div class="flex items-center justify-between gap-2">
                      <span class="text-[11px] text-slate-300">Response wait (seconds)</span>
                      <input
                        type="text"
                        inputmode="numeric"
                        value={timeoutText}
                        oninput={(e) => (timeoutText = e.currentTarget.value)}
                        onchange={commitAdvanced}
                        placeholder="Default"
                        aria-label="Response wait in seconds"
                        title="Time to wait for the answer to start. Empty keeps the default."
                        class="w-24 rounded-lg border border-white/10 bg-black/35 px-2.5 py-1.5 text-[11px] font-mono text-slate-100 outline-none focus:border-emerald-400/50"
                      />
                    </div>
                    {#if advancedErrors.timeoutSecs}
                      <p class="text-[10px] leading-snug text-rose-300">{advancedErrors.timeoutSecs}</p>
                    {/if}
                  </div>
                {/if}
              {/if}
              {#if routeTests[route.provider]}
                {@const test = routeTests[route.provider]}
                <p
                  data-testid="route-test-{route.provider}"
                  class="text-[10px] leading-snug break-words {test.ok ? 'text-emerald-300' : 'text-rose-300'}"
                >
                  {test.text}
                </p>
              {/if}
            </div>
          {/each}
        </div>
