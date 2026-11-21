// The demo's content (`demo_content`) written by Node and by Rust, compared — without touching the
// catalogue: two scratch databases `zz_demo_node` / `zz_demo_rust` (same PostgreSQL server) are
// migrated, filled with a copy of the catalogue (people, spaces, sources, tables), emptied of
// content (folders, questions, dashboards, custom groups, rights), and each implementation
// writes the demo into its own.
//   cd rust-server
//   ..\apps\api\node_modules\.bin\tsx bench\demo-parity.mts prepare     # databases + payload
//   ..\apps\api\node_modules\.bin\tsx bench\demo-parity.mts node        # demoContent (TypeScript)
//   $env:DATABASE_URL="postgres://…/zz_demo_rust"; cargo run -p eodia-admin --example demo_content -- bench\demo-parity.payload.json
//   ..\apps\api\node_modules\.bin\tsx bench\demo-parity.mts compare     # row by row
//   ..\apps\api\node_modules\.bin\tsx bench\demo-parity.mts drop        # the databases dropped
// Generated ids are named after what their row holds; timestamps are left out.
import { readFileSync, rmSync, writeFileSync } from 'node:fs'
import { loadConfig } from '../../packages/core/src/config.ts'
import { Core } from '../../packages/core/src/context.ts'
import { demoContent } from '../../packages/core/src/demo.ts'

const DATABASES = ['zz_demo_node', 'zz_demo_rust']
const NOT_COPIED = new Set([
  'catalog_migration',
  'query_execution',
  'audit_log',
  'session',
  'result_cache',
  'job',
  'ai_conversation',
  'ai_call',
  'recent_view',
])
const CONTENT = [
  'folder',
  'question',
  'dashboard',
  'bookmark',
  'folder_permission',
  'data_permission',
  'query_permission',
  'column_permission',
  'row_policy',
  'column_value',
]
const PAYLOAD_FILE = new URL('./demo-parity.payload.json', import.meta.url)

const config = loadConfig()
const schema = config.databaseSchema
const urlOf = (db: string) => {
  const u = new URL(config.databaseUrl)
  u.pathname = '/' + db
  return u.toString()
}
const coreOf = (db: string) => new Core({ ...config, databaseUrl: urlOf(db) })
const main = new Core(config)
const q = async (core: Core, sql: string, params: unknown[] = []) => (await core.db.pool.query(sql, params)).rows

async function tables(core: Core) {
  return (
    await q(
      core,
      `SELECT table_name FROM information_schema.tables WHERE table_schema = $1 AND table_type = 'BASE TABLE' ORDER BY 1`,
      [schema],
    )
  ).map((r) => r.table_name as string)
}

async function columns(core: Core, table: string) {
  return (
    await q(
      core,
      `SELECT column_name FROM information_schema.columns WHERE table_schema = $1 AND table_name = $2 AND is_generated = 'NEVER' ORDER BY ordinal_position`,
      [schema, table],
    )
  ).map((r) => r.column_name as string)
}

async function prepare() {
  const source = new Set(await tables(main))
  for (const db of DATABASES) {
    await q(main, `DROP DATABASE IF EXISTS ${db} WITH (FORCE)`)
    await q(main, `CREATE DATABASE ${db}`)
    const scratch = coreOf(db)
    try {
      await scratch.migrate()
      const pending = (await tables(scratch)).filter((t) => source.has(t) && !NOT_COPIED.has(t))
      // Foreign keys (some circular) checked by no one during the copy: a superuser setting.
      const client = await scratch.db.pool.connect()
      try {
        await client.query(`SET session_replication_role = replica`)
        for (const t of pending) {
          const theirs = new Set(await columns(main, t))
          const cols = (await columns(scratch, t)).filter((c) => theirs.has(c)).map((c) => `"${c}"`)
          const [{ rows }] = await q(main, `SELECT coalesce(json_agg(x), '[]') AS rows FROM "${t}" x`)
          await client.query(
            `INSERT INTO "${t}" (${cols}) OVERRIDING SYSTEM VALUE SELECT ${cols} FROM json_populate_recordset(null::"${t}", $1::json) ON CONFLICT DO NOTHING`,
            [JSON.stringify(rows)],
          )
        }
        await client.query(`SET session_replication_role = origin`)
      } finally {
        client.release()
      }
      for (const r of await q(
        scratch,
        `SELECT table_name, column_name, pg_get_serial_sequence(format('%I.%I', table_schema, table_name), column_name) AS seq
         FROM information_schema.columns WHERE table_schema = $1`,
        [schema],
      ))
        if (r.seq)
          await q(
            scratch,
            `SELECT setval($1, greatest(1, (SELECT coalesce(max("${r.column_name}"), 0) FROM "${r.table_name}")))`,
            [r.seq],
          )
      await q(scratch, `TRUNCATE ${CONTENT.map((t) => `"${t}"`).join(', ')} CASCADE`)
      await q(scratch, `DELETE FROM db_relation WHERE origin = 'manual'`)
      await q(scratch, `DELETE FROM user_group WHERE kind = 'custom'`)
    } finally {
      await scratch.db.pool.end()
    }
  }
  const id = async (sql: string) => (await q(main, sql))[0]?.id ?? null
  const payload = {
    user: await id(`SELECT id FROM app_user WHERE email = 'equipe-data@eodia.local'`),
    admin: await id(`SELECT id FROM app_user WHERE email = 'admin@eodia.local'`),
    analyst: await id(`SELECT id FROM app_user WHERE email = 'analyste@eodia.local'`),
    arvor: await id(`SELECT id FROM workspace WHERE name = 'Maison Arvor'`),
    care: await id(`SELECT id FROM workspace WHERE name = 'Service client'`),
  }
  writeFileSync(PAYLOAD_FILE, JSON.stringify(payload))
  console.log(JSON.stringify(payload))
}

async function runNode() {
  const payload = JSON.parse(readFileSync(PAYLOAD_FILE, 'utf8'))
  const scratch = coreOf(DATABASES[0])
  try {
    console.log(JSON.stringify(await demoContent(scratch, payload)))
  } finally {
    await scratch.db.pool.end()
  }
}

const UUID = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g
const VOLATILE = /^at$|_at$|_on$/

function hashOf(s: string) {
  let h = 0
  for (let i = 0; i < s.length; i++) h = (Math.imul(31, h) + s.charCodeAt(i)) | 0
  return (h >>> 0).toString(16)
}

async function dump(db: string) {
  const scratch = coreOf(db)
  const out: Record<string, Record<string, unknown>[]> = {}
  try {
    for (const t of await tables(scratch)) {
      if (t === 'catalog_migration') continue
      out[t] = (await q(scratch, `SELECT * FROM "${t}"`)).map((row) =>
        Object.fromEntries(Object.entries(row).filter(([k]) => !VOLATILE.test(k))),
      )
    }
  } finally {
    await scratch.db.pool.end()
  }
  const text = (v: unknown) => JSON.stringify(v, (_, x) => (x instanceof Date ? x.toISOString() : x))
  // Each id named after its row (the uuids it holds left out), numbered when rows repeat.
  const names = new Map<string, string>()
  for (const [t, rows] of Object.entries(out)) {
    const seen = new Map<string, number>()
    const keyed = rows
      .filter((row) => typeof row.id === 'string' && /^[0-9a-f-]{36}$/.test(row.id as string))
      .map((row) => ({ id: row.id as string, what: text({ ...row, id: null }).replace(UUID, '·') }))
      .sort((a, b) => a.what.localeCompare(b.what))
    for (const { id, what } of keyed) {
      const n = (seen.get(what) ?? 0) + 1
      seen.set(what, n)
      names.set(id, `${t}#${hashOf(what)}${n > 1 ? `/${n}` : ''}`)
    }
  }
  const normal: Record<string, string[]> = {}
  for (const [t, rows] of Object.entries(out))
    normal[t] = rows.map((row) => text(row).replace(UUID, (u) => names.get(u) ?? u)).sort()
  return normal
}

async function compare() {
  const [a, b] = [await dump(DATABASES[0]), await dump(DATABASES[1])]
  let same = 0
  let total = 0
  for (const t of Object.keys(a)) {
    const [x, y] = [a[t], b[t] ?? []]
    if (!x.length && !y.length) continue
    total++
    const onlyNode = x.filter((r) => !y.includes(r))
    const onlyRust = y.filter((r) => !x.includes(r))
    if (!onlyNode.length && !onlyRust.length) {
      same++
      console.log(`  = ${t} (${x.length})`)
      continue
    }
    console.log(`  ≠ ${t} : node ${x.length}, rust ${y.length} (${onlyNode.length} / ${onlyRust.length} propres)`)
    for (const r of onlyNode.slice(0, 2)) console.log(`      node : ${r.slice(0, 700)}`)
    for (const r of onlyRust.slice(0, 2)) console.log(`      rust : ${r.slice(0, 700)}`)
  }
  console.log(`${same}/${total} tables identiques`)
}

async function drop() {
  for (const db of DATABASES) await q(main, `DROP DATABASE IF EXISTS ${db} WITH (FORCE)`)
  rmSync(PAYLOAD_FILE, { force: true })
  console.log('bases supprimées')
}

const step = process.argv[2]
try {
  if (step === 'prepare') await prepare()
  else if (step === 'node') await runNode()
  else if (step === 'compare') await compare()
  else if (step === 'drop') await drop()
  else console.log('prepare | node | compare | drop')
} finally {
  await main.db.pool.end()
}
