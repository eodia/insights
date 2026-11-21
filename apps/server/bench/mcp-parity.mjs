// Parité du serveur MCP : Node (apps/mcp) ↔ Rust (crate eodia-mcp). Rejoue, sous deux jetons
// (admin, analyste), l'initialisation, les listes, la ressource MCP Apps et chaque outil (cas
// valides et invalides) par le client du SDK, puis des requêtes HTTP brutes (erreurs de
// transport, lots, annulation, tâches) et enfin stdio ; compare les réponses hors champs
// volatils, et les images PNG des graphiques pixel à pixel.
//
//   node bench/mcp-parity.mjs [--only <regex>] [-v] [--no-stdio]
//
// Variables :
//   NODE_MCP  (http://localhost:4320/mcp)   le MCP Node : MCP_PORT=4320 API_URL=http://localhost:4100 pnpm --filter @eodia/mcp start
//   RUST_MCP  (http://localhost:4300/mcp)   le MCP Rust : eodia-mcp (MCP_PORT, API_URL) ou eodia-server (…:4200/mcp)
//   API_URL   (http://localhost:4100)       l'API, pour trouver les tables, questions, tableaux de bord
//   MCP_TOKEN_ADMIN, MCP_TOKEN_ANALYSTE     jetons « surface MCP » d'admin@ et analyste@eodia.local
//   RUST_MCP_BIN (target/debug/eodia-mcp[.exe]) pour stdio
// Les questions créées par save_question sont supprimées à la fin. Code de sortie 1 s'il y a un écart.
import { spawnSync } from 'node:child_process'
import { existsSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { inflateSync } from 'node:zlib'

const here = dirname(fileURLToPath(import.meta.url))
const root = resolve(here, '../..')
const sdk = (p) => import(pathToFileURL(join(root, 'apps/mcp/node_modules/@modelcontextprotocol/sdk/dist/esm', p)).href)
const { Client } = await sdk('client/index.js')
const { StreamableHTTPClientTransport } = await sdk('client/streamableHttp.js')
const { StdioClientTransport } = await sdk('client/stdio.js')

const args = process.argv.slice(2)
const verbose = args.includes('-v')
const only = args.includes('--only') ? new RegExp(args[args.indexOf('--only') + 1]) : null
const NODE = process.env.NODE_MCP ?? 'http://localhost:4320/mcp'
const RUST = process.env.RUST_MCP ?? 'http://localhost:4300/mcp'
const API = (process.env.API_URL ?? 'http://localhost:4100').replace(/\/+$/, '')
const TOKENS = { admin: process.env.MCP_TOKEN_ADMIN, analyste: process.env.MCP_TOKEN_ANALYSTE }
if (!TOKENS.admin || !TOKENS.analyste) {
  console.error('MCP_TOKEN_ADMIN et MCP_TOKEN_ANALYSTE sont requis (jetons surface MCP).')
  process.exit(2)
}

let checked = 0
const failures = []
const created = new Set()

// ── Normalisation ────────────────────────────────────────────────────────────
const UUID = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g
const VOLATILE_KEYS = new Set(['duration_ms', 'cached_at'])
function text(s) {
  return s
    .replace(/ · \d+ ms/g, ' · <ms>')
    .replace(/ · depuis le cache \([^)]*\)/g, '')
}
function normalize(v, images) {
  if (Array.isArray(v)) return v.map((x) => normalize(x, images))
  if (v && typeof v === 'object') {
    if (v.type === 'image' && typeof v.data === 'string') {
      images.push(v.data)
      return { ...v, data: `<image ${images.length - 1}>` }
    }
    const out = {}
    for (const [k, x] of Object.entries(v)) if (!VOLATILE_KEYS.has(k)) out[k] = normalize(x, images)
    // A query result read back from the shared cache (Postgres jsonb) has its keys reordered
    // (length, then bytes), on either side: its key order depends on the cache, not on the port.
    return 'columns' in v && 'rows' in v ? sortKeys(out) : out
  }
  return typeof v === 'string' ? text(v) : v
}
function sortKeys(v) {
  if (Array.isArray(v)) return v.map(sortKeys)
  if (v && typeof v === 'object') return Object.fromEntries(Object.keys(v).sort().map((k) => [k, sortKeys(v[k])]))
  return v
}
const saved = (s) => s.replace(UUID, '<id>')

// ── PNG ──────────────────────────────────────────────────────────────────────
function decodePng(buf) {
  let p = 8
  let w = 0, h = 0, depth = 0, color = 0, interlace = 0
  const idat = []
  while (p < buf.length) {
    const len = buf.readUInt32BE(p)
    const type = buf.toString('latin1', p + 4, p + 8)
    const data = buf.subarray(p + 8, p + 8 + len)
    if (type === 'IHDR') [w, h, depth, color, interlace] = [data.readUInt32BE(0), data.readUInt32BE(4), data[8], data[9], data[12]]
    if (type === 'IDAT') idat.push(data)
    p += 12 + len
  }
  const channels = { 6: 4, 2: 3, 0: 1, 4: 2 }[color]
  if (depth !== 8 || !channels || interlace) return null
  const raw = inflateSync(Buffer.concat(idat))
  const stride = w * channels
  const px = Buffer.alloc(h * stride)
  for (let y = 0; y < h; y++) {
    const f = raw[y * (stride + 1)]
    for (let x = 0; x < stride; x++) {
      const r = raw[y * (stride + 1) + 1 + x]
      const a = x >= channels ? px[y * stride + x - channels] : 0
      const b = y ? px[(y - 1) * stride + x] : 0
      const c = y && x >= channels ? px[(y - 1) * stride + x - channels] : 0
      const pr = () => {
        const q = a + b - c, pa = Math.abs(q - a), pb = Math.abs(q - b), pc = Math.abs(q - c)
        return pa <= pb && pa <= pc ? a : pb <= pc ? b : c
      }
      px[y * stride + x] = (r + [0, a, b, (a + b) >> 1, f === 4 ? pr() : 0][f]) & 255
    }
  }
  return { w, h, channels, px }
}
function imageDiff(a64, b64) {
  if (a64 === b64) return null
  const a = decodePng(Buffer.from(a64, 'base64')), b = decodePng(Buffer.from(b64, 'base64'))
  if (!a || !b) return 'PNG non comparable (format)'
  if (a.w !== b.w || a.h !== b.h || a.channels !== b.channels) return `tailles ${a.w}×${a.h} ≠ ${b.w}×${b.h}`
  let differing = 0, max = 0
  for (let i = 0; i < a.px.length; i += a.channels) {
    let d = 0
    for (let k = 0; k < a.channels; k++) d = Math.max(d, Math.abs(a.px[i + k] - b.px[i + k]))
    if (d) differing++
    max = Math.max(max, d)
  }
  return differing ? `${differing} pixels différents sur ${a.w * a.h} (écart max ${max})` : null
}

// ── Comparaison ──────────────────────────────────────────────────────────────
function firstDiff(a, b) {
  const x = JSON.stringify(a, null, 1), y = JSON.stringify(b, null, 1)
  if (x === y) return null
  let i = 0
  while (x[i] === y[i]) i++
  return `\n    Node : …${x.slice(Math.max(0, i - 120), i + 160)}…\n    Rust : …${y.slice(Math.max(0, i - 120), i + 160)}…`
}
function compare(name, node, rust) {
  checked++
  const ni = [], ri = []
  const a = normalize(node, ni), b = normalize(rust, ri)
  const problems = []
  const d = firstDiff(a, b)
  if (d) problems.push(d)
  for (let i = 0; i < Math.max(ni.length, ri.length); i++) {
    const msg = ni[i] && ri[i] ? imageDiff(ni[i], ri[i]) : 'image absente'
    if (msg) problems.push(`image ${i} : ${msg}`)
  }
  if (problems.length) {
    failures.push(name)
    console.log(`✗ ${name}${problems.map((p) => (p.startsWith('\n') ? p : `\n    ${p}`)).join('')}`)
  } else if (verbose) console.log(`✓ ${name}${ni.length ? ` (${ni.length} image(s) identiques)` : ''}`)
  return a
}

async function outcome(f) {
  try {
    return { ok: await f() }
  } catch (e) {
    return { error: { name: e?.constructor?.name, code: e?.code, message: e?.message, data: e?.data } }
  }
}

// ── API : de quoi composer les cas ───────────────────────────────────────────
async function api(path, init = {}) {
  const r = await fetch(`${API}/api${path}`, {
    ...init,
    headers: { authorization: `Bearer ${TOKENS.admin}`, 'x-eodia-surface': 'mcp', 'content-type': 'application/json', ...init.headers },
  })
  return r.status === 204 ? null : r.json()
}
const tables = await api('/v1/tables?columns=1')
const { items } = await api('/v1/search?q=')
const metrics = await api('/v1/metrics')
const questions = items.filter((i) => i.kind === 'question')
const dashboards = items.filter((i) => i.kind === 'dashboard')
const table = (name) => tables.find((t) => t.name === name) ?? tables[0]
const clients = table('clients')
const commandes = table('commandes')
const fq = (t) => t.qualified
const dateCol = commandes.columns?.find((c) => /^(date|timestamp)/.test(c.type))?.name
const textCol = commandes.columns?.find((c) => /^varchar/.test(c.type))?.name
const run = `${Date.now()}`

const SQL_CHARTS = [
  ['bar', `select ${textCol ?? 'statut'} as k, count(*) as n from ${fq(commandes)} group by 1 order by 2 desc`],
  ['row', `select ${textCol ?? 'statut'} as k, count(*) as n from ${fq(commandes)} group by 1 order by 2 desc`],
  ['pie', `select ${textCol ?? 'statut'} as k, count(*) as n from ${fq(commandes)} group by 1 order by 2 desc`],
  ['funnel', `select ${textCol ?? 'statut'} as k, count(*) as n from ${fq(commandes)} group by 1 order by 2 desc`],
  ['line', `select date_trunc('month', ${dateCol}) as mois, count(*) as n from ${fq(commandes)} group by 1 order by 1`],
  ['area', `select date_trunc('month', ${dateCol}) as mois, ${textCol} as k, count(*) as n from ${fq(commandes)} group by 1, 2 order by 1`],
  ['scalar', `select count(*) as n from ${fq(commandes)}`],
  ['gauge', `select count(*) as n from ${fq(commandes)}`],
  ['table', `select * from ${fq(clients)} limit 5`],
  ['treemap', `select ${textCol ?? 'statut'} as k, count(*) as n from ${fq(commandes)} group by 1`],
  ['radar', `select ${textCol ?? 'statut'} as k, count(*) as n, sum(1) as m from ${fq(commandes)} group by 1`],
  ['scatter', `select count(*) as a, count(*) * 2 as b from ${fq(commandes)} group by ${textCol ?? 'statut'}`],
]

function toolCases() {
  const c = [
    ['whoami', {}],
    ['list_datasources', {}],
    ['search_schema', { query: 'client' }],
    ['search_schema', { query: 'email' }],
    ['search_schema', { query: 'zzzzqq' }],
    ['search_schema', {}],
    ['search_schema', { query: 3 }],
    ['describe_table', { table_id: clients.id }],
    ['describe_table', { table_id: commandes.id }],
    ['describe_table', { table_id: tables.at(-1).id }],
    ['describe_table', { table_id: '00000000-0000-0000-0000-000000000000' }],
    ['describe_table', { table_id: 'pas un id' }],
    ['list_metrics', {}],
    ['list_questions', {}],
    ['list_questions', { search: 'CA' }],
    ['list_questions', { search: 'zzzzqq' }],
    ['run_sql', { sql: `select * from ${fq(clients)} order by 1 limit 8` }],
    ['run_sql', { sql: `select count(*) as n from ${fq(commandes)};`, limit: 3 }],
    ['run_sql', { sql: `-- commentaire\nselect 1 as un, 'é' as accent` }],
    ['run_sql', { sql: 'select * from nulle_part' }],
    ['run_sql', { sql: 'selec 1' }],
    ['run_sql', { sql: `delete from ${fq(clients)}` }],
    ['run_sql', { sql: '' }],
    ['run_sql', { sql: 'select 1', limit: 0 }],
    ['run_sql', { sql: 'select 1', limit: 1.5 }],
    ['run_sql', { sql: 'select 1', limit: 99999999 }],
    ['run_question', { question_id: '00000000-0000-0000-0000-000000000000' }],
    ['run_question', {}],
    ['get_dashboard', { dashboard_id: '00000000-0000-0000-0000-000000000000' }],
    ['show_chart', {}],
    ['show_chart', { sql: 'select 1', visualization: 'map' }],
    ['show_chart', { sql: 'select 1', question_id: questions[0]?.id }],
    ['show_chart', { sql: `select * from ${fq(clients)} limit 3`, title: 'Clients' }],
    ['show_chart', { sql: 'selec 1', visualization: 'bar' }],
    ['query_metric', { metric_id: '00000000-0000-0000-0000-000000000000' }],
    ['query_metric', { metric_id: metrics[0]?.id, filters: [{ column: 'x', op: 'zz' }] }],
    ['query_metric', { metric_id: metrics[0]?.id, group_by: { column: 'colonne_inconnue' } }],
    ['query_metric', { metric_id: metrics[0]?.id, time_unit: 'month', time_column: 'colonne_inconnue' }],
    ['save_question', { name: 'x' }],
    ['save_question', { name: 'x', sql: 'selec 1' }],
    ['save_question', { name: 'x', sql: 'select 1', folder_id: 'pas un dossier' }],
    ['unknown_tool', {}],
  ]
  for (const [viz, sql] of SQL_CHARTS) {
    c.push(['show_chart', { sql, visualization: viz, title: `Graphique ${viz} — été` }])
    if (viz === 'bar' || viz === 'area') c.push(['show_chart', { sql, visualization: viz, stack: 'stacked', title: 'Empilé' }])
  }
  for (const q of questions) {
    c.push(['run_question', { question_id: q.id }])
    c.push(['show_chart', { question_id: q.id }])
  }
  for (const d of dashboards) c.push(['get_dashboard', { dashboard_id: d.id }])
  for (const m of metrics) {
    c.push(['query_metric', { metric_id: m.id }])
    c.push(['query_metric', { metric_id: m.id, time_unit: 'month' }])
    if (textCol) c.push(['query_metric', { metric_id: m.id, group_by: { column: textCol, table_id: commandes.id } }])
    if (textCol)
      c.push(['query_metric', { metric_id: m.id, filters: [{ column: textCol, table_id: commandes.id, op: 'not_empty' }] }])
  }
  return c
}

// ── Client du SDK ────────────────────────────────────────────────────────────
async function connect(url, who) {
  const client = new Client({ name: 'mcp-parity', version: '1.0.0' }, { capabilities: {} })
  const transport = new StreamableHTTPClientTransport(new URL(url), {
    requestInit: { headers: { authorization: `Bearer ${TOKENS[who]}` } },
  })
  await client.connect(transport)
  return client
}
function session(client) {
  return {
    protocolVersion: client.transport?.protocolVersion,
    server: client.getServerVersion(),
    capabilities: client.getServerCapabilities(),
    instructions: client.getInstructions(),
  }
}
async function standard(client, label) {
  return {
    [`${label} initialize`]: session(client),
    [`${label} tools/list`]: await outcome(() => client.listTools()),
    [`${label} resources/list`]: await outcome(() => client.listResources()),
    [`${label} resources/templates/list`]: await outcome(() => client.listResourceTemplates()),
    [`${label} prompts/list`]: await outcome(() => client.listPrompts()),
    [`${label} resources/read chart`]: await outcome(() => client.readResource({ uri: 'ui://eodia/chart.html' })),
    [`${label} resources/read inconnue`]: await outcome(() => client.readResource({ uri: 'ui://eodia/autre.html' })),
    [`${label} ping`]: await outcome(() => client.ping()),
    [`${label} completion`]: await outcome(() => client.complete({ ref: { type: 'ref/prompt', name: 'x' }, argument: { name: 'a', value: '' } })),
  }
}

async function sdkPhase() {
  for (const who of ['admin', 'analyste']) {
    const [n, r] = [await connect(NODE, who), await connect(RUST, who)]
    const [sn, sr] = [await standard(n, who), await standard(r, who)]
    for (const k of Object.keys(sn)) if (!only || only.test(k)) compare(k, sn[k], sr[k])
    const cases = toolCases()
    for (let i = 0; i < cases.length; i++) {
      const [name, a] = cases[i]
      const label = `${who} ${name} #${i} ${JSON.stringify(a).slice(0, 90)}`
      if (only && !only.test(label)) continue
      const call = (c) => outcome(() => c.callTool({ name, arguments: a }))
      compare(label, await call(n), await call(r))
    }
    // save_question: a new question each, with its own id.
    const label = `${who} save_question valide`
    if (!only || only.test(label)) {
      const a = { name: `Parité MCP ${run}`, sql: 'select 1 as un;;', visualization: 'scalar', description: 'Créée par bench/mcp-parity.mjs' }
      const [x, y] = [await outcome(() => n.callTool({ name: 'save_question', arguments: a })), await outcome(() => r.callTool({ name: 'save_question', arguments: a }))]
      for (const o of [x, y]) for (const id of JSON.stringify(o).match(UUID) ?? []) created.add(id)
      compare(label, JSON.parse(saved(JSON.stringify(x))), JSON.parse(saved(JSON.stringify(y))))
    }
    await n.close()
    await r.close()
  }
}

// La personne analyste voit des lignes filtrées et des e-mails masqués : vérifié ici, pas supposé.
async function securityCheck() {
  const out = {}
  for (const who of ['admin', 'analyste']) {
    const c = await connect(RUST, who)
    const call = async (sql) => (await c.callTool({ name: 'run_sql', arguments: { sql } })).content[0].text
    out[who] = {
      rows: Number(/\|\s*(\d+)\s*\|\s*$/m.exec(await call(`select count(*) as n from ${fq(clients)}`))?.[1] ?? NaN),
      emails: ((await call(`select * from ${fq(clients)} order by 1 limit 20`)).match(/[\w.+-]+@[\w-]+\.[\w.]+/g) ?? []).length,
    }
    await c.close()
  }
  checked++
  const { admin: a, analyste: b } = out
  const ok = b.rows < a.rows && b.emails < a.emails
  if (!ok) failures.push('sécurité analyste')
  console.log(`${ok ? '✓' : '✗'} analyste (Rust) : ${b.rows} clients sur ${a.rows}, e-mails lisibles ${b.emails} sur ${a.emails} (20 premières lignes)`)
}

// ── HTTP brut ────────────────────────────────────────────────────────────────
const FRAMING = new Set(['date', 'connection', 'keep-alive', 'content-length', 'transfer-encoding'])
async function raw(base, [method, path, headers, body], wait) {
  const url = new URL(path, base)
  const ac = new AbortController()
  const r = await fetch(url, { method, headers, body, signal: ac.signal })
  const h = Object.fromEntries([...r.headers].filter(([k]) => !FRAMING.has(k)))
  let text = ''
  const reader = r.body?.getReader()
  if (reader) {
    const dec = new TextDecoder()
    const timer = wait ? setTimeout(() => ac.abort(), wait) : null
    try {
      for (;;) {
        const { done, value } = await reader.read()
        if (done) break
        text += dec.decode(value, { stream: true })
      }
    } catch {
      text += '<flux encore ouvert>'
    }
    if (timer) clearTimeout(timer)
  }
  return { status: r.status, headers: h, body: text }
}
function rawCases() {
  const T = `Bearer ${TOKENS.admin}`
  const H = { 'content-type': 'application/json', accept: 'application/json, text/event-stream', authorization: T }
  const j = (m) => JSON.stringify(m)
  const P = (body, headers = H) => ['POST', '/mcp', headers, typeof body === 'string' ? body : j(body)]
  const slow = `select count(*) from ${fq(commandes)} a cross join (select * from ${fq(commandes)} limit 2000) b`
  return {
    noParamsCall: P({ jsonrpc: '2.0', id: 1, method: 'tools/call' }),
    callNoName: P({ jsonrpc: '2.0', id: 1, method: 'tools/call', params: { arguments: {} } }),
    callArgsArray: P({ jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name: 'whoami', arguments: [] } }),
    readNoUri: P({ jsonrpc: '2.0', id: 1, method: 'resources/read', params: {} }),
    readBadUri: P({ jsonrpc: '2.0', id: 1, method: 'resources/read', params: { uri: 'not a uri' } }),
    badArgs: P({ jsonrpc: '2.0', id: 2, method: 'tools/call', params: { name: 'run_sql', arguments: { sql: '', limit: -1.5 } } }),
    badArgs2: P({ jsonrpc: '2.0', id: 2, method: 'tools/call', params: { name: 'query_metric', arguments: { filters: [{ op: 'zz', values: [{}] }], group_by: 3 } } }),
    badArgs3: P({ jsonrpc: '2.0', id: 2, method: 'tools/call', params: { name: 'show_chart', arguments: { parameters: { a: 1, b: ['x', 2] }, visualization: 'map' } } }),
    protoKey: P('{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"run_question","arguments":{"question_id":"x","parameters":{"__proto__":1,"constructor":2}}}}'),
    notif: P({ jsonrpc: '2.0', method: 'notifications/initialized' }),
    batch: P([{ jsonrpc: '2.0', id: 1, method: 'ping' }, { jsonrpc: '2.0', method: 'notifications/initialized' }, { jsonrpc: '2.0', id: 2, method: 'resources/list' }, { jsonrpc: '2.0', id: 3, method: 'nope' }]),
    batchCalls: P([{ jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name: 'whoami' } }, { jsonrpc: '2.0', id: 'b', method: 'tools/call', params: { name: 'nope' } }, { jsonrpc: '2.0', id: 2, method: 'ping' }]),
    batchCancel: P([{ jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name: 'run_sql', arguments: { sql: slow } } }, { jsonrpc: '2.0', method: 'notifications/cancelled', params: { requestId: 1 } }, { jsonrpc: '2.0', id: 2, method: 'ping' }]),
    batchInit: P([{ jsonrpc: '2.0', id: 1, method: 'initialize', params: {} }, { jsonrpc: '2.0', id: 2, method: 'ping' }]),
    task: P({ jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name: 'whoami', task: { ttl: 1000 } } }),
    taskList: P({ jsonrpc: '2.0', id: 1, method: 'tools/list', params: { task: { ttl: 1 } } }),
    initBad: P({ jsonrpc: '2.0', id: 1, method: 'initialize', params: {} }),
    initOld: P({ jsonrpc: '2.0', id: 1, method: 'initialize', params: { protocolVersion: '1999-01-01', capabilities: {}, clientInfo: { name: 'x', version: '1' } } }),
    initElicit: P({ jsonrpc: '2.0', id: 1, method: 'initialize', params: { protocolVersion: '2025-06-18', capabilities: { elicitation: {}, sampling: {} }, clientInfo: { name: 'x', version: '1' } } }),
    invalidMsg: P({ foo: 1 }),
    nullMsg: P('null'),
    emptyBatch: P('[]'),
    emptyBody: P(''),
    badJson: P('{'),
    noAccept: P({ jsonrpc: '2.0', id: 1, method: 'ping' }, { ...H, accept: 'application/json' }),
    badCT: P({ jsonrpc: '2.0', id: 1, method: 'ping' }, { ...H, 'content-type': 'text/plain' }),
    ctParams: P({ jsonrpc: '2.0', id: 1, method: 'ping' }, { ...H, 'content-type': 'Application/JSON; charset=utf-8' }),
    badVersion: P({ jsonrpc: '2.0', id: 1, method: 'ping' }, { ...H, 'mcp-protocol-version': '2020-01-01' }),
    goodVersion: P({ jsonrpc: '2.0', id: 1, method: 'ping' }, { ...H, 'mcp-protocol-version': '2025-06-18' }),
    noAuth: P({ jsonrpc: '2.0', id: 1, method: 'ping' }, { ...H, authorization: '' }),
    basicAuth: P({ jsonrpc: '2.0', id: 1, method: 'ping' }, { ...H, authorization: 'Basic eDp5' }),
    badToken: P({ jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name: 'whoami' } }, { ...H, authorization: 'Bearer eoi_nimportequoi' }),
    get: ['GET', '/mcp', { authorization: T }, undefined],
    del: ['DELETE', '/mcp', { authorization: T }, undefined],
    options: ['OPTIONS', '/mcp', { origin: 'http://x' }, undefined],
    slash: P({ jsonrpc: '2.0', id: 1, method: 'ping' }),
    unknownMethod: P({ jsonrpc: '2.0', id: 1, method: 'foo/bar' }),
    response: P({ jsonrpc: '2.0', id: 1, result: {} }),
    idNull: P({ jsonrpc: '2.0', id: null, method: 'ping' }),
    complete: P({ jsonrpc: '2.0', id: 1, method: 'completion/complete', params: {} }),
    logging: P({ jsonrpc: '2.0', id: 1, method: 'logging/setLevel', params: { level: 'info' } }),
    pingParams: P({ jsonrpc: '2.0', id: 1, method: 'ping', params: { _meta: { x: 1 } } }),
    listCursor: P({ jsonrpc: '2.0', id: 1, method: 'tools/list', params: { cursor: 'x' } }),
  }
}
async function rawPhase() {
  const cases = rawCases()
  cases.slash = ['POST', '/mcp/?a=1', cases.slash[2], cases.slash[3]]
  for (const [k, c] of Object.entries(cases)) {
    if (only && !only.test(`http ${k}`)) continue
    const wait = k === 'batchCancel' ? 4000 : 0
    const [a, b] = [await raw(NODE, c, wait), await raw(RUST, c, wait)]
    compare(`http ${k}`, a, b)
  }
}

// ── stdio ────────────────────────────────────────────────────────────────────
async function stdioPhase() {
  const exe = process.env.RUST_MCP_BIN ?? join(here, '..', 'target', 'debug', process.platform === 'win32' ? 'eodia-mcp.exe' : 'eodia-mcp')
  if (!existsSync(exe)) {
    console.log(`(stdio non testé : ${exe} introuvable — RUST_MCP_BIN)`)
    return
  }
  const env = { ...process.env, EODIA_URL: API, EODIA_TOKEN: TOKENS.analyste }
  const tsx = join(root, 'apps/mcp/node_modules/tsx/dist/cli.mjs')
  const start = async (command, args, cwd) => {
    const client = new Client({ name: 'mcp-parity', version: '1.0.0' }, { capabilities: {} })
    await client.connect(new StdioClientTransport({ command, args, cwd, env, stderr: 'pipe' }))
    return client
  }
  const n = await start(process.execPath, [tsx, 'src/server.ts', '--stdio'], join(root, 'apps/mcp'))
  const r = await start(exe, ['--stdio'], root)
  const [sn, sr] = [await standard(n, 'stdio'), await standard(r, 'stdio')]
  for (const k of Object.keys(sn)) if (!only || only.test(k)) compare(k, sn[k], sr[k])
  for (const [name, a] of [['whoami', {}], ['run_sql', { sql: `select * from ${fq(clients)} order by 1 limit 4` }], ['show_chart', { sql: SQL_CHARTS[0][1], visualization: 'bar' }], ['run_sql', { sql: '' }]]) {
    const label = `stdio ${name} ${JSON.stringify(a).slice(0, 60)}`
    if (only && !only.test(label)) continue
    const call = (c) => outcome(() => c.callTool({ name, arguments: a }))
    compare(label, await call(n), await call(r))
  }
  await n.close()
  await r.close()
  // Sans jeton : le message et le code de sortie.
  const noToken = (cmd, a, cwd) => {
    const p = spawnSync(cmd, a, { cwd, env: { ...process.env, EODIA_TOKEN: '' }, input: '', encoding: 'utf8' })
    return { status: p.status, stderr: p.stderr.trim().split('\n').at(-1) }
  }
  compare('stdio sans jeton', noToken(process.execPath, [tsx, 'src/server.ts', '--stdio'], join(root, 'apps/mcp')), noToken(exe, ['--stdio'], root))
}

try {
  await sdkPhase()
  await securityCheck()
  await rawPhase()
  if (!args.includes('--no-stdio')) await stdioPhase()
} finally {
  for (const id of created) await api(`/v1/questions/${id}`, { method: 'DELETE', headers: { 'x-eodia-csrf': '1' } }).catch(() => {})
}
console.log(`\n${checked - failures.length}/${checked} identiques${failures.length ? ` — écarts : ${failures.join(', ')}` : ''}`)
process.exit(failures.length ? 1 : 0)
