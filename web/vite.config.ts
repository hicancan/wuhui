import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import { downloadPage } from './download/page';

export default defineConfig({
  plugins: [react(), downloadPage()],
  build: { rollupOptions: { input: ['index.html', 'download/index.html'] } },
  worker: {
    format: 'es',
  },
});
