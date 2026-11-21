import { existsSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { parseEnv } from 'node:util'
import type { NextConfig } from 'next'

// The repository's `.env` (then `.env.local`), as the API reads it: one file to fill in.
// Next only reads the `.env` files of apps/web itself; the real environment always wins.
for (const name of ['.env', '.env.local']) {
  const path = join(process.cwd(), '..', '..', name)
  if (!existsSync(path)) continue
  for (const [key, value] of Object.entries(parseEnv(readFileSync(path, 'utf8')))) {
    if (process.env[key] === undefined) process.env[key] = value
  }
}

/**
 * Le front ne parle qu'HTTP : `/api/*` est relayé vers le serveur (`apps/server`, même origine
 * pour les cookies). Il ne dépend jamais du serveur — aucune action serveur n'ouvre de connexion
 * aux données.
 */
const API = process.env.API_URL ?? 'http://localhost:4200'
/** The MCP server (`/mcp` of the same server): relayed too, so the address shown in « API et MCP » answers even without a proxy in front. */
const MCP = process.env.MCP_URL ?? API

/**
 * Le chemin sous lequel l'interface est servie (`INSIGHTS_BASE_PATH`, ex. `/insights`), lu à la
 * construction : Next en préfixe ses pages, ses fichiers et ses relais (`/insights/api/*`).
 */
const BASE_PATH = (() => {
  const raw = (process.env.INSIGHTS_BASE_PATH ?? '').trim().replace(/\/+$/, '')
  if (!raw) return ''
  return raw.startsWith('/') ? raw : `/${raw}`
})()

/** The host application's address, when the interface is shown inside it: the only other page allowed to frame it. */
const HOST_ORIGIN = (() => {
  const raw = process.env.HOST_PUBLIC_URL?.trim()
  if (!raw) return ''
  try {
    return new URL(raw).origin
  } catch {
    return ''
  }
})()

/**
 * Where Next writes its build (`INSIGHTS_DIST_DIR`, `.next` by default): a second interface
 * started from this same folder — a host application's development launch, beside insights' own — needs
 * its own, Next refusing two development servers on one.
 */
const DIST_DIR = process.env.INSIGHTS_DIST_DIR?.trim()

/**
 * The Docker image's build (`INSIGHTS_STANDALONE=1`): a self-contained server (`server.js`) with
 * only the modules it uses, traced from the repository's root so that `@eodia/contracts` is in.
 */
const STANDALONE = process.env.INSIGHTS_STANDALONE === '1'

const config: NextConfig = {
  ...(BASE_PATH ? { basePath: BASE_PATH } : {}),
  ...(DIST_DIR ? { distDir: DIST_DIR } : {}),
  ...(STANDALONE
    ? { output: 'standalone' as const, outputFileTracingRoot: join(process.cwd(), '..', '..') }
    : {}),
  env: { NEXT_PUBLIC_BASE_PATH: BASE_PATH, NEXT_PUBLIC_HOST_ORIGIN: HOST_ORIGIN },
  transpilePackages: ['@eodia/contracts'],
  devIndicators: { position: 'bottom-right' },
  // In development, the renderer (Gotenberg, in Docker) opens the print page by this name.
  allowedDevOrigins: ['host.docker.internal'],
  // The relay buffers each request body: the copilot's attachments (20 MB, base64) must fit whole.
  experimental: { proxyClientMaxBodySize: '30mb' },
  async rewrites() {
    return [
      { source: '/api/:path*', destination: `${API}/api/:path*` },
      { source: '/mcp', destination: `${MCP}/mcp` },
      { source: '/mcp/', destination: `${MCP}/mcp` },
    ]
  },
  // A shared item may be framed only with `?embed=1` (the page checks the link allows it). With a
  // host application, the rest of the interface may be framed by it alone (`HOST_PUBLIC_URL`) — the
  // shared items and the signed embedding (`/embed`) keep their own rules.
  async headers() {
    const shared = ['/q/:token', '/d/:token'].map((source) => ({
      source,
      missing: [{ type: 'query' as const, key: 'embed', value: '1' }],
      headers: [{ key: 'Content-Security-Policy', value: "frame-ancestors 'none'" }],
    }))
    if (!HOST_ORIGIN) return shared
    const inHost = [
      { key: 'Content-Security-Policy', value: `frame-ancestors 'self' ${HOST_ORIGIN}` },
    ]
    return [
      { source: '/', headers: inHost },
      { source: '/:path((?!q/|d/|embed(?:/|$)|api/|mcp).+)', headers: inHost },
      ...shared,
    ]
  },
}

export default config
