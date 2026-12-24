<script lang="ts">
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import ecosystemMark from '../assets/ecosystem-mark.png';

  export type TargetDevice = 'pc' | 'phone' | 'tv';

  interface DeviceOption {
    id: TargetDevice;
    label: string;
    connected: boolean;
  }

  let {
    activeTarget,
    devices,
    anyConnected,
    attentionCount = 0,
    drawerOpen = false,
    onSelectTarget,
    onToggleDrawer,
    onClose,
  }: {
    activeTarget: TargetDevice;
    devices: DeviceOption[];
    anyConnected: boolean;
    attentionCount?: number;
    drawerOpen?: boolean;
    onSelectTarget: (target: TargetDevice) => void;
    onToggleDrawer: () => void;
    onClose: () => void;
  } = $props();

  function startDrag(e: MouseEvent) {
    if (e.button !== 0) return;
    const target = e.target as HTMLElement | null;
    if (target?.closest('button, input, a')) return;
    getCurrentWindow().startDragging().catch(() => {});
  }
</script>

<header class="top-chrome">
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="title-row" onmousedown={startDrag}>
    <div class="brand">
      <img src={ecosystemMark} alt="" width="18" height="18" class="brand-mark" aria-hidden="true" />
      <span
        class="status-dot"
        class:connected={anyConnected}
        class:discovering={!anyConnected}
        aria-label={anyConnected ? 'Connected' : 'Discovering devices'}
      ></span>
      <span class="brand-name">Ecosystem</span>
    </div>

    <div class="chrome-actions">
      <button
        type="button"
        class="icon-btn"
        class:active={drawerOpen}
        onclick={onToggleDrawer}
        title="Network & Security"
        aria-label="Open Network & Security"
        aria-expanded={drawerOpen}
      >
        <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M12 3l8 3v6c0 5-3.5 8-8 9-4.5-1-8-4-8-9V6z" />
        </svg>
        {#if attentionCount > 0}
          <span class="attn-dot" aria-label={`${attentionCount} pending`}></span>
        {/if}
      </button>

      <button
        type="button"
        class="icon-btn"
        onclick={onClose}
        title="Hide (Esc)"
        aria-label="Hide popover"
      >
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" aria-hidden="true">
          <path d="M18 6L6 18M6 6l12 12" />
        </svg>
      </button>
    </div>
  </div>

  <div class="device-strip" role="tablist" aria-label="Target device">
    {#each devices as dev (dev.id)}
      <button
        type="button"
        role="tab"
        aria-selected={activeTarget === dev.id}
        class="device-pill"
        class:selected={activeTarget === dev.id}
        onclick={() => onSelectTarget(dev.id)}
      >
        <span
          class="pill-dot"
          class:connected={dev.connected}
          class:discovering={!dev.connected}
          aria-hidden="true"
        ></span>
        <span class="pill-label">{dev.label}</span>
      </button>
    {/each}
  </div>
</header>

<style>
  .top-chrome {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 12px 14px 4px;
    flex-shrink: 0;
  }

  .title-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    cursor: grab;
    user-select: none;
  }

  .title-row:active {
    cursor: grabbing;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .brand-mark {
    display: block;
    flex-shrink: 0;
    border-radius: 4px;
  }

  .brand-name {
    font-size: 14px;
    font-weight: 800;
    letter-spacing: -0.02em;
    color: var(--m3-ink);
  }

  .status-dot {
    width: 9px;
    height: 9px;
    border-radius: 999px;
    flex-shrink: 0;
  }

  .status-dot.connected,
  .pill-dot.connected {
    background: var(--status-connected);
  }

  .status-dot.discovering {
    background: var(--status-discovering);
    animation: amber-pulse 1.5s var(--ease-out) infinite;
  }

  .pill-dot.discovering {
    background: var(--status-discovering);
    opacity: 0.85;
  }

  @keyframes amber-pulse {
    0%, 100% {
      opacity: 1;
      transform: scale(1);
    }
    50% {
      opacity: 0.45;
      transform: scale(0.95);
    }
  }

  .chrome-actions {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .icon-btn {
    position: relative;
    width: 30px;
    height: 30px;
    border: none;
    border-radius: 10px;
    background: transparent;
    color: var(--m3-ink-muted);
    display: grid;
    place-items: center;
    cursor: pointer;
    padding: 0;
  }

  .icon-btn:hover {
    background: var(--md-sys-color-surface-container-high);
    color: var(--m3-ink);
  }

  .icon-btn.active {
    background: var(--m3-primary-container);
    color: var(--m3-on-primary-container);
  }

  .attn-dot {
    position: absolute;
    top: 4px;
    right: 4px;
    width: 7px;
    height: 7px;
    border-radius: 999px;
    background: var(--m3-coral);
  }

  .device-strip {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 6px;
    padding: 4px;
    border-radius: 14px;
    background: var(--md-sys-color-surface-container);
    border: 1px solid var(--m3-card-border);
  }

  .device-pill {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    height: 34px;
    padding: 0 8px;
    border: none;
    border-radius: 10px;
    background: transparent;
    color: var(--m3-ink-muted);
    font-size: 12px;
    font-weight: 700;
    cursor: pointer;
    min-width: 0;
  }

  .device-pill:hover:not(.selected) {
    color: var(--m3-ink);
    opacity: 0.9;
  }

  .device-pill.selected {
    background: var(--m3-surface);
    color: var(--m3-ink);
    box-shadow: 0 1px 3px rgba(0, 0, 0, 0.12);
  }

  .pill-dot {
    width: 6px;
    height: 6px;
    border-radius: 999px;
    flex-shrink: 0;
  }

  .pill-label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
