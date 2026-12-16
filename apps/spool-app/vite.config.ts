import tailwindcss from '@tailwindcss/vite';
import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// Tauri serves the dev server on a fixed port and expects the build in dist/.
// The UI strings live in locales/ and the logo in assets/logo/, at the root
// of the repository.
export default defineConfig({
  plugins: [tailwindcss(), svelte()],
  clearScreen: false,
  server: { port: 5173, strictPort: true, fs: { allow: ['.', '../../locales', '../../assets/logo'] } },
});
