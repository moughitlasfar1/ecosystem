/**
 * Silent reconnect grace tracker (default 3000ms) so brief Wi-Fi drops or
 * laptop wake transitions don't immediately flash amber/offline status dots.
 */
export class ConnectionGraceController {
  private readonly graceMs: number;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private rawConnected = false;
  private displayedConnected = false;
  private readonly onChange: (connected: boolean) => void;

  constructor(onChange: (connected: boolean) => void, graceMs = 3000) {
    this.onChange = onChange;
    this.graceMs = graceMs;
  }

  get connected(): boolean {
    return this.displayedConnected;
  }

  update(nextRaw: boolean): boolean {
    this.rawConnected = nextRaw;
    if (nextRaw) {
      if (this.timer !== null) {
        clearTimeout(this.timer);
        this.timer = null;
      }
      if (!this.displayedConnected) {
        this.displayedConnected = true;
        this.onChange(true);
      }
      return this.displayedConnected;
    }

    if (!this.displayedConnected || this.timer !== null) {
      return this.displayedConnected;
    }

    this.timer = setTimeout(() => {
      this.timer = null;
      if (!this.rawConnected && this.displayedConnected) {
        this.displayedConnected = false;
        this.onChange(false);
      }
    }, this.graceMs);

    return this.displayedConnected;
  }

  dispose(): void {
    if (this.timer !== null) {
      clearTimeout(this.timer);
      this.timer = null;
    }
  }
}

export function chooseSmartInitialTarget(input: {
  tvPlaying: boolean;
  pcPlaying: boolean;
  pcConnected: boolean;
  tvConnected: boolean;
}): 'pc' | 'phone' | 'tv' {
  if (input.tvPlaying) return 'tv';
  if (input.pcPlaying || input.pcConnected) return 'pc';
  if (input.tvConnected) return 'tv';
  return 'pc';
}
