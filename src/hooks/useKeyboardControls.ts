/**
 * Global keyboard shortcut and WASD/Arrow manual joystick control hook.
 */

import { useEffect, useRef } from 'react';
import type { NavTab } from '../types';

function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  const tag = target.tagName.toLowerCase();
  if (tag === 'textarea' || tag === 'select' || target.isContentEditable) return true;
  if (tag === 'input') {
    const type = (target as HTMLInputElement).type.toLowerCase();
    return type !== 'range' && type !== 'checkbox' && type !== 'radio' && type !== 'button';
  }
  return false;
}

const DIRECTION_KEYS = new Set(['w', 'a', 's', 'd', 'arrowup', 'arrowdown', 'arrowleft', 'arrowright']);

function computeWasdBearing(keys: Set<string>): number | null {
  let north = 0;
  let east = 0;
  if (keys.has('w') || keys.has('arrowup')) north += 1;
  if (keys.has('s') || keys.has('arrowdown')) north -= 1;
  if (keys.has('d') || keys.has('arrowright')) east += 1;
  if (keys.has('a') || keys.has('arrowleft')) east -= 1;
  if (north === 0 && east === 0) return null;
  return ((Math.atan2(east, north) * 180) / Math.PI + 360) % 360;
}

export interface UseKeyboardControlsOptions {
  activeTab: NavTab;
  guideOpen: boolean;
  onToggleGuide: () => void;
  onCloseGuide: () => void;
  onChangeTab: (tab: NavTab) => void;
  onEmergencyStop: () => void;
  onUndo: () => void;
  onRedo: () => void;
  onJoystickMove: (bearingDeg: number, strength: number) => void;
  onJoystickStop: () => void;
}

/** Registers global shortcuts (F1, Ctrl+1/2/3, Ctrl+Z/Y, Space) and WASD joystick movement. */
export function useKeyboardControls({
  activeTab,
  guideOpen,
  onToggleGuide,
  onCloseGuide,
  onChangeTab,
  onEmergencyStop,
  onUndo,
  onRedo,
  onJoystickMove,
  onJoystickStop,
}: UseKeyboardControlsOptions) {
  const wasdSetRef = useRef<Set<string>>(new Set());

  useEffect(() => {
    const TAB_KEYS: Record<string, NavTab> = { '1': 'plan', '2': 'run', '3': 'system' };

    const handleGlobalShortcuts = (e: KeyboardEvent): boolean => {
      if (e.key === 'F1') { e.preventDefault(); onToggleGuide(); return true; }
      if (e.key === 'Escape' && guideOpen) { e.preventDefault(); onCloseGuide(); return true; }
      if (e.ctrlKey && TAB_KEYS[e.key]) { e.preventDefault(); onChangeTab(TAB_KEYS[e.key]); return true; }
      return false;
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (handleGlobalShortcuts(e) || isEditableTarget(e.target)) return;

      if (e.code === 'Space') { e.preventDefault(); onEmergencyStop(); return; }
      const lower = e.key.toLowerCase();
      if (e.ctrlKey && lower === 'z' && !e.shiftKey) { e.preventDefault(); onUndo(); return; }
      if ((e.ctrlKey && lower === 'y') || (e.ctrlKey && e.shiftKey && lower === 'z')) {
        e.preventDefault();
        onRedo();
        return;
      }

      if (activeTab === 'run' && DIRECTION_KEYS.has(lower)) {
        e.preventDefault();
        wasdSetRef.current.add(lower);
        const b = computeWasdBearing(wasdSetRef.current);
        if (b !== null) onJoystickMove(b, 1);
      }
    };

    const onKeyUp = (e: KeyboardEvent) => {
      const lower = e.key.toLowerCase();
      if (!wasdSetRef.current.has(lower)) return;
      wasdSetRef.current.delete(lower);
      const b = computeWasdBearing(wasdSetRef.current);
      if (b !== null) onJoystickMove(b, 1);
      else onJoystickStop();
    };

    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('keyup', onKeyUp);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('keyup', onKeyUp);
    };
  }, [
    activeTab,
    guideOpen,
    onToggleGuide,
    onCloseGuide,
    onChangeTab,
    onEmergencyStop,
    onUndo,
    onRedo,
    onJoystickMove,
    onJoystickStop,
  ]);
}
