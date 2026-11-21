// Regenerates `crates/contracts/src/constants.rs` from `packages/contracts/src` — every exported
// constant that is data (lists, sets, regexes, numbers, records): the Rust side never retypes them.
//   corepack pnpm exec tsx apps/server/tools/gen-constants.mts
import { writeFileSync } from 'node:fs'
import * as contracts from '../../../packages/contracts/src/index.ts'

const lines: string[] = [
  '//! Généré par `tools/gen-constants.mts` depuis `packages/contracts/src` : ne pas modifier à la main.',
  '#![allow(clippy::all)]',
  'use serde_json::Value;',
  'use std::sync::LazyLock;',
  '',
]
const str = (s: string) => JSON.stringify(s)
const isPlain = (v: unknown) => v === null || ['string', 'number', 'boolean'].includes(typeof v)

for (const [name, value] of Object.entries(contracts).sort(([a], [b]) => a.localeCompare(b))) {
  if (!/^[A-Z][A-Z0-9_]*$/.test(name)) continue
  if (typeof value === 'function' || (value && typeof value === 'object' && 'safeParse' in value))
    continue
  if (typeof value === 'string') lines.push(`pub const ${name}: &str = ${str(value)};`)
  else if (typeof value === 'number')
    lines.push(`pub const ${name}: ${Number.isInteger(value) ? 'i64' : 'f64'} = ${value};`)
  else if (value instanceof RegExp)
    lines.push(
      `/// \`/${value.source}/${value.flags}\`\npub const ${name}: &str = ${str(value.source)};`,
    )
  else if (
    (Array.isArray(value) || value instanceof Set) &&
    [...value].every((v) => typeof v === 'string')
  )
    lines.push(`pub const ${name}: &[&str] = &[${[...value].map(str).join(', ')}];`)
  else if (value && typeof value === 'object') {
    const json = JSON.stringify(value instanceof Set ? [...value] : value)
    lines.push(
      `pub static ${name}: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(${JSON.stringify(json)}).unwrap());`,
    )
    const entries = Object.entries(value)
    if (
      !Array.isArray(value) &&
      entries.length &&
      entries.every(([k, v]) => /^[a-z_][a-z0-9_]*$/i.test(k) && isPlain(v) && v !== null)
    ) {
      const floats = entries.some(([, v]) => typeof v === 'number' && !Number.isInteger(v))
      lines.push(`pub mod ${name.toLowerCase()} {`)
      for (const [k, v] of entries) {
        const c = k.toUpperCase()
        if (typeof v === 'number')
          lines.push(
            floats ? `    pub const ${c}: f64 = ${v}f64;` : `    pub const ${c}: i64 = ${v};`,
          )
        else if (typeof v === 'boolean') lines.push(`    pub const ${c}: bool = ${v};`)
        else lines.push(`    pub const ${c}: &str = ${str(v as string)};`)
      }
      lines.push('}')
    }
  } else continue
}
writeFileSync(
  new URL('../crates/contracts/src/constants.rs', import.meta.url),
  lines.join('\n') + '\n',
)
console.log(`constants.rs : ${lines.length} lignes`)
