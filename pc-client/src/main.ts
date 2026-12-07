import { mount } from 'svelte';
import './app.css';
import App from './App.svelte';
import TvMouseOverlay from './TvMouseOverlay.svelte';

const params = new URLSearchParams(window.location.search);
const isTvMouseOverlay = params.get('mode') === 'tv-mouse-overlay';
if (isTvMouseOverlay) {
  document.documentElement.classList.add('tv-mouse-overlay-root');
}

const app = mount(isTvMouseOverlay ? TvMouseOverlay : App, {
  target: document.getElementById('app')!,
});

export default app;
