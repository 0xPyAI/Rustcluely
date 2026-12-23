<script lang="ts">
  interface Props {
    openTick?: number;
    onConfirmRegion: (rect: { x: number; y: number; width: number; height: number }) => void;
    onCancel: () => void;
  }

  let { openTick = 0, onConfirmRegion, onCancel }: Props = $props();

  let dragging = $state(false);
  let captured = $state(false);
  let startX = $state(0);
  let startY = $state(0);
  let currentX = $state(0);
  let currentY = $state(0);
  let overlayEl = $state<HTMLDivElement | null>(null);
  let activePointerId = $state<number | null>(null);

  // Reset captured state every time the persistent Snipper window opens again.
  $effect(() => {
    void openTick;
    captured = false;
    dragging = false;
    activePointerId = null;
  });

  const selection = $derived.by(() => {
    const x = Math.min(startX, currentX);
    const y = Math.min(startY, currentY);
    const width = Math.abs(currentX - startX);
    const height = Math.abs(currentY - startY);
    return { x, y, width, height };
  });

  const badgeNearBottom = $derived(
    typeof window !== 'undefined' && selection.y + selection.height > window.innerHeight - 30
  );

  function releaseActivePointer() {
    if (overlayEl && activePointerId !== null) {
      try {
        if (
          typeof overlayEl.hasPointerCapture === 'function' &&
          overlayEl.hasPointerCapture(activePointerId)
        ) {
          overlayEl.releasePointerCapture(activePointerId);
        }
      } catch {
        // Ignore release errors
      }
    }
    activePointerId = null;
  }

  function cancelOverlay() {
    releaseActivePointer();
    dragging = false;
    captured = false;
    onCancel();
  }

  function handlePointerDown(e: PointerEvent & { currentTarget: HTMLDivElement }) {
    if (e.button !== 0 || dragging) return;
    activePointerId = e.pointerId;
    try {
      e.currentTarget.setPointerCapture?.(e.pointerId);
    } catch {
      // Ignore synthetic pointer capture rejection in tests
    }
    captured = false;
    dragging = true;
    startX = e.clientX;
    currentX = e.clientX;
    startY = e.clientY;
    currentY = e.clientY;
  }

  function handlePointerMove(e: PointerEvent) {
    if (!dragging || e.pointerId !== activePointerId) return;
    currentX = e.clientX;
    currentY = e.clientY;
  }

  function finalizeSelection() {
    if (!dragging) return;
    const rect = {
      x: Math.round(selection.x),
      y: Math.round(selection.y),
      width: Math.round(selection.width),
      height: Math.round(selection.height),
    };
    const valid = selection.width >= 12 && selection.height >= 12;
    dragging = false;
    releaseActivePointer();
    if (valid) {
      captured = true;
      onConfirmRegion(rect);
    } else {
      // A click or tiny slip keeps the overlay open so the user can drag again.
      captured = false;
      startX = 0;
      startY = 0;
      currentX = 0;
      currentY = 0;
    }
  }

  function handlePointerUp(e: PointerEvent) {
    if (!dragging || e.pointerId !== activePointerId) return;
    finalizeSelection();
  }

  function handlePointerCancel(e: PointerEvent) {
    if (!dragging || e.pointerId !== activePointerId) return;
    releaseActivePointer();
    dragging = false;
    captured = false;
  }

  function handleKeyDown(e: KeyboardEvent) {
    if (e.key === 'Escape' && !e.repeat) {
      cancelOverlay();
    }
  }
</script>

<svelte:window onkeydown={handleKeyDown} />

{#if !captured}
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  bind:this={overlayEl}
  onpointerdown={handlePointerDown}
  onpointermove={handlePointerMove}
  onpointerup={handlePointerUp}
  onpointercancel={handlePointerCancel}
  oncontextmenu={(e) => {
    e.preventDefault();
    cancelOverlay();
  }}
  class="fixed inset-0 bg-black/35 cursor-crosshair select-none touch-none"
>
  <div class="fixed top-4 left-1/2 -translate-x-1/2 rounded-full border border-white/15 bg-[#0b0d12]/90 px-4 py-1.5 text-[11px] font-mono text-slate-200 pointer-events-none shadow-lg">
    Drag across region to capture & solve · Esc or Right-Click to cancel
  </div>

  {#if dragging && selection.width > 4 && selection.height > 4}
    <div
      class="fixed border-2 border-emerald-400 bg-emerald-400/10 shadow-[0_0_0_9999px_rgba(0,0,0,0.45)] pointer-events-none"
      style="left:{selection.x}px; top:{selection.y}px; width:{selection.width}px; height:{selection.height}px;"
    >
      <span
        class="absolute left-0 rounded bg-[#0b0d12]/90 px-1.5 py-0.5 text-[10px] font-mono text-emerald-300 {badgeNearBottom
          ? '-top-6'
          : '-bottom-6'}"
      >
        {Math.round(selection.width)} × {Math.round(selection.height)}
      </span>
    </div>
  {/if}
</div>
{/if}
