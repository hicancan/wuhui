import { defineConfig, type Plugin } from 'vite';
import react from '@vitejs/plugin-react';
import fs from 'node:fs';
import path from 'node:path';

/**
 * Single-source-of-truth weights plugin: serves `../weights/*.bin` at `/weights/*`
 * during dev and copies them into `dist/weights/` on build (no duplicate binaries in git).
 */
function sharedWeightsPlugin(): Plugin {
  const weightsDir = path.resolve(__dirname, '../weights');
  return {
    name: 'shared-weights',
    configureServer(server) {
      server.middlewares.use('/weights', (req, res, next) => {
        const name = (req.url || '').replace(/^\/+/, '').split('?')[0];
        if (!name || name.includes('..')) return next();
        const file = path.join(weightsDir, name);
        if (fs.existsSync(file) && fs.statSync(file).isFile()) {
          res.setHeader('Content-Type', 'application/octet-stream');
          res.setHeader('Cache-Control', 'no-cache');
          fs.createReadStream(file).pipe(res);
          return;
        }
        next();
      });
    },
    closeBundle() {
      if (!fs.existsSync(weightsDir)) return;
      const outDir = path.resolve(__dirname, 'dist/weights');
      fs.mkdirSync(outDir, { recursive: true });
      for (const entry of fs.readdirSync(weightsDir)) {
        if (entry.endsWith('.bin')) {
          fs.copyFileSync(path.join(weightsDir, entry), path.join(outDir, entry));
        }
      }
    },
  };
}

export default defineConfig({
  plugins: [react(), sharedWeightsPlugin()],
  worker: {
    format: 'es',
  },
  server: {
    fs: {
      allow: ['..'],
    },
  },
});
