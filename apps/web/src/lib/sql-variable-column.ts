import type { SqlVariable, TableMeta } from '@eodia/contracts'

const IDENT = String.raw`(?:"[^"]+"|[\w$]+)`
const PATH = String.raw`${IDENT}(?:\s*\.\s*${IDENT})*`

/** `"a"."B".c` → `['a', 'b', 'c']`. */
const partsOf = (path: string) =>
  path
    .split('.')
    .map((p) => p.trim().replace(/^"|"$/g, '').toLowerCase())
    .filter(Boolean)

const escape = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')

/**
 * The column a SQL variable bears on, by its name: the one a `filter` variable names, or the one
 * the statement compares it with (`canal = {{canal}}`, `canal IN ({{canal}})`), else its own name.
 */
function comparedName(sql: string, variable: SqlVariable): string {
  if (variable.column) return partsOf(variable.column).pop() ?? variable.name.toLowerCase()
  const tag = String.raw`\{\{\s*${escape(variable.name)}\s*\}\}`
  const before = new RegExp(
    String.raw`(${PATH})\s*(?:=|<>|!=|\bnot\s+in\b|\bin\b|\bnot\s+like\b|\blike\b|\bilike\b)\s*\(?\s*${tag}`,
    'i',
  ).exec(sql)
  const after = new RegExp(String.raw`${tag}\s*(?:=|<>|!=)\s*(${PATH})`, 'i').exec(sql)
  const path = before?.[1] ?? after?.[1]
  return (path && partsOf(path).pop()) || variable.name.toLowerCase()
}

/**
 * The catalog column whose values a SQL card's variable takes: the column of that name — the one
 * compared, else the variable's own — in one of the tables the statement reads (`FROM`, `JOIN`),
 * a common table expression's own tables included. Nothing when none of them has it.
 */
export function sqlVariableColumn(
  sql: string,
  variable: SqlVariable,
  tables: readonly TableMeta[],
): string | undefined {
  const names = [...new Set([comparedName(sql, variable), variable.name.toLowerCase()])]
  const read = [...sql.matchAll(new RegExp(String.raw`\b(?:from|join)\s+(${PATH})`, 'gi'))].map(
    (m) => partsOf(m[1] as string),
  )
  for (const name of names) {
    for (const ref of read) {
      for (const t of tables) {
        const own = partsOf(t.qualified)
        if (ref.length > own.length || ref.some((p, i) => p !== own[own.length - ref.length + i]))
          continue
        const col = t.columns?.find((c) => c.name.toLowerCase() === name)
        if (col) return col.id
      }
    }
  }
  return undefined
}
