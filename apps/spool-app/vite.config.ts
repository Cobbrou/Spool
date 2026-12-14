import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// Tauri serves the dev server on a fixed port and expects the build in dist/.
// The UI strings live in locales/ at the root of the repository.
export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  server: { port: 5173, strictPort: true, fs: { allow: ['.', '../../locales'] } },
});
