import {
  Hct,
  MaterialDynamicColors,
  SchemeTonalSpot,
  hexFromArgb,
} from '@material/material-color-utilities';

export type ThemeMode = 'light' | 'dark' | 'system';

export interface ThemePreset {
  id: string;
  name: string;
  hex: string;
  seed: number;
  darkPreview: string;
  lightPreview: string;
}

export interface ThemeConfig {
  mode: ThemeMode;
  presetId: string;
  seed: number;
}

export function argbUint32FromHex(hex: string): number {
  const clean = hex.replace('#', '').trim();
  const rgb = parseInt(clean.length === 8 ? clean.slice(2) : clean, 16);
  return (0xff000000 | rgb) >>> 0;
}

export const THEME_PRESETS: readonly ThemePreset[] = [
  {
    id: 'midnight_emerald',
    name: 'Midnight Emerald',
    hex: '#174D38',
    seed: argbUint32FromHex('#174D38'),
    darkPreview: '#071D16',
    lightPreview: '#D6F7E8',
  },
  {
    id: 'sunset_coral',
    name: 'Sunset Coral',
    hex: '#E25454',
    seed: argbUint32FromHex('#E25454'),
    darkPreview: '#351016',
    lightPreview: '#FFE5DE',
  },
  {
    id: 'arctic_ice',
    name: 'Arctic Ice',
    hex: '#1E7EA0',
    seed: argbUint32FromHex('#1E7EA0'),
    darkPreview: '#0B2A3D',
    lightPreview: '#E6F8FF',
  },
  {
    id: 'royal_sapphire',
    name: 'Royal Sapphire',
    hex: '#3B82F6',
    seed: argbUint32FromHex('#3B82F6'),
    darkPreview: '#091747',
    lightPreview: '#E6F0FF',
  },
  {
    id: 'champagne_gold',
    name: 'Champagne Gold',
    hex: '#D1A450',
    seed: argbUint32FromHex('#D1A450'),
    darkPreview: '#2E1A05',
    lightPreview: '#FFF5E1',
  },
  {
    id: 'dusty_rose',
    name: 'Dusty Rose',
    hex: '#98546D',
    seed: argbUint32FromHex('#98546D'),
    darkPreview: '#381A27',
    lightPreview: '#F7E4E9',
  },
  {
    id: 'cyber_lime',
    name: 'Cyber Lime',
    hex: '#8FD728',
    seed: argbUint32FromHex('#8FD728'),
    darkPreview: '#0B1405',
    lightPreview: '#EAFED6',
  },
  {
    id: 'teal_ocean',
    name: 'Teal Ocean',
    hex: '#0FA3A8',
    seed: argbUint32FromHex('#0FA3A8'),
    darkPreview: '#062C30',
    lightPreview: '#D9FAF6',
  },
  {
    id: 'amethyst',
    name: 'Amethyst',
    hex: '#7038A5',
    seed: argbUint32FromHex('#7038A5'),
    darkPreview: '#24103D',
    lightPreview: '#F3E8FF',
  },
  {
    id: 'burnt_copper',
    name: 'Burnt Copper',
    hex: '#D2693C',
    seed: argbUint32FromHex('#D2693C'),
    darkPreview: '#3B1F0E',
    lightPreview: '#FCE9D8',
  },
];

const THEME_STORAGE_KEY = 'ecosystem_theme_config_v1';
const DYNAMIC_COLORS = new MaterialDynamicColors();

export function findPresetById(id?: string | null): ThemePreset | undefined {
  if (!id) return undefined;
  return THEME_PRESETS.find((p) => p.id === id);
}

export function findPresetBySeed(seed: number): ThemePreset | undefined {
  const norm = (seed | 0xff000000) >>> 0;
  return THEME_PRESETS.find((p) => p.seed === norm);
}

export function loadSavedTheme(): ThemeConfig {
  const fallback: ThemeConfig = {
    mode: 'system',
    presetId: 'royal_sapphire',
    seed: argbUint32FromHex('#3B82F6'),
  };
  try {
    const raw = localStorage.getItem(THEME_STORAGE_KEY);
    if (!raw) return fallback;
    const parsed = JSON.parse(raw) as Partial<ThemeConfig>;
    const mode: ThemeMode =
      parsed.mode === 'light' || parsed.mode === 'dark' || parsed.mode === 'system'
        ? parsed.mode
        : 'system';
    const seed =
      typeof parsed.seed === 'number' && Number.isFinite(parsed.seed)
        ? (parsed.seed | 0xff000000) >>> 0
        : fallback.seed;
    const preset = findPresetById(parsed.presetId) ?? findPresetBySeed(seed);
    return {
      mode,
      seed,
      presetId: preset?.id ?? parsed.presetId ?? 'custom',
    };
  } catch {
    return fallback;
  }
}

export function saveTheme(config: ThemeConfig): void {
  try {
    localStorage.setItem(THEME_STORAGE_KEY, JSON.stringify(config));
  } catch {
    // Ignore storage quota / private mode failures
  }
}

export function resolveIsDark(mode: ThemeMode): boolean {
  if (mode === 'dark') return true;
  if (mode === 'light') return false;
  if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
    return window.matchMedia('(prefers-color-scheme: dark)').matches;
  }
  return false;
}

export function computeM3Tokens(
  seedArgb: number,
  isDark: boolean,
): Record<string, string> {
  const normalized = (seedArgb | 0xff000000) >>> 0;
  const scheme = new SchemeTonalSpot(Hct.fromInt(normalized), isDark, 0.0);

  return {
    '--md-sys-color-primary': hexFromArgb(DYNAMIC_COLORS.primary().getArgb(scheme)),
    '--md-sys-color-on-primary': hexFromArgb(DYNAMIC_COLORS.onPrimary().getArgb(scheme)),
    '--md-sys-color-primary-container': hexFromArgb(
      DYNAMIC_COLORS.primaryContainer().getArgb(scheme),
    ),
    '--md-sys-color-on-primary-container': hexFromArgb(
      DYNAMIC_COLORS.onPrimaryContainer().getArgb(scheme),
    ),
    '--md-sys-color-secondary': hexFromArgb(DYNAMIC_COLORS.secondary().getArgb(scheme)),
    '--md-sys-color-on-secondary': hexFromArgb(
      DYNAMIC_COLORS.onSecondary().getArgb(scheme),
    ),
    '--md-sys-color-secondary-container': hexFromArgb(
      DYNAMIC_COLORS.secondaryContainer().getArgb(scheme),
    ),
    '--md-sys-color-on-secondary-container': hexFromArgb(
      DYNAMIC_COLORS.onSecondaryContainer().getArgb(scheme),
    ),
    '--md-sys-color-tertiary': hexFromArgb(DYNAMIC_COLORS.tertiary().getArgb(scheme)),
    '--md-sys-color-on-tertiary': hexFromArgb(DYNAMIC_COLORS.onTertiary().getArgb(scheme)),
    '--md-sys-color-tertiary-container': hexFromArgb(
      DYNAMIC_COLORS.tertiaryContainer().getArgb(scheme),
    ),
    '--md-sys-color-on-tertiary-container': hexFromArgb(
      DYNAMIC_COLORS.onTertiaryContainer().getArgb(scheme),
    ),
    '--md-sys-color-surface': hexFromArgb(DYNAMIC_COLORS.surface().getArgb(scheme)),
    '--md-sys-color-surface-container-lowest': hexFromArgb(
      DYNAMIC_COLORS.surfaceContainerLowest().getArgb(scheme),
    ),
    '--md-sys-color-surface-container-low': hexFromArgb(
      DYNAMIC_COLORS.surfaceContainerLow().getArgb(scheme),
    ),
    '--md-sys-color-surface-container': hexFromArgb(
      DYNAMIC_COLORS.surfaceContainer().getArgb(scheme),
    ),
    '--md-sys-color-surface-container-high': hexFromArgb(
      DYNAMIC_COLORS.surfaceContainerHigh().getArgb(scheme),
    ),
    '--md-sys-color-surface-container-highest': hexFromArgb(
      DYNAMIC_COLORS.surfaceContainerHighest().getArgb(scheme),
    ),
    '--md-sys-color-on-surface': hexFromArgb(DYNAMIC_COLORS.onSurface().getArgb(scheme)),
    '--md-sys-color-on-surface-variant': hexFromArgb(
      DYNAMIC_COLORS.onSurfaceVariant().getArgb(scheme),
    ),
    '--md-sys-color-outline': hexFromArgb(DYNAMIC_COLORS.outline().getArgb(scheme)),
    '--md-sys-color-outline-variant': hexFromArgb(
      DYNAMIC_COLORS.outlineVariant().getArgb(scheme),
    ),
    '--md-sys-color-inverse-surface': hexFromArgb(
      DYNAMIC_COLORS.inverseSurface().getArgb(scheme),
    ),
    '--md-sys-color-inverse-on-surface': hexFromArgb(
      DYNAMIC_COLORS.inverseOnSurface().getArgb(scheme),
    ),
    '--md-sys-color-error': hexFromArgb(DYNAMIC_COLORS.error().getArgb(scheme)),
    '--md-sys-color-on-error': hexFromArgb(DYNAMIC_COLORS.onError().getArgb(scheme)),
    '--md-sys-color-error-container': hexFromArgb(
      DYNAMIC_COLORS.errorContainer().getArgb(scheme),
    ),
    '--md-sys-color-on-error-container': hexFromArgb(
      DYNAMIC_COLORS.onErrorContainer().getArgb(scheme),
    ),
  };
}

export function applyThemeToDocument(config: ThemeConfig): boolean {
  const isDark = resolveIsDark(config.mode);
  if (typeof document === 'undefined') return isDark;

  const root = document.documentElement;
  const tokens = computeM3Tokens(config.seed, isDark);
  for (const [key, value] of Object.entries(tokens)) {
    root.style.setProperty(key, value);
  }
  root.style.setProperty(
    '--m3-surface',
    isDark
      ? 'var(--md-sys-color-surface-container)'
      : 'var(--md-sys-color-surface-container-lowest)',
  );
  root.style.setProperty(
    '--m3-surface-soft',
    isDark
      ? 'var(--md-sys-color-surface-container-high)'
      : 'var(--md-sys-color-surface-container-low)',
  );
  root.style.setProperty(
    '--m3-card-border',
    isDark
      ? 'color-mix(in srgb, var(--md-sys-color-outline-variant) 55%, transparent)'
      : 'color-mix(in srgb, var(--md-sys-color-outline-variant) 40%, transparent)',
  );
  root.style.colorScheme = isDark ? 'dark' : 'light';
  root.dataset.theme = isDark ? 'dark' : 'light';
  return isDark;
}

export function subscribeSystemColorScheme(onChange: () => void): () => void {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
    return () => {};
  }
  const mq = window.matchMedia('(prefers-color-scheme: dark)');
  const listener = () => onChange();
  mq.addEventListener('change', listener);
  return () => mq.removeEventListener('change', listener);
}
