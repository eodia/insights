// Banc d'essai Node (:4100) contre Rust (:4200) : mêmes appels, même ordre.
// - séquentiel : un client node:http keep-alive, une requête à la fois (latence) ;
// - concurrent : le générateur de charge Rust `target/release/eodia-load.exe` (multi-thread),
//   pour que le client ne soit pas le goulot.
// node bench/bench.mjs [n=300] [concurrence=32]
import http from 'node:http'
import { execFileSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { opaSamples } from './opa.mjs'

const N = Number(process.argv[2] ?? 300), C = Number(process.argv[3] ?? 32)
const LOAD = fileURLToPath(new URL('../target/release/eodia-load.exe', import.meta.url))
const servers = { node: 'http://127.0.0.1:4100', rust: 'http://127.0.0.1:4200' }
const sql = 'SELECT * FROM boutique.public.clients ORDER BY 1 LIMIT 100'
// node:http plutôt que fetch : sous Windows, fetch (undici) ajoute ~15 ms par requête séquentielle.
const agent = new http.Agent({ keepAlive: true })
function send(url, method, body, headers) {
  return new Promise((ok, ko) => {
    const u = new URL(url)
    const r = http.request({ host: u.hostname, port: u.port, path: u.pathname, method, agent, headers: body ? { ...headers, 'content-length': Buffer.byteLength(body) } : headers }, (res) => {
      res.resume()
      res.on('end', () => (res.statusCode < 400 ? ok() : ko(new Error(`HTTP ${res.statusCode} ${url}`))))
    })
    r.on('error', ko)
    r.end(body)
  })
}
const cookies = {}
for (const [name, base] of Object.entries(servers)) {
  const r = await fetch(base + '/api/auth/login', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ email: 'analyste@eodia.local', password: 'eodia-insights' }) })
  cookies[name] = r.headers.getSetCookie()[0].split(';')[0]
}
const opa = await opaSamples()
const json = { 'content-type': 'application/json' }
const cases = [
  ['OPA allow (SelectFromColumns)', 'POST', '/internal/opa/dev-opa-secret/allow', JSON.stringify({ input: opa[2][1] }), () => json],
  ['OPA column-masks', 'POST', '/internal/opa/dev-opa-secret/column-masks', JSON.stringify({ input: opa.find(([k]) => k === 'column-masks')[1] }), () => json],
  ['GET /api/v1/me', 'GET', '/api/v1/me', null, (s) => ({ cookie: cookies[s] })],
  ['GET /api/v1/folders (relayé)', 'GET', '/api/v1/folders', null, (s) => ({ cookie: cookies[s] })],
  ['POST /api/v1/query (100 lignes)', 'POST', '/api/v1/query', JSON.stringify({ query: { kind: 'sql', sql } }), (s) => ({ ...json, cookie: cookies[s], 'x-eodia-csrf': '1' })],
]
async function sequential(url, method, body, headers, n) {
  const times = []
  for (let i = 0; i < n; i++) {
    const t = performance.now()
    await send(url, method, body, headers)
    times.push(performance.now() - t)
  }
  times.sort((a, b) => a - b)
  const pct = (p) => times[Math.min(times.length - 1, Math.floor((p / 100) * times.length))]
  return { p50: pct(50), p95: pct(95), rps: (n / times.reduce((a, b) => a + b, 0)) * 1000 }
}
function concurrent(url, method, body, headers, n, c) {
  const args = [method, url, String(n), String(c), body ?? '-', ...Object.entries(headers).map(([k, v]) => `${k}: ${v}`)]
  return JSON.parse(execFileSync(LOAD, args, { encoding: 'utf8' }))
}
const f = (x) => x.toFixed(1).padStart(8)
console.log(`n=${N} (requêtes SQL : n/3), concurrence=${C} ; temps en ms\n`)
console.log('route'.padEnd(32), 'serveur', '  seq p50', '  seq p95', '  seq r/s', `   c${C} p50`, `   c${C} p95`, `   c${C} r/s`, 'err')
for (const [label, method, path, body, headersOf] of cases) {
  const n = path === '/api/v1/query' ? Math.ceil(N / 3) : N
  for (const s of ['node', 'rust']) {
    const url = servers[s] + path, headers = headersOf(s)
    for (let i = 0; i < 10; i++) await send(url, method, body, headers) // échauffement
    const seq = await sequential(url, method, body, headers, n)
    const con = concurrent(url, method, body, headers, n, C)
    console.log(label.padEnd(32), s.padEnd(7), f(seq.p50), f(seq.p95), f(seq.rps), f(con.p50), f(con.p95), f(con.rps), String(con.errors).padStart(3))
  }
}

// Part de Trino dans une exécution : `duration_ms` (mesuré par le serveur autour de l'appel à Trino)
// contre le temps total vu par le client.
function timed(url, body, headers) {
  return new Promise((ok, ko) => {
    const u = new URL(url)
    const t = performance.now()
    const r = http.request({ host: u.hostname, port: u.port, path: u.pathname, method: 'POST', agent, headers: { ...headers, 'content-length': Buffer.byteLength(body) } }, (res) => {
      let data = ''
      res.setEncoding('utf8')
      res.on('data', (d) => (data += d))
      res.on('end', () => ok({ total: performance.now() - t, engine: JSON.parse(data).duration_ms }))
    })
    r.on('error', ko)
    r.end(body)
  })
}
console.log('\nPart de Trino (requête SQL, séquentiel, médianes) :')
for (const s of ['node', 'rust']) {
  const runs = []
  for (let i = 0; i < 40; i++) runs.push(await timed(servers[s] + '/api/v1/query', JSON.stringify({ query: { kind: 'sql', sql } }), { ...json, cookie: cookies[s], 'x-eodia-csrf': '1' }))
  const med = (xs) => xs.sort((a, b) => a - b)[Math.floor(xs.length / 2)]
  const total = med(runs.map((r) => r.total)), engine = med(runs.map((r) => r.engine))
  console.log(`  ${s.padEnd(5)} total ${total.toFixed(1)} ms, dont Trino ${engine} ms (${Math.round((engine / total) * 100)} %) → serveur ${(total - engine).toFixed(1)} ms`)
}