// Parité Node ↔ Rust : rejoue des scénarios JSON contre l'API Node (:4100) et le serveur Rust
// (:4200) et affiche les écarts de statut, d'en-têtes choisis et de corps JSON.
//
//   node bench/parity.mjs                         tous les scénarios de bench/scenarios/
//   node bench/parity.mjs content sources         bench/scenarios/content.json, sources.json
//   node bench/parity.mjs --only "me|query" -v    étapes dont le nom correspond ; corps complets
//   node bench/parity.mjs --record …              écrit aussi la vue de Node dans bench/golden/<scénario>.json
//   node bench/parity.mjs --golden …              Rust seul, comparé aux vues enregistrées (sans Node)
//
// Le back Node n'existe plus : la parité a été validée tant qu'il tournait (0 écart) et ses
// réponses enregistrées (`--record`) ; `--golden` rejoue Rust contre elles. Les étapes dont la
// réponse dépend du moment (contenus créés, compteurs…) peuvent s'en écarter sans régression.
//
// Variables : NODE_URL (http://localhost:4100), RUST_URL (http://localhost:4200),
// EODIA_PASSWORD (eodia-insights). Code de sortie 1 s'il y a un écart.
//
// Format d'un scénario (voir bench/scenarios/socle.json) :
// {
//   "ignore": ["ref", "stack", "duration_ms"],     clés retirées partout (s'ajoutent à celles-ci)
//   "normalize": ["ids", "timestamps"],             uuid → "<id>", dates ISO → "<ts>"
//   "vars": { "ds": "5cda…" },                      {{ds}} dans path / body / headers / as ; {{run}} vaut
//                                                   node-<t> ou rust-<t> (noms uniques par serveur), remplacé
//                                                   par <run> dans les réponses comparées
//   "steps": [{
//     "name": "…",
//     "as": "admin" | "analyste" | "<e-mail>" | "nobody"  (défaut admin),
//           | "host:<sujet>:<e-mail>"              jeton de l'application hôte (HOST_SSO_SECRET, lu dans .env)
//           | "host-service"                       jeton de service de l'hôte (scope=source)
//     "session": "shared" | "own",                 own : connexion dédiée (pour logout…)
//     "method": "GET", "path": "/api/v1/…", "body": {…}, "headers": {…},
//     "csrf": true,                                en-tête x-eodia-csrf sur les écritures (défaut)
//     "compare": "full" | "status" | "keys",       keys : statut + structure (types), pas les valeurs
//     "ignore": [...], "normalize": [...],         en plus de ceux du scénario
//     "unordered": false,                          trie les tableaux avant comparaison
//     "sse": true,                                 flux Server-Sent Events lu en [{ event, data }]
//     "headersCompared": ["set-cookie"],           en-têtes de réponse comparés (valeurs de cookie masquées)
//     "save": { "id": "id" }                       {{id}} = valeur au chemin pointé, propre à chaque serveur
//                                                   ("url|tail" : ce qui suit le dernier « / »)
//     "sign": { "as": "jwt", "secret": "{{s}}",    avant l'appel, {{jwt}} = jeton HS256 (intégration signée) :
//               "header": { "kid": "{{k}}" },        en-tête ajouté à { alg: HS256, typ: JWT }, iat = maintenant,
//               "claims": {…}, "expIn": 300 }        exp = iat + expIn (sauf exp fourni) ; "raw": [h, p] signe
//                                                   tels quels les deux segments (base64url de ces textes)
//   }]
// }
import { createHmac } from 'node:crypto'
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { basename, dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const SERVERS = { node: process.env.NODE_URL ?? 'http://localhost:4100', rust: process.env.RUST_URL ?? 'http://localhost:4200' }
const PASSWORD = process.env.EODIA_PASSWORD ?? 'eodia-insights'
const PEOPLE = { admin: 'admin@eodia.local', analyste: 'analyste@eodia.local' }
const BASE_IGNORE = ['ref', 'stack', 'duration_ms']
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i
const ISO = /^\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}(:\d{2}(\.\d+)?)?(Z|[+-]\d{2}:?\d{2})?$/

const args = process.argv.slice(2)
const verbose = args.includes('-v') || args.includes('--verbose')
const record = args.includes('--record')
const golden = args.includes('--golden')
const goldenDir = join(dirname(fileURLToPath(import.meta.url)), 'golden')
const onlyAt = args.indexOf('--only')
const only = onlyAt >= 0 ? new RegExp(args[onlyAt + 1], 'i') : null
const names = args.filter((a, i) => !a.startsWith('-') && (onlyAt < 0 || i !== onlyAt + 1))
const dir = join(dirname(fileURLToPath(import.meta.url)), 'scenarios')
const files = names.length
  ? names.map((n) => (n.endsWith('.json') ? n : join(dir, `${n}.json`)))
  : readdirSync(dir).filter((f) => f.endsWith('.json')).sort().map((f) => join(dir, f))

const sessions = { node: new Map(), rust: new Map() }

const dotenv = (() => {
  const file = join(dirname(fileURLToPath(import.meta.url)), '..', '..', '..', '.env')
  if (!existsSync(file)) return {}
  return Object.fromEntries(
    readFileSync(file, 'utf8').split(/\r?\n/).map((l) => /^\s*([A-Z0-9_]+)\s*=\s*(.*?)\s*$/.exec(l)).filter(Boolean).map((m) => [m[1], m[2].replace(/^(['"])(.*)\1$/, '$2')]),
  )
})()
const envOf = (k) => process.env[k] ?? dotenv[k]

/** A token the host application signs: a person (`sub`, `email`) or its service (`scope`). */
function hostToken(claims) {
  const secret = envOf('HOST_SSO_SECRET')
  if (!secret) throw new Error('HOST_SSO_SECRET manquant (environnement ou .env)')
  const b64 = (v) => Buffer.from(JSON.stringify(v)).toString('base64url')
  const iat = Math.floor(Date.now() / 1000)
  const body = `${b64({ alg: 'HS256', typ: 'JWT' })}.${b64({ iss: envOf('HOST_SSO_ISSUER') ?? 'host', aud: 'insights', iat, exp: iat + 300, ...claims })}`
  return `${body}.${createHmac('sha256', secret).update(body).digest('base64url')}`
}

/** The `sign` of a step, its variables filled: an embed token signed with `secret`. */
function signed(spec) {
  const b64 = (text) => Buffer.from(text).toString('base64url')
  const iat = Math.floor(Date.now() / 1000)
  const [head, payload] = spec.raw ?? [
    JSON.stringify({ alg: 'HS256', typ: 'JWT', ...(spec.header ?? {}) }),
    JSON.stringify({ iat, ...(spec.expIn !== undefined ? { exp: iat + spec.expIn } : {}), ...(spec.claims ?? {}) }),
  ]
  const body = `${b64(head)}.${b64(payload)}`
  return `${body}.${createHmac('sha256', String(spec.secret ?? '')).update(body).digest('base64url')}`
}

function bearerOf(step) {
  const who = step.as ?? ''
  if (who === 'host-service') return hostToken({ scope: 'source' })
  const m = /^host:([^:]+):(.+)$/.exec(who)
  return m ? hostToken({ sub: m[1], email: m[2] }) : null
}

async function login(server, email) {
  const r = await fetch(SERVERS[server] + '/api/auth/login', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ email, password: PASSWORD }),
  })
  const cookie = r.headers.getSetCookie().map((c) => c.split(';')[0]).find((c) => !c.endsWith('='))
  if (r.status !== 200 || !cookie) throw new Error(`${server} : connexion de ${email} impossible (${r.status} ${await r.text()})`)
  return cookie
}

async function cookieOf(server, step) {
  const who = step.as ?? 'admin'
  if (who === 'nobody' || bearerOf(step)) return null
  const email = PEOPLE[who] ?? who
  if (step.session === 'own') return login(server, email)
  if (!sessions[server].has(email)) sessions[server].set(email, await login(server, email))
  return sessions[server].get(email)
}

function fill(value, vars) {
  if (typeof value === 'string') {
    const whole = value.match(/^\{\{(\w+)\}\}$/)
    if (whole && whole[1] in vars) return vars[whole[1]]
    return value.replace(/\{\{(\w+)\}\}/g, (m, k) => (k in vars ? String(vars[k]) : m))
  }
  if (Array.isArray(value)) return value.map((v) => fill(v, vars))
  if (value && typeof value === 'object') return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, fill(v, vars)]))
  return value
}

function at(value, spec) {
  const [path, op] = spec.split('|')
  const v = path.split('.').filter(Boolean).reduce((v, k) => (v == null ? undefined : v[/^\d+$/.test(k) ? Number(k) : k]), value)
  return op === 'tail' && typeof v === 'string' ? v.slice(v.lastIndexOf('/') + 1) : v
}

/** Each server's `{{run}}` replaced by `<run>`, so that their objects compare equal. */
function unrun(value, runs) {
  if (typeof value === 'string') return runs.reduce((s, r) => s.split(r).join('<run>'), value)
  if (Array.isArray(value)) return value.map((v) => unrun(v, runs))
  if (value && typeof value === 'object') return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, unrun(v, runs)]))
  return value
}

function clean(value, ignore, normalize, unordered) {
  const ids = normalize.includes('ids'), ts = normalize.includes('timestamps')
  const walk = (v) => {
    if (typeof v === 'string') return ids && UUID.test(v) ? '<id>' : ts && ISO.test(v) ? '<ts>' : v
    if (Array.isArray(v)) {
      const out = v.map(walk)
      return unordered ? out.sort((a, b) => JSON.stringify(a).localeCompare(JSON.stringify(b))) : out
    }
    if (v && typeof v === 'object') return Object.fromEntries(Object.entries(v).filter(([k]) => !ignore.includes(k)).map(([k, x]) => [k, walk(x)]))
    return v
  }
  return walk(value)
}

function shape(v) {
  if (Array.isArray(v)) return v.length ? [shape(v[0])] : []
  if (v && typeof v === 'object') return Object.fromEntries(Object.keys(v).sort().map((k) => [k, shape(v[k])]))
  return v === null ? 'null' : typeof v
}

function diffs(a, b, path = '$', out = []) {
  if (out.length >= 8) return out
  if (a && b && typeof a === 'object' && typeof b === 'object' && Array.isArray(a) === Array.isArray(b)) {
    if (Array.isArray(a) && a.length !== b.length) out.push(`${path}.length : ${a.length} ≠ ${b.length}`)
    for (const k of new Set([...Object.keys(a), ...Object.keys(b)])) {
      if (!(k in a)) out.push(`${path}.${k} : absent côté node`)
      else if (!(k in b)) out.push(`${path}.${k} : absent côté rust`)
      else diffs(a[k], b[k], `${path}.${k}`, out)
    }
  } else if (JSON.stringify(a) !== JSON.stringify(b)) {
    out.push(`${path} : ${JSON.stringify(a)?.slice(0, 200)} ≠ ${JSON.stringify(b)?.slice(0, 200)}`)
  }
  return out
}

/** A Server-Sent Events stream, event by event (data read as JSON when it is). */
function events(text) {
  return text.split(/\r?\n\r?\n/).filter((b) => b.trim()).map((block) => {
    const e = {}
    for (const line of block.split(/\r?\n/)) {
      const i = line.indexOf(':')
      const [k, v] = i < 0 ? [line, ''] : [line.slice(0, i), line.slice(i + 1).replace(/^ /, '')]
      e[k] = k in e ? `${e[k]}\n${v}` : v
    }
    try { e.data = JSON.parse(e.data) } catch {}
    return e
  })
}

async function call(server, step, vars) {
  step = step.as ? { ...step, as: fill(step.as, vars) } : step
  const method = (step.method ?? 'GET').toUpperCase()
  const headers = { ...fill(step.headers ?? {}, vars) }
  const cookie = await cookieOf(server, step)
  const bearer = bearerOf(step)
  if (bearer) headers.authorization = `Bearer ${bearer}`
  if (cookie) headers.cookie = headers.cookie ? `${headers.cookie}; ${cookie}` : cookie
  const writes = !['GET', 'HEAD', 'OPTIONS'].includes(method)
  if (cookie && writes && step.csrf !== false) headers['x-eodia-csrf'] = '1'
  let body
  if (step.body !== undefined) {
    body = typeof step.body === 'string' ? fill(step.body, vars) : JSON.stringify(fill(step.body, vars))
    headers['content-type'] ??= 'application/json'
  }
  const started = performance.now()
  const r = await fetch(SERVERS[server] + fill(step.path, vars), { method, headers, body, redirect: 'manual' })
  const text = await r.text()
  const ms = performance.now() - started
  let json
  try { json = JSON.parse(text) } catch { json = text }
  if (step.sse && typeof json === 'string') json = events(json)
  const picked = {}
  for (const h of step.headersCompared ?? []) {
    picked[h] = h === 'set-cookie' ? r.headers.getSetCookie().map((c) => c.replace(/=[^;]*/, (v) => (v === '=' ? v : '=…'))) : r.headers.get(h)
  }
  return { status: r.status, headers: picked, json, ms }
}

let failures = 0, total = 0
for (const file of files) {
  const scenario = JSON.parse(readFileSync(file, 'utf8'))
  const scenarioName = basename(file, '.json')
  console.log(`\n# ${scenarioName}`)
  const goldenFile = join(goldenDir, `${scenarioName}.json`)
  const recorded = golden ? (existsSync(goldenFile) ? JSON.parse(readFileSync(goldenFile, 'utf8')) : null) : null
  if (golden && !recorded) {
    console.log(`     (pas de vue enregistrée : ${goldenFile})`)
    continue
  }
  const toRecord = {}
  const stamp = Date.now().toString(36)
  const vars = { node: { ...(scenario.vars ?? {}), run: `node-${stamp}` }, rust: { ...(scenario.vars ?? {}), run: `rust-${stamp}` } }
  const runs = [vars.node.run, vars.rust.run]
  for (const step of scenario.steps) {
    if (only && !only.test(step.name)) continue
    total++
    const ignore = [...BASE_IGNORE, ...(scenario.ignore ?? []), ...(step.ignore ?? [])]
    const normalize = [...(scenario.normalize ?? []), ...(step.normalize ?? [])]
    if (step.sign) for (const v of [vars.node, vars.rust]) v[step.sign.as] = signed(fill(step.sign, v))
    let n, r
    try {
      if (golden) {
        if (!(step.name in recorded)) continue
        r = await call('rust', step, vars.rust)
        n = { status: 0, headers: {}, json: null, ms: 0, view: recorded[step.name] }
      } else {
        ;[n, r] = await Promise.all([call('node', step, vars.node), call('rust', step, vars.rust)])
      }
    } catch (e) {
      failures++
      console.log(`ERR  ${step.name} : ${e.message}`)
      continue
    }
    for (const [name, path] of Object.entries(step.save ?? {})) {
      vars.node[name] = at(n.json, path)
      vars.rust[name] = at(r.json, path)
    }
    const mode = step.compare ?? 'full'
    for (const x of [n, r]) x.json = unrun(x.json, runs)
    const view = (x) => ({
      status: x.status,
      ...(Object.keys(x.headers).length ? { headers: x.headers } : {}),
      ...(mode === 'status' ? {} : { body: mode === 'keys' ? shape(clean(x.json, ignore, normalize, false)) : clean(x.json, ignore, normalize, !!step.unordered) }),
    })
    const expected = n.view ?? view(n)
    if (record) toRecord[step.name] = expected
    const found = diffs(expected, view(r))
    const timing = golden ? `rust ${r.ms.toFixed(0)} ms` : `node ${n.ms.toFixed(0)} ms · rust ${r.ms.toFixed(0)} ms`
    if (found.length) {
      failures++
      console.log(`DIFF ${step.name} (${timing})`)
      for (const d of found) console.log(`     ${d}`)
    } else {
      console.log(`OK   ${step.name} (${r.status}, ${timing})`)
    }
    if (verbose || found.length) {
      console.log(`     node: ${JSON.stringify(n.view?.body ?? n.json).slice(0, verbose ? 4000 : 400)}`)
      console.log(`     rust: ${JSON.stringify(r.json).slice(0, verbose ? 4000 : 400)}`)
    }
  }
  if (record) {
    mkdirSync(goldenDir, { recursive: true })
    writeFileSync(goldenFile, `${JSON.stringify(toRecord, null, 1)}\n`)
  }
}
console.log(`\n${total - failures}/${total} identiques${failures ? `, ${failures} écart(s)` : ''}.`)
process.exitCode = failures ? 1 : 0
