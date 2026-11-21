// Compare l'API Node (:4100) et la passerelle Rust (:4200) sur les mêmes appels.
const NODE = 'http://localhost:4100', RUST = 'http://localhost:4200'
const sql = process.env.SQL ?? 'SELECT * FROM boutique.public.clients ORDER BY 1 LIMIT 5'
async function login(base, email) {
  const r = await fetch(base + '/api/auth/login', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ email, password: 'eodia-insights' }) })
  return { status: r.status, setCookie: r.headers.getSetCookie().map((c) => c.replace(/=[^;]+;/, '=…;')), cookie: r.headers.getSetCookie()[0]?.split(';')[0] }
}
const strip = (v) => JSON.parse(JSON.stringify(v, (k, x) => (k === 'duration_ms' || k === 'ref' || k === 'stack' ? undefined : x)))
async function call(base, cookie, method, path, body) {
  const r = await fetch(base + path, { method, headers: { cookie, 'content-type': 'application/json', 'x-eodia-csrf': '1' }, ...(body ? { body: JSON.stringify(body) } : {}) })
  const text = await r.text()
  let json; try { json = JSON.parse(text) } catch { json = text }
  return { status: r.status, json: strip(json) }
}
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b)
let failures = 0
function firstDiff(a, b, at = '') {
  if (typeof a !== 'object' || typeof b !== 'object' || a === null || b === null) return a === b ? null : `: ${JSON.stringify(a)} ≠ ${JSON.stringify(b)}`
  for (const k of new Set([...Object.keys(a), ...Object.keys(b)])) { const d = firstDiff(a[k], b[k], `.${k}`); if (d) return d }
  return null
}
function check(label, a, b) {
  const ok = same(a, b)
  if (!ok) failures++
  console.log(`${ok ? 'OK  ' : 'DIFF'} ${label}`)
  if (!ok) console.log('  premier écart :', firstDiff(a, b))
  if (!ok) console.log('  node:', JSON.stringify(a).slice(0, 600), '\n  rust:', JSON.stringify(b).slice(0, 600))
}
for (const who of ['admin@eodia.local', 'analyste@eodia.local']) {
  const n = await login(NODE, who), r = await login(RUST, who)
  check(`${who} login (statut + Set-Cookie)`, [n.status, n.setCookie], [r.status, r.setCookie])
  check(`${who} GET /api/v1/me`, await call(NODE, n.cookie, 'GET', '/api/v1/me'), await call(RUST, r.cookie, 'GET', '/api/v1/me'))
  const qn = await call(NODE, n.cookie, 'POST', '/api/v1/query', { query: { kind: 'sql', sql } })
  const qr = await call(RUST, r.cookie, 'POST', '/api/v1/query', { query: { kind: 'sql', sql } })
  check(`${who} POST /api/v1/query`, qn, qr)
  console.log('   ', who, 'colonnes', qr.json.columns?.map((c) => c.name).join(','), '| 1re ligne', JSON.stringify(qr.json.rows?.[0]), '| lignes', qr.json.rows?.length)
  check(`${who} POST /api/v1/query (erreur SQL)`, await call(NODE, n.cookie, 'POST', '/api/v1/query', { query: { kind: 'sql', sql: 'SELECT nope FROM boutique.public.clients' } }), await call(RUST, r.cookie, 'POST', '/api/v1/query', { query: { kind: 'sql', sql: 'SELECT nope FROM boutique.public.clients' } }))
  check(`${who} POST /api/v1/query (natif)`, await call(NODE, n.cookie, 'POST', '/api/v1/query', { query: { kind: 'native', datasource: process.env.DS ?? '5cda1956-65b0-4bef-8766-685ab739da90', sql: 'select 1 as un' } }), await call(RUST, r.cookie, 'POST', '/api/v1/query', { query: { kind: 'native', datasource: process.env.DS ?? '5cda1956-65b0-4bef-8766-685ab739da90', sql: 'select 1 as un' } }))
  check(`${who} sans CSRF → 403`, (await fetch(NODE + '/api/v1/query', { method: 'POST', headers: { cookie: n.cookie, 'content-type': 'application/json' }, body: '{}' })).status, (await fetch(RUST + '/api/v1/query', { method: 'POST', headers: { cookie: r.cookie, 'content-type': 'application/json' }, body: '{}' })).status)
  check(`${who} GET /api/v1/folders (relayé)`, await call(NODE, n.cookie, 'GET', '/api/v1/folders'), await call(RUST, r.cookie, 'GET', '/api/v1/folders'))
  check(`${who} logout`, await call(NODE, n.cookie, 'POST', '/api/auth/logout'), await call(RUST, r.cookie, 'POST', '/api/auth/logout'))
}
check('login refusé', (await login(NODE, 'personne@eodia.local')).status, (await login(RUST, 'personne@eodia.local')).status)
check('GET /api/v1/me sans session', await call(NODE, '', 'GET', '/api/v1/me'), await call(RUST, '', 'GET', '/api/v1/me'))
process.exit(failures ? 1 : 0)

