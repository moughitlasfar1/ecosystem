const PC_SETUP_DISMISSED_KEY = 'ecosystem_pc_setup_dismissed_v1';

export interface PcSetupVisibilityInput {
  hasPairedPeer: boolean;
  dismissed: boolean;
  forceOpen?: boolean;
}

/**
 * Shows the PC Hub setup checklist only when incomplete & not dismissed,
 * or when explicitly reopened from Network & Security.
 */
export function shouldShowPcSetupChecklist({
  hasPairedPeer,
  dismissed,
  forceOpen = false,
}: PcSetupVisibilityInput): boolean {
  if (forceOpen) return true;
  if (dismissed) return false;
  return !hasPairedPeer;
}

export function loadPcSetupDismissed(): boolean {
  try {
    return localStorage.getItem(PC_SETUP_DISMISSED_KEY) === 'true';
  } catch {
    return false;
  }
}

export function savePcSetupDismissed(dismissed: boolean): void {
  try {
    localStorage.setItem(PC_SETUP_DISMISSED_KEY, String(dismissed));
  } catch {
    // Ignore storage failures
  }
}
