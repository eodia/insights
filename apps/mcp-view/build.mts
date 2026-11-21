/**
 * Construit les ressources que le serveur (`apps/server/crates/mcp/assets`) embarque
 * (`include_str!`/`include_bytes!`) :
 *
 * - `chart.html` : la vue MCP Apps de `show_chart`, produite par `chartPage()` (`src/page.ts`) ;
 * - `render.js` : `view/render.ts` (ECharts et la construction des graphiques du web)
 *   empaqueté pour QuickJS, précédé des polyfills `Intl` de FormatJS (QuickJS n'a pas d'`Intl`) ;
 * - `Geist-Regular.ttf` : la police du PNG (`assets/`).
 *
 * `pnpm --filter @eodia/mcp-view build` (ou `pnpm build:mcp-view` à la racine), puis recompiler
 * le serveur.
 */
import { copyFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { build } from 'esbuild'
import { chartPage } from './src/page.ts'

const here = dirname(fileURLToPath(import.meta.url))
const out = join(here, '../server/crates/mcp/assets')

writeFileSync(join(out, 'chart.html'), await chartPage())

const polyfills = [
  'intl-getcanonicallocales/polyfill-force.js',
  'intl-locale/polyfill-force.js',
  'intl-pluralrules/polyfill-force.js',
  'intl-pluralrules/locale-data/fr.js',
  'intl-numberformat/polyfill-force.js',
  'intl-numberformat/locale-data/fr.js',
  'intl-datetimeformat/polyfill-force.js',
  'intl-datetimeformat/locale-data/fr.js',
  'intl-datetimeformat/add-all-tz.js',
  'intl-relativetimeformat/polyfill-force.js',
  'intl-relativetimeformat/locale-data/fr.js',
  'intl-listformat/polyfill-force.js',
  'intl-listformat/locale-data/fr.js',
]
const path = (p: string) => JSON.stringify(p.replace(/\\/g, '/'))
const entry = [
  // The host's shims first (`Date` in local time, `Intl.Collator`): `prelude.js`.
  `import ${path(join(here, 'prelude.js'))}`,
  ...polyfills.map((p) => `import ${path(join(here, 'node_modules/@formatjs', p))}`),
  `export { renderSvg } from ${path(join(here, 'view/render.ts'))}`,
].join('\n')
const bundle = await build({
  stdin: { contents: entry, resolveDir: here, loader: 'ts', sourcefile: 'render-entry.ts' },
  bundle: true,
  write: false,
  format: 'iife',
  globalName: 'EodiaRender',
  platform: 'node',
  target: 'es2022',
  minify: true,
  legalComments: 'none',
  define: { 'process.env.NODE_ENV': '"production"' },
  plugins: [
    {
      name: 'contracts-light',
      setup(b) {
        b.onResolve({ filter: /^@eodia\/contracts$/ }, () => ({
          path: join(here, 'view/contracts.ts'),
        }))
      },
    },
  ],
  logLevel: 'warning',
})
writeFileSync(join(out, 'render.js'), bundle.outputFiles[0]?.text ?? '')
copyFileSync(join(here, 'assets/Geist-Regular.ttf'), join(out, 'Geist-Regular.ttf'))
console.log('chart.html, render.js, Geist-Regular.ttf écrits dans', out)
