// Mêmes questions OPA (celles que Trino pose) aux deux points de décision ; réponses comparées.
export async function opaSamples() {
  const r = await fetch('http://localhost:4100/api/auth/login', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ email: 'analyste@eodia.local', password: 'eodia-insights' }) })
  const cookie = r.headers.getSetCookie()[0].split(';')[0]
  const me = await (await fetch('http://localhost:4100/api/v1/me', { headers: { cookie } })).json()
  const user = `${me.id}@${me.workspace.id}`
  const ctx = (u) => ({ identity: { user: u, groups: [] }, softwareStack: { trinoVersion: '476' } })
  const table = { catalogName: 'boutique', schemaName: 'public', tableName: 'clients' }
  const col = (c) => ({ column: { ...table, columnName: c, columnType: 'varchar' } })
  return [
    ['allow', { context: ctx(user), action: { operation: 'ExecuteQuery' } }],
    ['allow', { context: ctx(user), action: { operation: 'AccessCatalog', resource: { catalog: { name: 'boutique' } } } }],
    ['allow', { context: ctx(user), action: { operation: 'SelectFromColumns', resource: { table: { ...table, columns: ['id', 'email', 'ville'] } } } }],
    ['allow', { context: ctx('inconnu@x'), action: { operation: 'SelectFromColumns', resource: { table: { ...table, columns: ['id'] } } } }],
    ['allow', { context: ctx('eodia-service'), action: { operation: 'ShowSchemas', resource: { catalog: { name: 'boutique' } } } }],
    ['batch', { context: ctx(user), action: { operation: 'FilterCatalogs', filterResources: [{ catalog: { name: 'boutique' } }, { catalog: { name: 'system' } }, { catalog: { name: 'nope' } }] } }],
    ['batch', { context: ctx(user), action: { operation: 'FilterColumns', filterResources: [{ table: { ...table, columns: ['id', 'email', 'nom', 'ville'] } }] } }],
    ['row-filters', { context: ctx(user), action: { operation: 'GetRowFilters', resource: { table } } }],
    ['column-masks', { context: ctx(user), action: { operation: 'GetColumnMask', filterResources: [col('email'), col('nom'), col('ville')] } }],
    ['batch', { context: ctx(user), action: { operation: 'FilterCatalogs', filterResources: [{ catalog: { name: 'basedb' } }] } }],
  ]
}
const isMain = process.argv[1]?.endsWith('opa.mjs')
const RUST = process.env.RUST_URL ?? 'http://localhost:4100'
if (isMain) {
  let failures = 0
  for (const [kind, input] of await opaSamples()) {
    const ask = async (base) => (await fetch(`${base}/internal/opa/dev-opa-secret/${kind}`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ input }) })).text()
    const [n, r] = [await ask('http://localhost:4100'), await ask(RUST)]
    if (n !== r) failures++
    console.log(`${n === r ? 'OK  ' : 'DIFF'} ${kind} ${input.action.operation} ${input.context.identity.user.slice(0, 12)}… → ${r.slice(0, 160)}${n === r ? '' : `\n     node → ${n.slice(0, 160)}`}`)
  }
  const bad = await fetch(`${RUST}/internal/opa/mauvais/allow`, { method: 'POST', body: '{}' })
  console.log(`${bad.status === 403 ? 'OK  ' : 'DIFF'} mauvais secret → ${bad.status} ${await bad.text()}`)
  process.exit(failures ? 1 : 0)
}
