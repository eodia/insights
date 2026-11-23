// Annulation sur la passerelle : par la route /api/v1/query/cancel, puis par la déconnexion du client.
const RUST = 'http://127.0.0.1:4100', TRINO = 'http://localhost:58080'
const r = await fetch(RUST + '/api/auth/login', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ email: 'admin@eodia.local', password: 'eodia-insights' }) })
const cookie = r.headers.getSetCookie()[0].split(';')[0]
const me = await (await fetch(RUST + '/api/v1/me', { headers: { cookie } })).json()
const user = `${me.id}@${me.workspace.id}`
const heavy = 'SELECT count(*) FROM boutique.public.clients a CROSS JOIN boutique.public.clients b CROSS JOIN boutique.public.clients c'
const h = { cookie, 'content-type': 'application/json', 'x-eodia-csrf': '1' }
const recent = async () => (await (await fetch(TRINO + '/v1/query', { headers: { 'X-Trino-User': 'eodia-service' } })).json()).filter((q) => q.query === heavy).sort((a, b) => b.queryStats.createTime.localeCompare(a.queryStats.createTime))[0]

// 1. Route d'annulation
const t0 = performance.now()
const running = fetch(RUST + '/api/v1/query', { method: 'POST', headers: h, body: JSON.stringify({ query: { kind: 'sql', sql: heavy }, execution_id: 'bench-cancel' }) })
await new Promise((s) => setTimeout(s, 1500))
const c = await fetch(RUST + '/api/v1/query/cancel', { method: 'POST', headers: h, body: JSON.stringify({ execution_id: 'bench-cancel' }) })
console.log('cancel →', c.status, await c.text())
const res = await running
console.log('requête →', res.status, (await res.text()).slice(0, 120), `${Math.round(performance.now() - t0)} ms`)
await new Promise((s) => setTimeout(s, 500))
let q = await recent(); console.log('Trino :', q?.state, q?.errorCode?.name, q?.session?.user)

// 2. Client parti
const ac = new AbortController()
const gone = fetch(RUST + '/api/v1/query', { method: 'POST', headers: h, body: JSON.stringify({ query: { kind: 'sql', sql: heavy } }), signal: ac.signal }).catch((e) => e.name)
await new Promise((s) => setTimeout(s, 1500))
ac.abort(); console.log('client →', await gone)
await new Promise((s) => setTimeout(s, 1000))
q = await recent(); console.log('Trino :', q?.state, q?.errorCode?.name)

