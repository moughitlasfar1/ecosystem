import { mount } from 'svelte';
import './app.css';
import App from './App.svelte';
import TvMouseOverlay from './TvMouseOverlay.svelte';
import DesktopWidget from './DesktopWidget.svelte';

const params = new URLSearchParams(window.location.search);
const mode = params.get('mode');
const isTvMouseOverlay = mode === 'tv-mouse-overlay';
const isDesktopWidget = mode === 'desktop-widget';
if (isTvMouseOverlay) {
  document.documentElement.classList.add('tv-mouse-overlay-root');
} else if (isDesktopWidget) {
  document.documentElement.classList.add('desktop-widget-root');
}

const targetComponent = isTvMouseOverlay
  ? TvMouseOverlay
  : isDesktopWidget
    ? DesktopWidget
    : App;

const app = mount(targetComponent, {
  target: document.getElementById('app')!,
});

export default app;
