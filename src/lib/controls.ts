import type { ShortcutStatus } from './types';
import { brand } from './brand.svelte';

export const shortcutActions: Record<string,string> = {
  voice: 'Start or stop voice',
  snap: 'Capture full screen',
  snip: 'Select a region',
  get visibility() { return 'Show or hide ' + brand.name; },
  click_through: 'Toggle click-through',
  chat_focus: 'Open chat',
  settings: 'Open or close Preferences',
  pause: 'Pause all or resume',
  panic: 'Hide and erase all chats',
};

export interface Controls {
  paused: boolean;
  storageWarning: string | null;
  shortcuts: ShortcutStatus[];
  togglePause: () => void;
  retrySave: () => void;
}

export const defaultControls: Controls = {
  paused: false,
  storageWarning: null,
  shortcuts: [],
  togglePause: () => {},
  retrySave: () => {},
};

export function assigned(controls: Controls, id: string) {
  return controls.shortcuts.find(s => s.id === id)?.registered ?? '';
}

export function withKey(controls: Controls, id: string, action: string) {
  const key = assigned(controls, id);
  return key ? action + ' (' + key + ')' : action;
}
