// The messages of the server meant for people — the `AppError`s of apps/server/crates — and
// their translations.
//
//   node tooling/i18n/extract-api.mjs [--strict]
//
// Writes tooling/i18n/api-source.json: each French message, what it computes (`{}`, `{nom}` of
// `format!`) written as `{1}`, `{2}`…, and the file it comes from. Then checks the catalogs
// apps/server/crates/base/i18n/<code>.json (`i18n::localize`): the French sentence → its
// translation. A message without translation reads in French; a translation whose `{n}` do
// not match its key is an error, as is a sentence one language has and another not.
// `--strict` fails on errors (exit 1).
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..')
const crates = path.join(root, 'apps/server/crates')
const catalogs = path.join(crates, 'base/i18n')
const LOCALES = ['en', 'es']

function walk(dir, out = []) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name)
    if (e.isDirectory()) {
      if (e.name !== 'tests' && e.name !== 'target') walk(p, out)
    } else if (e.name.endsWith('.rs')) out.push(p)
  }
  return out
}

/** Rust source → tokens: `{ t: 'str', v }` (escapes resolved), `{ t: 'id', v }`, `{ t: 'p', v }`. */
function tokens(src) {
  const out = []
  let i = 0
  const n = src.length
  const ESC = { n: '\n', t: '\t', r: '\r', 0: '\0', '\\': '\\', '"': '"', "'": "'" }
  while (i < n) {
    const c = src[i]
    if (/\s/.test(c)) {
      i++
    } else if (src.startsWith('//', i)) {
      while (i < n && src[i] !== '\n') i++
    } else if (src.startsWith('/*', i)) {
      let depth = 0
      do {
        if (src.startsWith('/*', i)) {
          depth++
          i += 2
        } else if (src.startsWith('*/', i)) {
          depth--
          i += 2
        } else i++
      } while (i < n && depth > 0)
    } else if ((c === 'r' || c === 'b') && /^(?:br|r)#*"/.test(src.slice(i, i + 40))) {
      const m = /^(?:br|r)(#*)"/.exec(src.slice(i, i + 40))
      const end = `"${m[1]}`
      const start = i + m[0].length
      const stop = src.indexOf(end, start)
      out.push({ t: 'str', v: src.slice(start, stop) })
      i = stop + end.length
    } else if (c === '"' || (c === 'b' && src[i + 1] === '"')) {
      if (c === 'b') i++
      i++
      let v = ''
      while (i < n && src[i] !== '"') {
        if (src[i] === '\\') {
          const e = src[i + 1]
          if (e === '\n' || e === '\r') {
            i += 1
            while (/\s/.test(src[i])) i++
          } else if (e === 'u') {
            const close = src.indexOf('}', i)
            v += String.fromCodePoint(Number.parseInt(src.slice(i + 3, close), 16))
            i = close + 1
          } else if (e === 'x') {
            v += String.fromCharCode(Number.parseInt(src.slice(i + 2, i + 4), 16))
            i += 4
          } else {
            v += ESC[e] ?? e
            i += 2
          }
        } else v += src[i++]
      }
      i++
      out.push({ t: 'str', v })
    } else if (c === "'") {
      // A char literal ('a', '\n', '\u{…}') or a lifetime ('a).
      const m = /^'(?:\\u\{[0-9a-fA-F]+\}|\\.|[^\\'])'/u.exec(src.slice(i, i + 16))
      if (m) i += m[0].length
      else {
        i++
        while (i < n && /\w/.test(src[i])) i++
      }
    } else if (/[A-Za-z_]/.test(c)) {
      const m = /^[A-Za-z_]\w*/.exec(src.slice(i, i + 200))
      out.push({ t: 'id', v: m[0] })
      i += m[0].length
    } else {
      out.push({ t: 'p', v: c })
      i++
    }
  }
  return out
}

/** A `format!` string as the catalogs write it: `{}`, `{x}`, `{:?}` → `{1}`, `{2}`…; `{{` → `{`. */
function templated(s) {
  let k = 0
  return s.replace(/\{\{|\}\}|\{[^{}]*\}/g, (m) =>
    m === '{{' ? '{' : m === '}}' ? '}' : `{${++k}}`,
  )
}

const french = (s) => /[a-zà-ÿ]{2,}/i.test(s) && /\s/.test(s)
const found = new Map()
const add = (text, rel) => {
  if (text && french(text) && !found.has(text)) found.set(text, rel)
}

// The arguments of the calls that make a message for people — `AppError::new(code, msg)`,
// `not_found(Some(msg))`, `forbidden(Some(msg))`, `invalid(msg, …)`, `refusal(status, code,
// msg)`, the copilot's tool results `out(ok, text, summary)`… — when they are a literal or
// `format!("…", …)`, either branch of an `if … { msg } else { msg }` too; and `"message": "…"`
// written by hand (`json!`). Every other French literal (`literals`) only tells whether a
// translation still has a use.
const CALLS = new Set([
  'new',
  'not_found',
  'forbidden',
  'invalid',
  'unwrap_or',
  'refusal',
  'raw_not_found',
  'out',
  'Some',
])
const literals = new Set()
for (const file of walk(crates)) {
  const src = fs.readFileSync(file, 'utf8')
  const rel = path.relative(root, file).replace(/\\/g, '/')
  // Unit tests at the end of a file are not messages.
  const body = src.split(/^#\[cfg\(test\)\]/m)[0]
  const tk = tokens(body)
  const messageAt = (j) => {
    const a = tk[j]
    if (!a) return null
    if (a.t === 'str') return a.v
    if (a.t === 'id' && a.v === 'format' && tk[j + 1]?.v === '!' && tk[j + 3]?.t === 'str')
      return templated(tk[j + 3].v)
    return null
  }
  for (let j = 0; j < tk.length; j++) {
    const t = tk[j]
    if (t.t === 'str' && french(t.v)) {
      literals.add(t.v)
      literals.add(templated(t.v))
    }
    if (t.t === 'str' && t.v === 'message' && tk[j + 1]?.v === ':') add(messageAt(j + 2), rel)
    if (t.t !== 'id' || !CALLS.has(t.v) || tk[j + 1]?.v !== '(') continue
    if (t.v === 'new' && !(tk[j - 1]?.v === ':' && tk[j - 3]?.v === 'AppError')) continue
    // Each argument at depth 0.
    const starts = [j + 2]
    for (let k = j + 2, depth = 0; k < tk.length && depth >= 0; k++) {
      if (['(', '[', '{'].includes(tk[k].v)) depth++
      else if ([')', ']', '}'].includes(tk[k].v)) depth--
      else if (tk[k].v === ',' && depth === 0) starts.push(k + 1)
    }
    // The copilot's tool results: only their summary, shown to the person; the text is the model's.
    for (let k of t.v === 'out' ? starts.slice(2) : starts) {
      if (tk[k]?.v === 'Some' && tk[k + 1]?.v === '(') k += 2
      if (tk[k]?.v === '&') k++
      if (tk[k]?.v === 'if') {
        // `if cond { "a" } else { "b" }`: both branches.
        let depth = 0
        for (let m = k + 1; m < tk.length && depth >= 0; m++) {
          if (tk[m].v === '(' || tk[m].v === '[') depth++
          else if (tk[m].v === ')' || tk[m].v === ']') depth--
          if (tk[m].v === '{' && depth === 0) add(messageAt(m + 1), rel)
          if (tk[m].v === ',' && depth === 0) break
        }
        continue
      }
      add(messageAt(k), rel)
    }
  }
}
// The summaries and descriptions of the OpenAPI document, translated per request.
const openapi = JSON.parse(fs.readFileSync(path.join(crates, 'base/assets/openapi.json'), 'utf8'))
const visit = (v) => {
  if (Array.isArray(v)) v.forEach(visit)
  else if (v && typeof v === 'object')
    for (const [k, x] of Object.entries(v)) {
      if ((k === 'summary' || k === 'description') && typeof x === 'string')
        add(x, 'apps/server/crates/base/assets/openapi.json')
      else visit(x)
    }
}
visit(openapi.paths)

const sorted = Object.fromEntries([...found.entries()].sort(([a], [b]) => a.localeCompare(b, 'fr')))
fs.writeFileSync(
  path.join(root, 'tooling/i18n/api-source.json'),
  `${JSON.stringify(sorted, null, 2)}\n`,
)

// The catalogs against the messages.
const placeholders = (s) =>
  [...String(s).matchAll(/\{(\d+)\}/g)]
    .map((m) => m[1])
    .sort()
    .join(',')
const pattern = (key) =>
  new RegExp(
    `^${key
      .split(/\{\d+\}/)
      .map((p) => p.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'))
      .join('[\\s\\S]*?')}$`,
  )
const loaded = Object.fromEntries(
  LOCALES.map((l) => [l, JSON.parse(fs.readFileSync(path.join(catalogs, `${l}.json`), 'utf8'))]),
)
const keys = new Set(LOCALES.flatMap((l) => Object.keys(loaded[l])))
const patterns = [...keys].filter((k) => /\{\d+\}/.test(k)).map((k) => [k, pattern(k)])
const covered = (msg) => keys.has(msg) || patterns.some(([, re]) => re.test(msg))
const missing = [...found.keys()].filter((m) => !covered(m))
const texts = [...new Set([...found.keys(), ...literals])]
const used = (key) =>
  found.has(key) ||
  literals.has(key) ||
  texts.some(
    (m) =>
      (/\{\d+\}/.test(key) && pattern(key).test(m)) || (/\{\d+\}/.test(m) && pattern(m).test(key)),
  )
const stale = [...keys].filter((k) => !used(k))
console.log(`${found.size} messages du serveur, ${keys.size} traductions`)
let failed = false
for (const l of LOCALES) {
  const catalog = loaded[l]
  const errors = []
  for (const key of keys) {
    const value = catalog[key]
    if (typeof value !== 'string' || value.trim() === '') errors.push(`${key}: traduction absente`)
    else if (placeholders(value) !== placeholders(key))
      errors.push(`${key}: {${placeholders(value)}} ≠ {${placeholders(key)}}`)
  }
  const translated = [...found.keys()].filter(
    (m) => m in catalog || patterns.some(([k, re]) => k in catalog && re.test(m)),
  ).length
  console.log(
    `${l.padEnd(6)} ${String(translated).padStart(5)}/${found.size} translated, ${errors.length} errors`,
  )
  for (const e of errors.slice(0, 20)) console.log(`   ✗ ${e}`)
  if (errors.length > 0) failed = true
}
if (missing.length > 0) {
  console.log(`${missing.length} message(s) sans traduction (affichés en français) :`)
  for (const m of missing.slice(0, 15)) console.log(`   · ${m}  (${found.get(m)})`)
}
if (stale.length > 0) console.log(`${stale.length} traduction(s) sans message dans le code`)
if (process.argv.includes('--strict') && failed) process.exit(1)
