'use client'

import { usePathname } from 'next/navigation'
import { useEffect } from 'react'
import { withBase } from './base-path'

const UUID = '[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}'
const LEADING = new RegExp(`^${UUID}`, 'i')
const SLUGGED = new RegExp(`/(${UUID})-[^/?#]*`, 'gi')

/** A title as it reads in an address: `Ventes de la boutique` → `ventes-de-la-boutique`. */
export function slugify(title: string): string {
  return title
    .normalize('NFD')
    .replace(/\p{M}/gu, '')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .slice(0, 60)
    .replace(/^-+|-+$/g, '')
}

/** An identifier followed by its title, for a readable address; the identifier alone if the title gives no word. */
export const withSlug = (id: string, title?: string | null): string => {
  const slug = title ? slugify(title) : ''
  return slug ? `${id}-${slug}` : id
}

/** The identifier an address's segment carries, with or without its title after it. */
export const idOf = (segment: string): string => LEADING.exec(segment)?.[0] ?? segment

/** An address without the titles after its identifiers: what to compare links with. */
export const barePath = (path: string): string => path.replace(SLUGGED, '/$1')

/**
 * The address of what the page shows, with its title once known (`/dashboard/<id>-ventes`):
 * rewritten in place, its query and anchor kept — again after a navigation that drops it.
 */
export function useSlug(base: string, id: string, title: string | null | undefined): void {
  const path = usePathname()
  useEffect(() => {
    if (!title) return
    const wanted = withBase(`${base}/${withSlug(id, title)}`)
    if (barePath(path) !== `${base}/${id}` || window.location.pathname === wanted) return
    window.history.replaceState(
      window.history.state,
      '',
      `${wanted}${window.location.search}${window.location.hash}`,
    )
  }, [base, id, title, path])
}
