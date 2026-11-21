// Fills `crates/contracts/tests/zod_cases.json` with what zod (the real one, in Node) answers for
// each case: `{ schema, input }` → `{ ok }` or `{ issues }`. `cargo test -p eodia-contracts` then
// checks that the Rust schemas answer exactly the same. Add cases, rerun:
//   corepack pnpm exec tsx apps/server/tools/zod-cases.mts
import { readFileSync, writeFileSync } from 'node:fs'
import * as contracts from '../../../packages/contracts/src/index.ts'

type Schema = {
  safeParse?: (v: unknown) => { success: boolean; data?: unknown; error?: { issues: unknown } }
}
const file = new URL('../crates/contracts/tests/zod_cases.json', import.meta.url)
const cases: { schema: string; input: unknown; expected?: unknown }[] = JSON.parse(
  readFileSync(file, 'utf8'),
)
for (const c of cases) {
  const schema = (contracts as unknown as Record<string, Schema>)[c.schema]
  if (!schema?.safeParse) throw new Error(`schéma inconnu : ${c.schema}`)
  const r = schema.safeParse(c.input)
  c.expected = r.success ? { ok: r.data } : { issues: r.error?.issues }
}
writeFileSync(file, JSON.stringify(cases, null, 1) + '\n')
console.log(`${cases.length} cas`)
