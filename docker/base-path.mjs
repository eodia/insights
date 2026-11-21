/**
 * Writes the path the interface is served under (`INSIGHTS_BASE_PATH`: `/insights`, or empty
 * at the root) into its build, as the `web` role starts.
 *
 * Next fixes its basePath at build time, and this image is built once for every address: its
 * build carries a marker instead (Dockerfile), replaced here. The originals are kept aside
 * (`apps/web/.next.pristine`), so that a restart with another path starts again from them.
 */

import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'

const MARKER = '/__insights_base_path__'
const ROOT = join(
  fileURLToPath(new URL('../apps/web/', import.meta.url)),
  process.env.INSIGHTS_DIST_DIR?.trim() || '.next',
)
const PRISTINE = `${ROOT}.pristine`

const raw = (process.env.INSIGHTS_BASE_PATH ?? '').trim().replace(/^\/+|\/+$/g, '')
const basePath = raw ? `/${raw}` : ''
if (!/^(\/[A-Za-z0-9._~-]+)*$/.test(basePath)) {
  console.error(`INSIGHTS_BASE_PATH « ${raw} » : lettres, chiffres, . _ ~ - et / seulement`)
  process.exit(1)
}

const BACKSLASH = String.fromCharCode(92)

/**
 * One file with the path in place of the marker. The marker comes with its slash, so that at
 * the root it goes with it: `/__insights_base_path__/_next/` → `/_next/`. Its escaped spelling
 * first — `\/` in a regular expression the build wrote as a string.
 */
function withPath(source, name) {
  let text = source
  for (const slash of [`${BACKSLASH}${BACKSLASH}/`, '/']) {
    text = text.replaceAll(`${slash}${MARKER.slice(1)}`, basePath.split('/').join(slash))
  }
  // The build under a path redirects `/insights/` to `/insights`: at the root, that would be
  // `/` to nothing. Next writes no such redirect for the root; neither does this.
  if (basePath === '' && name === 'routes-manifest.json') {
    const manifest = JSON.parse(text)
    manifest.redirects = manifest.redirects.filter(
      (redirect) =>
        !(redirect.internal && redirect.basePath === false && redirect.destination === ''),
    )
    text = JSON.stringify(manifest, null, 2)
  }
  return text
}

let written = 0
/** One file, from its original (kept aside at `kept` the first time) when it holds the marker. */
function rewrite(path, kept, name) {
  const source = readFileSync(existsSync(kept) ? kept : path, 'utf8')
  if (!source.includes(MARKER)) return
  if (!existsSync(kept)) {
    mkdirSync(dirname(kept), { recursive: true })
    writeFileSync(kept, source)
  }
  writeFileSync(path, withPath(source, name))
  written++
}

function walk(dir) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.name === 'node_modules' || entry.name === 'cache') continue
    const path = join(dir, entry.name)
    if (entry.isDirectory()) walk(path)
    else if (/\.(js|json|html|rsc|txt|css|meta|body)$/.test(entry.name)) {
      rewrite(path, join(PRISTINE, relative(ROOT, path)), entry.name)
    }
  }
}

if (existsSync(ROOT)) walk(ROOT)
// The standalone build (the image's) carries its configuration, basePath included, in server.js.
const SERVER = join(ROOT, '..', 'server.js')
if (existsSync(SERVER)) rewrite(SERVER, join(PRISTINE, '..', 'server.js.pristine'), 'server.js')
console.log(`Interface servie sous ${basePath || '/'} (${written} fichiers écrits).`)
