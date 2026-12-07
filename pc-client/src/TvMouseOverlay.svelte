<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { getCurrentWebview } from '@tauri-apps/api/webview';

  type MouseBtn = 'left' | 'right' | 'middle';

  let captureEl: HTMLElement | null = null;
  let pointerLocked = $state(false);
  let gain = $state(readSavedGain());

  let lastClientX: number | null = null;
  let lastClientY: number | null = null;
  let pendingDx = 0;
  let pendingDy = 0;
  let flushTimer: ReturnType<typeof setTimeout> | null = null;
  const heldButtons = new Set<MouseBtn>();

  function readSavedGain(): number {
    try {
      const raw = localStorage.getItem('ecosystem_tv_mouse_gain');
      const parsed = raw ? Number(raw) : 1.5;
      if (Number.isFinite(parsed) && parsed >= 0.5 && parsed <= 4.0) {
        return parsed;
      }
    } catch {
      // ignore storage failure
    }
    return 1.5;
  }

  function setGain(next: number) {
    gain = next;
    try {
      localStorage.setItem('ecosystem_tv_mouse_gain', String(next));
    } catch {
      // ignore
    }
  }

  function mapButton(btn: number): MouseBtn {
    if (btn === 2) return 'right';
    if (btn === 1) return 'middle';
    return 'left';
  }

  function requestLockSafe() {
    if (!captureEl) return;
    try {
      const res = captureEl.requestPointerLock?.() as unknown as Promise<void> | undefined;
      if (res && typeof res.catch === 'function') {
        res.catch(() => {});
      }
    } catch {
      // Fallback relative tracking handles WebKitGTK / compositors that gate pointer lock
    }
  }

  function flushMove() {
    if (Math.abs(pendingDx) > 0.05 || Math.abs(pendingDy) > 0.05) {
      const dx = pendingDx;
      const dy = pendingDy;
      pendingDx = 0;
      pendingDy = 0;
      invoke('send_device_mouse_move', { target: 'tv', dx, dy }).catch(() => {});
    }
  }

  function queueMove(dx: number, dy: number) {
    pendingDx += dx * gain;
    pendingDy += dy * gain;
    if (flushTimer !== null) return;
    flushMove();
    flushTimer = setTimeout(() => {
      flushTimer = null;
      flushMove();
    }, 8);
  }

  function releaseHeldButtons() {
    for (const button of Array.from(heldButtons)) {
      heldButtons.delete(button);
      invoke('send_device_mouse_click', { target: 'tv', button, state: 'up' }).catch(() => {});
    }
  }

  function resetCaptureState() {
    if (flushTimer !== null) {
      clearTimeout(flushTimer);
      flushTimer = null;
    }
    flushMove();
    releaseHeldButtons();
    lastClientX = null;
    lastClientY = null;
    if (captureEl && document.pointerLockElement === captureEl) {
      try {
        document.exitPointerLock?.();
      } catch {
        // ignore
      }
    }
    pointerLocked = false;
  }

  async function exitOverlay() {
    resetCaptureState();
    await invoke('close_tv_mouse_overlay').catch(() => {});
  }

  function onSurfaceMove(e: MouseEvent) {
    let dx = 0;
    let dy = 0;
    if (pointerLocked && captureEl && document.pointerLockElement === captureEl) {
      dx = e.movementX;
      dy = e.movementY;
    } else {
      if (lastClientX !== null && lastClientY !== null) {
        dx = e.clientX - lastClientX;
        dy = e.clientY - lastClientY;
      }
      lastClientX = e.clientX;
      lastClientY = e.clientY;
    }
    if (dx !== 0 || dy !== 0) {
      queueMove(dx, dy);
    }
  }

  function onSurfaceMouseDown(e: MouseEvent) {
    e.preventDefault();
    captureEl?.focus();
    if (!pointerLocked) {
      requestLockSafe();
    }
    lastClientX = e.clientX;
    lastClientY = e.clientY;
    const button = mapButton(e.button);
    heldButtons.add(button);
    flushMove();
    invoke('send_device_mouse_click', { target: 'tv', button, state: 'down' }).catch(() => {});
  }

  function onSurfaceMouseUp(e: MouseEvent) {
    const button = mapButton(e.button);
    if (!heldButtons.has(button)) return;
    heldButtons.delete(button);
    flushMove();
    invoke('send_device_mouse_click', { target: 'tv', button, state: 'up' }).catch(() => {});
  }

  function onSurfaceWheel(e: WheelEvent) {
    e.preventDefault();
    const scale = e.deltaMode === 1 ? 1.0 : 1 / 40;
    const dx = e.deltaX * scale;
    const dy = e.deltaY * scale;
    if (Math.abs(dx) > 0.01 || Math.abs(dy) > 0.01) {
      invoke('send_device_mouse_scroll', { target: 'tv', dx, dy }).catch(() => {});
    }
  }

  async function onKeyDown(e: KeyboardEvent) {
    if (e.key === 'Escape' || (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === 'm')) {
      e.preventDefault();
      await exitOverlay();
      return;
    }
    e.preventDefault();
    if (e.key === 'ArrowUp') {
      await invoke('send_device_key', { target: 'tv', key: 'DpadUp' }).catch(() => {});
    } else if (e.key === 'ArrowDown') {
      await invoke('send_device_key', { target: 'tv', key: 'DpadDown' }).catch(() => {});
    } else if (e.key === 'ArrowLeft') {
      await invoke('send_device_key', { target: 'tv', key: 'DpadLeft' }).catch(() => {});
    } else if (e.key === 'ArrowRight') {
      await invoke('send_device_key', { target: 'tv', key: 'DpadRight' }).catch(() => {});
    } else if (e.key === 'Enter') {
      await invoke('send_device_key', { target: 'tv', key: 'Return' }).catch(() => {});
    } else if (e.key === 'Backspace') {
      await invoke('send_device_key', { target: 'tv', key: 'Backspace' }).catch(() => {});
    } else if (e.key === 'Home') {
      await invoke('send_device_key', { target: 'tv', key: 'Home' }).catch(() => {});
    } else if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
      await invoke('send_device_text', { target: 'tv', text: e.key }).catch(() => {});
    }
  }

  onMount(() => {
    captureEl?.focus();
    const onLockChange = () => {
      pointerLocked = !!captureEl && document.pointerLockElement === captureEl;
    };
    const onBlur = () => {
      releaseHeldButtons();
      lastClientX = null;
      lastClientY = null;
    };
    let unlistenState: (() => void) | null = null;
    getCurrentWebview()
      .listen<boolean>('tv-mouse-overlay-state', (ev) => {
        if (ev.payload) {
          lastClientX = null;
          lastClientY = null;
          releaseHeldButtons();
          captureEl?.focus();
          requestLockSafe();
        } else {
          resetCaptureState();
        }
      })
      .then((fn) => {
        unlistenState = fn;
      })
      .catch(() => {});

    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('blur', onBlur);
    document.addEventListener('pointerlockchange', onLockChange);
    return () => {
      resetCaptureState();
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('blur', onBlur);
      document.removeEventListener('pointerlockchange', onLockChange);
      if (unlistenState) unlistenState();
    };
  });
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex a11y_no_noninteractive_element_interactions -->
<div
  bind:this={captureEl}
  class="tv-overlay-surface"
  tabindex="0"
  role="application"
  aria-label="Android TV Background Mouse Control Overlay"
  onmousemove={onSurfaceMove}
  onmousedown={onSurfaceMouseDown}
  onmouseup={onSurfaceMouseUp}
  onwheel={onSurfaceWheel}
  oncontextmenu={(e) => e.preventDefault()}
>
  <div
    class="tv-overlay-hud"
    role="toolbar"
    aria-label="TV Mouse Controls"
    tabindex="-1"
    onmousemove={(e) => e.stopPropagation()}
    onmousedown={(e) => e.stopPropagation()}
    onmouseup={(e) => e.stopPropagation()}
    onwheel={(e) => e.stopPropagation()}
  >
    <span class="hud-dot"></span>
    <div class="hud-copy">
      <strong>Controlling Android TV Cursor</strong>
      <span>Left = Click/Drag · Right = Back · Wheel = Scroll · Esc / Ctrl+Shift+M to Exit</span>
    </div>
    <div class="hud-actions">
      <div class="hud-gain-group" role="group" aria-label="Pointer Speed">
        {#each [1.0, 1.5, 2.2] as speed}
          <button
            class="hud-chip"
            class:active={Math.abs(gain - speed) < 0.05}
            onclick={() => setGain(speed)}
          >
            {speed.toFixed(1)}×
          </button>
        {/each}
      </div>
      <button class="hud-btn" onclick={() => invoke('send_device_key', { target: 'tv', key: 'Back' })}>
        Back
      </button>
      <button class="hud-btn" onclick={() => invoke('send_device_key', { target: 'tv', key: 'Home' })}>
        Home
      </button>
      <button class="hud-btn" onclick={() => invoke('hide_device_mouse', { target: 'tv' })}>
        Hide Cursor
      </button>
      <button class="hud-btn hud-exit" onclick={exitOverlay}>
        Exit (Esc)
      </button>
    </div>
  </div>
</div>

<style>
  .tv-overlay-surface {
    position: fixed;
    inset: 0;
    width: 100vw;
    height: 100vh;
    background: rgba(8, 13, 22, 0.04);
    box-shadow: inset 0 0 0 2px rgba(45, 212, 191, 0.65);
    cursor: none;
    user-select: none;
    outline: none;
    display: flex;
    justify-content: center;
    align-items: flex-start;
    padding-top: 18px;
  }

  .tv-overlay-hud {
    cursor: default;
    pointer-events: auto;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 14px;
    border-radius: 999px;
    background: rgba(15, 23, 42, 0.9);
    color: #f8fafc;
    border: 1px solid rgba(45, 212, 191, 0.45);
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.45);
    backdrop-filter: blur(12px);
    max-width: calc(100vw - 32px);
    flex-wrap: wrap;
  }

  .hud-dot {
    width: 10px;
    height: 10px;
    border-radius: 999px;
    background: #2dd4bf;
    box-shadow: 0 0 10px rgba(45, 212, 191, 0.9);
    flex-shrink: 0;
  }

  .hud-copy {
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: 12px;
    line-height: 1.25;
  }

  .hud-copy strong {
    font-size: 13px;
    color: #f8fafc;
  }

  .hud-copy span {
    font-size: 11px;
    color: #cbd5e1;
  }

  .hud-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }

  .hud-gain-group {
    display: inline-flex;
    background: rgba(255, 255, 255, 0.08);
    border-radius: 999px;
    padding: 2px;
    gap: 2px;
  }

  .hud-chip,
  .hud-btn {
    border: 1px solid rgba(255, 255, 255, 0.14);
    background: rgba(255, 255, 255, 0.1);
    color: #f8fafc;
    border-radius: 999px;
    padding: 5px 10px;
    font-size: 11px;
    font-weight: 600;
    cursor: pointer;
  }

  .hud-chip {
    border-color: transparent;
    background: transparent;
    padding: 4px 8px;
  }

  .hud-chip.active {
    background: #2dd4bf;
    color: #042f2e;
  }

  .hud-btn:hover,
  .hud-chip:hover:not(.active) {
    background: rgba(255, 255, 255, 0.2);
  }

  .hud-exit {
    background: #f43f5e;
    border-color: rgba(255, 255, 255, 0.2);
    color: #ffffff;
  }

  .hud-exit:hover {
    background: #e11d48;
  }
</style>
