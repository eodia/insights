/**
 * Le chemin sous lequel l'interface est servie (`INSIGHTS_BASE_PATH` à la construction, ex.
 * `/insights`) ; vide à la racine. Next le préfixe seul à ses liens et à son routeur ; les
 * adresses écrites à la main — appels à l'API, `window.location` — le prennent d'ici.
 */
export const BASE_PATH = process.env.NEXT_PUBLIC_BASE_PATH ?? ''

/** An address of this interface or its API (`/api/v1/…`), as the browser must ask for it. */
export function withBase(path: string): string {
  if (!BASE_PATH || !path.startsWith('/') || path.startsWith('//')) return path
  if (path === BASE_PATH || path.startsWith(`${BASE_PATH}/`) || path.startsWith(`${BASE_PATH}?`))
    return path
  return `${BASE_PATH}${path}`
}

/** A browser path (`window.location.pathname`) as the interface's routes know it: without its base. */
export function appPath(pathname: string): string {
  if (!BASE_PATH) return pathname
  if (pathname === BASE_PATH) return '/'
  return pathname.startsWith(`${BASE_PATH}/`) ? pathname.slice(BASE_PATH.length) : pathname
}

/** The address of an API call: `/v1/me` → `/insights/api/v1/me`. */
export const apiUrl = (path: string): string => `${BASE_PATH}/api${path}`
