import path from 'node:path'

import legacy from '@vitejs/plugin-legacy'
import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'
import svgr from 'vite-plugin-svgr'

export default defineConfig({
  root: 'src',
  server: { port: 3000 },
  plugins: [
    svgr(),
    react(),
    legacy({
      modernTargets: ['edge>=109', 'safari>=14'],
      renderLegacyChunks: false,
      // Auto-detected from the emitted bundle, dependencies included,
      // so post-Safari-14 APIs never depend on extending a manual list.
      modernPolyfills: true,
      additionalModernPolyfills: [
        path.resolve('./src/polyfills/matchMedia.js'),
        path.resolve('./src/polyfills/WeakRef.js'),
        path.resolve('./src/polyfills/RegExp.js'),
      ],
    }),
  ],
  build: {
    outDir: '../dist',
    emptyOutDir: true,
    // The lazy editor chunk is ~550 kB minified. The threshold leaves headroom
    // for normal growth while still warning if a new editor dependency doubles
    // the payload; an accidental eager import fails `check:bundle-budget`.
    chunkSizeWarningLimit: 650,
    rollupOptions: {
      input: {
        main: path.resolve('src/index.html'),
      },
      output: {
        // Vendor groups are intentionally narrow: only libraries that every
        // route shares are pinned so route-level code splitting stays intact.
        codeSplitting: {
          groups: [
            {
              name: 'vendor-react',
              test: /node_modules[/](react|react-dom|scheduler)[/]/,
            },
            { name: 'vendor-mui', test: /node_modules[/]@mui[/]/ },
          ],
        },
      },
    },
  },
  resolve: {
    alias: {
      '@': path.resolve('./src'),
      '@root': path.resolve('.'),
      'monaco-editor/esm/vs/editor/editor.worker.js':
        'monaco-editor/editor/editor.worker',
      // Monaco's export map only forwards `.js` entries, so its codicon
      // stylesheets need explicit paths. They style the editor's icons.
      'monaco-editor/base/browser/ui/codicons/codicon/codicon.css':
        path.resolve(
          'node_modules/monaco-editor/esm/vs/base/browser/ui/codicons/codicon/codicon.css',
        ),
      'monaco-editor/base/browser/ui/codicons/codicon/codicon-modifiers.css':
        path.resolve(
          'node_modules/monaco-editor/esm/vs/base/browser/ui/codicons/codicon/codicon-modifiers.css',
        ),
    },
  },
  define: {
    OS_PLATFORM: `"${process.platform}"`,
  },
})
