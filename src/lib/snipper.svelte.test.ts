// @vitest-environment jsdom
import { flushSync, mount, unmount } from 'svelte';
import { describe, expect, it, vi } from 'vitest';
import SnipperOverlay from '../windows/SnipperOverlay.svelte';

function pointerEvent(
  type: string,
  init: MouseEventInit & { pointerId?: number } = {}
): PointerEvent {
  const event = new PointerEvent(type, { bubbles: true, ...init });
  Object.defineProperty(event, 'pointerId', {
    value: init.pointerId ?? 0,
    configurable: true,
  });
  return event;
}

function mountOverlay() {
  const target = document.createElement('div');
  document.body.appendChild(target);
  const onConfirmRegion = vi.fn();
  const onCancel = vi.fn();
  const instance = mount(SnipperOverlay, {
    target,
    props: { openTick: 0, onConfirmRegion, onCancel },
  });
  flushSync();
  const box = () => target.querySelector('.cursor-crosshair') as HTMLDivElement;
  const done = () => {
    unmount(instance);
    target.remove();
  };
  return { box, onConfirmRegion, onCancel, done };
}

describe('SnipperOverlay consecutive captures', () => {
  it('resets captured state cleanly when openTick increments', () => {
    const target = document.createElement('div');
    document.body.appendChild(target);

    const onConfirmRegion = vi.fn();
    const state = $state({ tick: 0 });
    const instance = mount(SnipperOverlay, {
      target,
      props: {
        get openTick() {
          return state.tick;
        },
        onConfirmRegion,
        onCancel: vi.fn(),
      },
    });
    flushSync();

    const doDrag = (x1: number, y1: number, x2: number, y2: number) => {
      const box = target.querySelector('.cursor-crosshair') as HTMLDivElement;
      expect(box).not.toBeNull();
      box.dispatchEvent(pointerEvent('pointerdown', { button: 0, clientX: x1, clientY: y1 }));
      box.dispatchEvent(pointerEvent('pointermove', { clientX: x2, clientY: y2 }));
      box.dispatchEvent(pointerEvent('pointerup', { button: 0, clientX: x2, clientY: y2 }));
      flushSync();
    };

    doDrag(10, 10, 210, 160);
    expect(onConfirmRegion).toHaveBeenCalledTimes(1);
    expect(target.querySelector('.cursor-crosshair')).toBeNull();

    state.tick = 1;
    flushSync();
    doDrag(20, 20, 180, 140);
    expect(onConfirmRegion).toHaveBeenCalledTimes(2);

    unmount(instance);
    target.remove();
  });
});

describe('SnipperOverlay pointer isolation and cancel behavior', () => {
  it('ignores secondary pointers while dragging and only completes on the active pointer', () => {
    const ui = mountOverlay();
    ui.box().dispatchEvent(pointerEvent('pointerdown', { button: 0, pointerId: 1, clientX: 20, clientY: 20 }));
    ui.box().dispatchEvent(pointerEvent('pointermove', { pointerId: 1, clientX: 100, clientY: 100 }));
    // Second finger touches down and moves: must not move or finish pointer 1's selection.
    ui.box().dispatchEvent(pointerEvent('pointerdown', { button: 0, pointerId: 2, clientX: 400, clientY: 400 }));
    ui.box().dispatchEvent(pointerEvent('pointermove', { pointerId: 2, clientX: 5, clientY: 5 }));
    ui.box().dispatchEvent(pointerEvent('pointerup', { button: 0, pointerId: 2, clientX: 5, clientY: 5 }));
    flushSync();
    expect(ui.onConfirmRegion).not.toHaveBeenCalled();
    expect(ui.box()).not.toBeNull();

    ui.box().dispatchEvent(pointerEvent('pointermove', { pointerId: 1, clientX: 220, clientY: 170 }));
    ui.box().dispatchEvent(pointerEvent('pointerup', { button: 0, pointerId: 1, clientX: 220, clientY: 170 }));
    flushSync();
    expect(ui.onConfirmRegion).toHaveBeenCalledTimes(1);
    expect(ui.onConfirmRegion).toHaveBeenCalledWith({ x: 20, y: 20, width: 200, height: 150 });
    ui.done();
  });

  it('keeps the overlay open on a tiny selection slip and allows an immediate retry', () => {
    const ui = mountOverlay();
    ui.box().dispatchEvent(pointerEvent('pointerdown', { button: 0, pointerId: 1, clientX: 50, clientY: 50 }));
    ui.box().dispatchEvent(pointerEvent('pointermove', { pointerId: 1, clientX: 56, clientY: 55 }));
    ui.box().dispatchEvent(pointerEvent('pointerup', { button: 0, pointerId: 1, clientX: 56, clientY: 55 }));
    flushSync();

    expect(ui.onConfirmRegion).not.toHaveBeenCalled();
    expect(ui.onCancel).not.toHaveBeenCalled();
    expect(ui.box()).not.toBeNull();

    ui.box().dispatchEvent(pointerEvent('pointerdown', { button: 0, pointerId: 1, clientX: 10, clientY: 10 }));
    ui.box().dispatchEvent(pointerEvent('pointermove', { pointerId: 1, clientX: 110, clientY: 90 }));
    ui.box().dispatchEvent(pointerEvent('pointerup', { button: 0, pointerId: 1, clientX: 110, clientY: 90 }));
    flushSync();
    expect(ui.onConfirmRegion).toHaveBeenCalledWith({ x: 10, y: 10, width: 100, height: 80 });
    ui.done();
  });

  it('keeps the overlay open on pointercancel and cancels on non-repeat Escape only', () => {
    const ui = mountOverlay();
    ui.box().dispatchEvent(pointerEvent('pointerdown', { button: 0, pointerId: 3, clientX: 10, clientY: 10 }));
    ui.box().dispatchEvent(pointerEvent('pointercancel', { pointerId: 3, clientX: 20, clientY: 20 }));
    flushSync();
    expect(ui.onCancel).not.toHaveBeenCalled();
    expect(ui.box()).not.toBeNull();

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', repeat: true, bubbles: true }));
    flushSync();
    expect(ui.onCancel).not.toHaveBeenCalled();

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', repeat: false, bubbles: true }));
    flushSync();
    expect(ui.onCancel).toHaveBeenCalledTimes(1);
    ui.done();
  });
});
