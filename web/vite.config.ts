import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import { staticPages } from './site';

export default defineConfig({
  appType: 'mpa',
  plugins: [react(), staticPages()],
  build: { rollupOptions: { input: ['index.html', 'download/index.html', 'protocol/index.html'] } },
  worker: {
    format: 'es',
  },
});
