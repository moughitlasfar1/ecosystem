import type { AccentId, ThemeMode } from './types';

export interface ThemeDefinition {
  id: ThemeMode;
  label: string;
  isLight: boolean;
  sidebarBg: string;
  mainBg: string;
  surface: string;
  surfaceAlt: string;
  pillBg: string;
  ink: string;
  inkMuted: string;
  hairline: string;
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
    sidebarBg: '#eef1f6',
    mainBg: '#ffffff',
    surface: '#f6f7fa',
    surfaceAlt: '#eceff4',
    pillBg: '#f2f4f8',
    ink: '#17191f',
    inkMuted: '#687082',
    hairline: '#e3e7ef',
    keepBg: '#dff1e3',
    keepInk: '#1b8a3e',
    removeInk: '#c73a2b',
    previewAccent: '#2563eb',
  },
  {
    id: 'dark',
    label: 'Dark',
    isLight: false,
    sidebarBg: '#1d1f24',
    mainBg: '#14161a',
    surface: '#1c1f26',
    surfaceAlt: '#242832',
    pillBg: '#22262f',
    ink: '#eff1f6',
    inkMuted: '#939bab',
    hairline: '#2a2f3b',
    keepBg: '#183324',
    keepInk: '#5ad184',
    removeInk: '#ff7d6e',
    previewAccent: '#4f90ff',
  },
  {
    id: 'midnight',
    label: 'Midnight',
    isLight: false,
    sidebarBg: '#111a2c',
    mainBg: '#0b1120',
    surface: '#121d33',
    surfaceAlt: '#1a2844',
    pillBg: '#18243d',
    ink: '#eaf0ff',
    inkMuted: '#8ca0c4',
    hairline: '#223252',
    keepBg: '#14332a',
    keepInk: '#59d696',
    removeInk: '#ff8585',
    previewAccent: '#5897ff',
  },
  {
    id: 'graphite',
    label: 'Graphite',
    isLight: false,
    sidebarBg: '#202227',
    mainBg: '#18191d',
    surface: '#22242a',
    surfaceAlt: '#2b2e36',
    pillBg: '#292c34',
    ink: '#f0f1f4',
    inkMuted: '#9ca0aa',
    hairline: '#333640',
    keepBg: '#1d3528',
    keepInk: '#64d38b',
    removeInk: '#ff8373',
    previewAccent: '#56a6f5',
  },
  {
    id: 'oled-black',
    label: 'OLED Black',
    isLight: false,
    sidebarBg: '#08080a',
    mainBg: '#000000',
    surface: '#0c0c0f',
    surfaceAlt: '#15151a',
    pillBg: '#15151a',
    ink: '#f5f5f8',
    inkMuted: '#8f9099',
    hairline: '#1f1f26',
    keepBg: '#0f2b1b',
    keepInk: '#58d684',
    removeInk: '#ff7b72',
    previewAccent: '#38bdf8',
  },
  {
    id: 'mocha',
    label: 'Mocha',
    isLight: false,
    sidebarBg: '#221c18',
    mainBg: '#181310',
    surface: '#241d19',
    surfaceAlt: '#2e2520',
    pillBg: '#2c241e',
    ink: '#f4ece5',
    inkMuted: '#ad9c8e',
    hairline: '#382d26',
    keepBg: '#1f3324',
    keepInk: '#77d192',
    removeInk: '#ff8e70',
    previewAccent: '#f59e42',
  },
  {
    id: 'forest',
    label: 'Forest',
    isLight: false,
    sidebarBg: '#122019',
    mainBg: '#0b1610',
    surface: '#14241c',
    surfaceAlt: '#1c3026',
    pillBg: '#192c22',
    ink: '#e7f5ec',
    inkMuted: '#86a994',
    hairline: '#233b2e',
    keepBg: '#183f2b',
    keepInk: '#5ce08e',
    removeInk: '#ff877a',
    previewAccent: '#4ade80',
  },
  {
    id: 'aubergine',
    label: 'Aubergine',
    isLight: false,
    sidebarBg: '#211629',
    mainBg: '#160e1d',
    surface: '#23172d',
    surfaceAlt: '#2e1f3b',
    pillBg: '#2a1d36',
    ink: '#f3eafc',
    inkMuted: '#a793bd',
    hairline: '#392748',
    keepBg: '#1c3329',
    keepInk: '#6ad999',
    removeInk: '#ff859a',
    previewAccent: '#c084fc',
  },
  {
    id: 'arctic-night',
    label: 'Arctic Night',
    isLight: false,
    sidebarBg: '#121d26',
    mainBg: '#0b141b',
    surface: '#13202a',
    surfaceAlt: '#1a2b38',
    pillBg: '#182834',
    ink: '#e7f2fa',
    inkMuted: '#83a0b5',
    hairline: '#213545',
    keepBg: '#153429',
    keepInk: '#5ad69c',
    removeInk: '#ff8480',
    previewAccent: '#38bdf8',
  },
  {
    id: 'ocean',
    label: 'Ocean',
    isLight: false,
    sidebarBg: '#0c2029',
    mainBg: '#07151c',
    surface: '#0e242e',
    surfaceAlt: '#14313e',
    pillBg: '#122c38',
    ink: '#e3f4fa',
    inkMuted: '#7ea8ba',
    hairline: '#1a3d4d',
    keepBg: '#12382c',
    keepInk: '#4fd6a0',
    removeInk: '#ff8a7c',
    previewAccent: '#22d3ee',
  },
  {
    id: 'crimson',
    label: 'Crimson',
    isLight: false,
    sidebarBg: '#251419',
    mainBg: '#190c10',
    surface: '#28151b',
    surfaceAlt: '#341c23',
    pillBg: '#301a21',
    ink: '#faeef0',
    inkMuted: '#b58d97',
    hairline: '#40242c',
    keepBg: '#1c3326',
    keepInk: '#6cd693',
    removeInk: '#ff8585',
    previewAccent: '#fb7185',
  },
  {
    id: 'slate',
    label: 'Slate',
    isLight: false,
    sidebarBg: '#1b2029',
    mainBg: '#12161d',
    surface: '#1d232d',
    surfaceAlt: '#262e3b',
    pillBg: '#232a36',
    ink: '#ebf0f7',
    inkMuted: '#909db2',
    hairline: '#2f3847',
    keepBg: '#183428',
    keepInk: '#5ed693',
    removeInk: '#ff8478',
    previewAccent: '#60a5fa',
  },
  {
    id: 'espresso',
    label: 'Espresso',
    isLight: false,
    sidebarBg: '#1e1915',
    mainBg: '#14100d',
    surface: '#211b16',
    surfaceAlt: '#2c231c',
    pillBg: '#28201a',
    ink: '#f3ece4',
    inkMuted: '#a69688',
    hairline: '#362c24',
    keepBg: '#1c3222',
    keepInk: '#72cf8f',
    removeInk: '#ff8c6b',
    previewAccent: '#fb923c',
  },
];

export const ACCENTS: AccentDefinition[] = [
  { id: 'blue', label: 'Blue', color: '#2563eb', softLight: '#dbeafe', softDark: '#1b2f52', ink: '#ffffff' },
  { id: 'indigo', label: 'Indigo', color: '#4f46e5', softLight: '#e0e7ff', softDark: '#252652', ink: '#ffffff' },
  { id: 'violet', label: 'Violet', color: '#7c3aed', softLight: '#ede9fe', softDark: '#2d204d', ink: '#ffffff' },
  { id: 'purple', label: 'Purple', color: '#9333ea', softLight: '#f3e8ff', softDark: '#351d4c', ink: '#ffffff' },
  { id: 'pink', label: 'Pink', color: '#db2777', softLight: '#fce7f3', softDark: '#471a33', ink: '#ffffff' },
  { id: 'rose', label: 'Rose', color: '#e11d48', softLight: '#ffe4e6', softDark: '#471825', ink: '#ffffff' },
  { id: 'red', label: 'Red', color: '#dc2626', softLight: '#fee2e2', softDark: '#451a1a', ink: '#ffffff' },
  { id: 'orange', label: 'Orange', color: '#ea580c', softLight: '#ffedd5', softDark: '#472410', ink: '#ffffff' },
  { id: 'coral', label: 'Coral', color: '#e24e2b', softLight: '#ffdfd6', softDark: '#452018', ink: '#ffffff' },
  { id: 'amber', label: 'Amber', color: '#d97706', softLight: '#fef3c7', softDark: '#422c0c', ink: '#ffffff' },
  { id: 'gold', label: 'Gold', color: '#ca8a04', softLight: '#fef9c3', softDark: '#3d300b', ink: '#ffffff' },
  { id: 'green', label: 'Green', color: '#16a34a', softLight: '#dcfce7', softDark: '#163824', ink: '#ffffff' },
  { id: 'emerald', label: 'Emerald', color: '#059669', softLight: '#d1fae5', softDark: '#11382d', ink: '#ffffff' },
  { id: 'teal', label: 'Teal', color: '#0d9488', softLight: '#ccfbf1', softDark: '#113634', ink: '#ffffff' },
  { id: 'cyan', label: 'Cyan', color: '#0891b2', softLight: '#cffafe', softDark: '#10343e', ink: '#ffffff' },
  { id: 'sky', label: 'Sky', color: '#0284c7', softLight: '#e0f2fe', softDark: '#103047', ink: '#ffffff' },
  { id: 'slate', label: 'Slate', color: '#64748b', softLight: '#e2e8f0', softDark: '#26303d', ink: '#ffffff' },
];

export function findTheme(mode: ThemeMode): ThemeDefinition {
  return THEMES.find((t) => t.id === mode) ?? THEMES[0];
}

export function findAccent(id: AccentId): AccentDefinition {
  return ACCENTS.find((a) => a.id === id) ?? ACCENTS[0];
}

export function applyTheme(mode: ThemeMode, accentId: AccentId) {
  const t = findTheme(mode);
  const a = findAccent(accentId);
  const root = document.documentElement;
  root.style.colorScheme = t.isLight ? 'light' : 'dark';
  root.style.setProperty('--sidebar-bg', t.sidebarBg);
  root.style.setProperty('--main-bg', t.mainBg);
  root.style.setProperty('--surface', t.surface);
  root.style.setProperty('--surface-alt', t.surfaceAlt);
  root.style.setProperty('--pill-bg', t.pillBg);
  root.style.setProperty('--ink', t.ink);
  root.style.setProperty('--ink-muted', t.inkMuted);
  root.style.setProperty('--hairline', t.hairline);
  root.style.setProperty('--keep-bg', t.keepBg);
  root.style.setProperty('--keep-ink', t.keepInk);
  root.style.setProperty('--remove-ink', t.removeInk);
  root.style.setProperty('--accent', a.color);
  root.style.setProperty('--accent-soft', t.isLight ? a.softLight : a.softDark);
  root.style.setProperty('--accent-ink', a.ink);
}
