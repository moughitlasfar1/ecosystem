import type { AccentId, ThemeMode } from './types';

interface SurfacePalette {
  bg: string;
  surface: string;
  surfaceAlt: string;
  surfaceHigh: string;
  ink: string;
  inkMuted: string;
  outline: string;
  danger: string;
  dangerSoft: string;
}

interface AccentPalette {
  label: string;
  light: string;
  lightSoft: string;
  lightInk: string;
  dark: string;
  darkSoft: string;
  darkInk: string;
}

const SURFACES: Record<ThemeMode, SurfacePalette> = {
  light: {
    bg: '#f1f1fa',
    surface: '#ffffff',
    surfaceAlt: '#e9e8f6',
    surfaceHigh: '#dcdaf0',
    ink: '#191a24',
    inkMuted: '#53556d',
    outline: '#c6c5dc',
    danger: '#ba1a1a',
    dangerSoft: '#ffdad6',
  },
  graphite: {
    bg: '#16171d',
    surface: '#1e2028',
    surfaceAlt: '#252834',
    surfaceHigh: '#2e3241',
    ink: '#eceef7',
    inkMuted: '#9fa6bc',
    outline: '#353949',
    danger: '#ff7a7a',
    dangerSoft: '#3a1f22',
  },
  midnight: {
    bg: '#0c1220',
    surface: '#121b2e',
    surfaceAlt: '#19253e',
    surfaceHigh: '#223151',
    ink: '#e8eefc',
    inkMuted: '#90a3c7',
    outline: '#2b3d61',
    danger: '#ff8a8a',
    dangerSoft: '#381b25',
  },
  'pure-black': {
    bg: '#000000',
    surface: '#0d0d10',
    surfaceAlt: '#16161b',
    surfaceHigh: '#222229',
    ink: '#f4f4f8',
    inkMuted: '#9b9ba8',
    outline: '#2c2c35',
    danger: '#ff7f7f',
    dangerSoft: '#331717',
  },
};

export const ACCENTS: Record<AccentId, AccentPalette> = {
  indigo: {
    label: 'Indigo',
    light: '#3f43b0',
    lightSoft: '#d6d6fa',
    lightInk: '#ffffff',
    dark: '#9098ff',
    darkSoft: '#26294b',
    darkInk: '#0f1230',
  },
  teal: {
    label: 'Teal',
    light: '#00696b',
    lightSoft: '#bdf0f1',
    lightInk: '#ffffff',
    dark: '#5ed5d8',
    darkSoft: '#153436',
    darkInk: '#042223',
  },
  coral: {
    label: 'Coral',
    light: '#a63b1f',
    lightSoft: '#ffdbd0',
    lightInk: '#ffffff',
    dark: '#ff9a7a',
    darkSoft: '#3e231c',
    darkInk: '#361108',
  },
  sage: {
    label: 'Sage',
    light: '#2f6a47',
    lightSoft: '#c5eed5',
    lightInk: '#ffffff',
    dark: '#7cd8a0',
    darkSoft: '#1c3526',
    darkInk: '#0b2515',
  },
  amber: {
    label: 'Amber',
    light: '#8c5a00',
    lightSoft: '#ffdfb0',
    lightInk: '#ffffff',
    dark: '#f5bf5b',
    darkSoft: '#3b2b10',
    darkInk: '#2c1c00',
  },
  violet: {
    label: 'Violet',
    light: '#6d39a8',
    lightSoft: '#e8d6ff',
    lightInk: '#ffffff',
    dark: '#c59bff',
    darkSoft: '#302046',
    darkInk: '#200b38',
  },
};

export function applyTheme(mode: ThemeMode, accent: AccentId) {
  const s = SURFACES[mode] ?? SURFACES.graphite;
  const a = ACCENTS[accent] ?? ACCENTS.indigo;
  const isLight = mode === 'light';
  const root = document.documentElement;
  root.style.colorScheme = isLight ? 'light' : 'dark';
  root.style.setProperty('--bg', s.bg);
  root.style.setProperty('--surface', s.surface);
  root.style.setProperty('--surface-alt', s.surfaceAlt);
  root.style.setProperty('--surface-high', s.surfaceHigh);
  root.style.setProperty('--ink', s.ink);
  root.style.setProperty('--ink-muted', s.inkMuted);
  root.style.setProperty('--outline', s.outline);
  root.style.setProperty('--danger', s.danger);
  root.style.setProperty('--danger-soft', s.dangerSoft);
  root.style.setProperty('--accent', isLight ? a.light : a.dark);
  root.style.setProperty('--accent-soft', isLight ? a.lightSoft : a.darkSoft);
  root.style.setProperty('--accent-ink', isLight ? a.lightInk : a.darkInk);
}
