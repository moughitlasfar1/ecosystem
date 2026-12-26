import type { AccentId, ThemeMode } from './types';

export interface ThemeDefinition {
  id: Exclude<ThemeMode, 'system'>;
  label: string;
  isLight: boolean;
  bg: string;
  sidebarBg: string;
  surface: string;
  surface2: string;
  pillBg: string;
  border: string;
  text: string;
  textMuted: string;
  keepBg: string;
  keepInk: string;
  removeInk: string;
  previewAccent: string;
}

export interface AccentDefinition {
  id: AccentId;
  label: string;
  color: string;
  softLight: string;
  softDark: string;
  ink: string;
}

export const THEMES: ThemeDefinition[] = [
  {
    id: 'light',
    label: 'Light',
    isLight: true,
    bg: '#FFFFFF',
    sidebarBg: '#F1F3F6',
    surface: '#F7F8FA',
    surface2: '#E9EDF2',
    pillBg: '#EEF1F5',
    border: '#DFE4EC',
    text: '#111827',
    textMuted: '#647084',
    keepBg: '#DCFCE7',
    keepInk: '#15803D',
    removeInk: '#DC2626',
    previewAccent: '#2563EB',
  },
  // 12 Distinct Dark Styles
  {
    id: 'dark',
    label: 'Dark',
    isLight: false,
    bg: '#141518',
    sidebarBg: '#1C1E22',
    surface: '#1F2126',
    surface2: '#282B31',
    pillBg: '#23262C',
    border: '#2E323A',
    text: '#F2F4F8',
    textMuted: '#969CA8',
    keepBg: '#163324',
    keepInk: '#4ADE80',
    removeInk: '#F87171',
    previewAccent: '#3B82F6',
  },
  {
    id: 'midnight',
    label: 'Midnight',
    isLight: false,
    bg: '#0B1120',
    sidebarBg: '#111A2E',
    surface: '#141F36',
    surface2: '#1C2B4A',
    pillBg: '#17233C',
    border: '#243559',
    text: '#EAF0FF',
    textMuted: '#8CA0C4',
    keepBg: '#113329',
    keepInk: '#4ADE80',
    removeInk: '#FB7185',
    previewAccent: '#60A5FA',
  },
  {
    id: 'graphite',
    label: 'Graphite',
    isLight: false,
    bg: '#181A1F',
    sidebarBg: '#21242A',
    surface: '#24272E',
    surface2: '#2E323B',
    pillBg: '#282C33',
    border: '#373C47',
    text: '#EEF0F4',
    textMuted: '#9AA1AE',
    keepBg: '#1A3427',
    keepInk: '#5CE08E',
    removeInk: '#FF7D70',
    previewAccent: '#38BDF8',
  },
  {
    id: 'oled-black',
    label: 'OLED Black',
    isLight: false,
    bg: '#000000',
    sidebarBg: '#08080A',
    surface: '#0D0D10',
    surface2: '#17171C',
    pillBg: '#141418',
    border: '#22222A',
    text: '#F7F7FA',
    textMuted: '#8E8F99',
    keepBg: '#0E291A',
    keepInk: '#4ADE80',
    removeInk: '#F87171',
    previewAccent: '#38BDF8',
  },
  {
    id: 'mocha',
    label: 'Mocha',
    isLight: false,
    bg: '#191310',
    sidebarBg: '#231B17',
    surface: '#261E19',
    surface2: '#322721',
    pillBg: '#2C221D',
    border: '#3E3028',
    text: '#F5ECE5',
    textMuted: '#B29F91',
    keepBg: '#1F3424',
    keepInk: '#6EE798',
    removeInk: '#FB9274',
    previewAccent: '#F59E0B',
  },
  {
    id: 'forest',
    label: 'Forest',
    isLight: false,
    bg: '#0B1611',
    sidebarBg: '#12211A',
    surface: '#15271F',
    surface2: '#1E342A',
    pillBg: '#192E24',
    border: '#264234',
    text: '#E6F5EC',
    textMuted: '#86AA96',
    keepBg: '#17402A',
    keepInk: '#4ADE80',
    removeInk: '#FB8074',
    previewAccent: '#10B981',
  },
  {
    id: 'aubergine',
    label: 'Aubergine',
    isLight: false,
    bg: '#160E1D',
    sidebarBg: '#21152B',
    surface: '#251830',
    surface2: '#312140',
    pillBg: '#2B1D38',
    border: '#3F2A52',
    text: '#F4EBFC',
    textMuted: '#AC96C2',
    keepBg: '#1C352A',
    keepInk: '#5CE0A0',
    removeInk: '#FB7185',
    previewAccent: '#C084FC',
  },
  {
    id: 'arctic-night',
    label: 'Arctic Night',
    isLight: false,
    bg: '#0B151C',
    sidebarBg: '#111F29',
    surface: '#142430',
    surface2: '#1C3140',
    pillBg: '#172A38',
    border: '#233D50',
    text: '#E6F3FA',
    textMuted: '#81A3B8',
    keepBg: '#13362B',
    keepInk: '#4FD6A0',
    removeInk: '#FF8480',
    previewAccent: '#0EA5E9',
  },
  {
    id: 'ocean',
    label: 'Ocean',
    isLight: false,
    bg: '#07141F',
    sidebarBg: '#0C1E2E',
    surface: '#0F2538',
    surface2: '#16334C',
    pillBg: '#132C42',
    border: '#1E415E',
    text: '#E4F3FA',
    textMuted: '#7DA4BF',
    keepBg: '#103830',
    keepInk: '#4FD6A8',
    removeInk: '#FF8A7A',
    previewAccent: '#22D3EE',
  },
  {
    id: 'crimson',
    label: 'Crimson',
    isLight: false,
    bg: '#180B0F',
    sidebarBg: '#241218',
    surface: '#28141B',
    surface2: '#351B24',
    pillBg: '#2F1820',
    border: '#44232E',
    text: '#FAEDF0',
    textMuted: '#B88D98',
    keepBg: '#1B3426',
    keepInk: '#5CE093',
    removeInk: '#FB7185',
    previewAccent: '#F43F5E',
  },
  {
    id: 'slate',
    label: 'Slate',
    isLight: false,
    bg: '#111720',
    sidebarBg: '#19212D',
    surface: '#1D2736',
    surface2: '#263346',
    pillBg: '#212D3E',
    border: '#304057',
    text: '#EBF0F7',
    textMuted: '#8FA0B8',
    keepBg: '#163529',
    keepInk: '#58D693',
    removeInk: '#F87171',
    previewAccent: '#64748B',
  },
  {
    id: 'espresso',
    label: 'Espresso',
    isLight: false,
    bg: '#130F0C',
    sidebarBg: '#1D1713',
    surface: '#211A15',
    surface2: '#2C231C',
    pillBg: '#271F19',
    border: '#3A2E25',
    text: '#F3ECE4',
    textMuted: '#A9988A',
    keepBg: '#1B3322',
    keepInk: '#6AD18B',
    removeInk: '#FB8C6B',
    previewAccent: '#EA580C',
  },
];

// 17 Curated Vibrant Accent Swatches
export const ACCENTS: AccentDefinition[] = [
  { id: 'cobalt', label: 'Cobalt Blue', color: '#2563EB', softLight: '#DBEAFE', softDark: '#172E59', ink: '#FFFFFF' },
  { id: 'royal-violet', label: 'Royal Violet', color: '#6D28D9', softLight: '#EDE9FE', softDark: '#2E1A52', ink: '#FFFFFF' },
  { id: 'coral-red', label: 'Coral Red', color: '#EF4444', softLight: '#FEE2E2', softDark: '#4B1B1B', ink: '#FFFFFF' },
  { id: 'sunset-orange', label: 'Sunset Orange', color: '#F97316', softLight: '#FFEDD5', softDark: '#4B240E', ink: '#FFFFFF' },
  { id: 'amber-gold', label: 'Amber Gold', color: '#D97706', softLight: '#FEF3C7', softDark: '#442A08', ink: '#FFFFFF' },
  { id: 'emerald-green', label: 'Emerald Green', color: '#10B981', softLight: '#D1FAE5', softDark: '#0F3B2E', ink: '#FFFFFF' },
  { id: 'teal', label: 'Teal', color: '#14B8A6', softLight: '#CCFBF1', softDark: '#103835', ink: '#FFFFFF' },
  { id: 'magenta', label: 'Magenta', color: '#D946EF', softLight: '#FAE8FF', softDark: '#43164B', ink: '#FFFFFF' },
  { id: 'slate', label: 'Slate', color: '#64748B', softLight: '#E2E8F0', softDark: '#26303E', ink: '#FFFFFF' },
  { id: 'sky-blue', label: 'Sky Blue', color: '#0EA5E9', softLight: '#E0F2FE', softDark: '#0F3248', ink: '#FFFFFF' },
  { id: 'lavender', label: 'Lavender', color: '#8B5CF6', softLight: '#EDE9FE', softDark: '#302054', ink: '#FFFFFF' },
  { id: 'lime-green', label: 'Lime Green', color: '#84CC16', softLight: '#ECFCCB', softDark: '#25390C', ink: '#111A05' },
  { id: 'rose', label: 'Rose', color: '#F43F5E', softLight: '#FFE4E6', softDark: '#491926', ink: '#FFFFFF' },
  { id: 'tangy-orange', label: 'Tangy Orange', color: '#EA580C', softLight: '#FFEDD5', softDark: '#48200D', ink: '#FFFFFF' },
  { id: 'ochre', label: 'Ochre', color: '#CA8A04', softLight: '#FEF9C3', softDark: '#3F2D0A', ink: '#FFFFFF' },
  { id: 'deep-teal', label: 'Deep Teal', color: '#0F766E', softLight: '#CCFBF1', softDark: '#0E3330', ink: '#FFFFFF' },
  { id: 'berry', label: 'Berry', color: '#BE185D', softLight: '#FCE7F3', softDark: '#46152C', ink: '#FFFFFF' },
];

const LEGACY_ACCENT_MAP: Record<string, string> = {
  blue: 'cobalt',
  royal_sapphire: 'cobalt',
  indigo: 'royal-violet',
  violet: 'lavender',
  purple: 'royal-violet',
  amethyst: 'royal-violet',
  pink: 'berry',
  dusty_rose: 'berry',
  red: 'coral-red',
  coral: 'coral-red',
  sunset_coral: 'coral-red',
  orange: 'sunset-orange',
  burnt_copper: 'tangy-orange',
  amber: 'amber-gold',
  gold: 'ochre',
  champagne_gold: 'ochre',
  green: 'emerald-green',
  emerald: 'emerald-green',
  midnight_emerald: 'deep-teal',
  teal_ocean: 'teal',
  cyan: 'teal',
  sky: 'sky-blue',
  arctic_ice: 'sky-blue',
  cyber_lime: 'lime-green',
};

function hexToSoft(hex: string, alphaLight: number, isLight: boolean): string {
  const clean = hex.replace('#', '');
  if (clean.length !== 6) return isLight ? '#DBEAFE' : '#172E59';
  const r = parseInt(clean.slice(0, 2), 16);
  const g = parseInt(clean.slice(2, 4), 16);
  const b = parseInt(clean.slice(4, 6), 16);
  const a = isLight ? alphaLight : 0.24;
  return `rgba(${r}, ${g}, ${b}, ${a})`;
}

export function resolveThemeMode(
  mode: ThemeMode,
  matchSystem = false,
): Exclude<ThemeMode, 'system'> {
  if (matchSystem || mode === 'system') {
    const prefersDark =
      typeof window !== 'undefined' &&
      window.matchMedia &&
      window.matchMedia('(prefers-color-scheme: dark)').matches;
    if (!prefersDark) return 'light';
    // Preserve chosen dark palette when system is dark
    if (mode !== 'light' && mode !== 'system') return mode;
    return 'dark';
  }
  return mode;
}

export function findTheme(mode: ThemeMode, matchSystem = false): ThemeDefinition {
  const resolved = resolveThemeMode(mode, matchSystem);
  return THEMES.find((t) => t.id === resolved) ?? THEMES[0];
}

export function findAccent(
  id: AccentId,
  autoHex?: string | null,
  isLight = true,
): AccentDefinition {
  if (id === 'auto') {
    if (autoHex && /^#[0-9a-fA-F]{6}$/.test(autoHex)) {
      return {
        id: 'auto',
        label: 'Auto',
        color: autoHex,
        softLight: hexToSoft(autoHex, 0.16, true),
        softDark: hexToSoft(autoHex, 0.24, false),
        ink: '#FFFFFF',
      };
    }
    return isLight
      ? { ...ACCENTS[0], id: 'auto', label: 'Auto' }
      : { ...ACCENTS[9], id: 'auto', label: 'Auto' };
  }
  const normalized = LEGACY_ACCENT_MAP[id] ?? id;
  return ACCENTS.find((a) => a.id === normalized) ?? ACCENTS[0];
}

export function applyTheme(
  mode: ThemeMode,
  accentId: AccentId,
  matchSystem = false,
  autoHex?: string | null,
) {
  const t = findTheme(mode, matchSystem);
  const a = findAccent(accentId, autoHex, t.isLight);
  const accentSoft = t.isLight ? a.softLight : a.softDark;
  const root = document.documentElement;
  root.style.colorScheme = t.isLight ? 'light' : 'dark';

  // Primary semantic tokens
  root.style.setProperty('--bg', t.bg);
  root.style.setProperty('--sidebar-bg', t.sidebarBg);
  root.style.setProperty('--surface', t.surface);
  root.style.setProperty('--surface-2', t.surface2);
  root.style.setProperty('--border', t.border);
  root.style.setProperty('--text', t.text);
  root.style.setProperty('--text-muted', t.textMuted);

  // Backward-compatible aliases used across existing views
  root.style.setProperty('--main-bg', t.bg);
  root.style.setProperty('--surface-alt', t.surface2);
  root.style.setProperty('--pill-bg', t.pillBg);
  root.style.setProperty('--hairline', t.border);
  root.style.setProperty('--ink', t.text);
  root.style.setProperty('--ink-muted', t.textMuted);
  root.style.setProperty('--keep-bg', t.keepBg);
  root.style.setProperty('--keep-ink', t.keepInk);
  root.style.setProperty('--remove-ink', t.removeInk);

  root.style.setProperty('--accent', a.color);
  root.style.setProperty('--accent-soft', accentSoft);
  root.style.setProperty('--accent-ink', a.ink);
}
