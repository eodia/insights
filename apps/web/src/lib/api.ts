/**
 * Le client HTTP du front. Même origine (les `/api/*` sont relayés vers l'API) : le cookie de
 * session part seul ; chaque écriture porte `X-Eodia-Csrf`.
 */
import type { ErrorCode, QueryResult } from '@eodia/contracts'
import { apiUrl, appPath, withBase } from './base-path'
import { $t } from './i18n'

export class ApiError extends Error {
  /** The error's mark in the server's log. */
  ref?: string
  /** The server's stack — sent outside production only. */
  serverStack?: string
  constructor(
    readonly status: number,
    readonly code: ErrorCode,
    message: string,
    readonly details?: unknown,
  ) {
    super(message)
    this.name = 'ApiError'
  }
}

// ── L'espace courant ─────────────────────────────────────────────────────────

const WORKSPACE_KEY = 'eodia-workspace'

/** The space this browser works in — sent with every call; the API checks it. */
export function storedWorkspace(): string | null {
  try {
    return localStorage.getItem(WORKSPACE_KEY)
  } catch {
    return null
  }
}

export function rememberWorkspace(id: string): void {
  try {
    localStorage.setItem(WORKSPACE_KEY, id)
  } catch {}
}

const workspaceHeader = (): Record<string, string> => {
  const id = typeof window === 'undefined' ? null : storedWorkspace()
  return id ? { 'x-eodia-workspace': id } : {}
}

/**
 * The print page opened by the renderer (a subscription's PDF or image) carries a render token
 * in its address: it reads that one dashboard as that one person, without a session.
 */
const renderHeader = (): Record<string, string> => {
  if (typeof window === 'undefined' || !appPath(window.location.pathname).startsWith('/print/'))
    return {}
  const token = new URLSearchParams(window.location.search).get('render')
  return token ? { authorization: `Bearer ${token}` } : {}
}

// ── Les exécutions, à quelques-unes à la fois ────────────────────────────────

/**
 * A browser opens 6 connections per origin over HTTP/1.1: a dashboard's dozen cards would take
 * them all, and a click elsewhere — a folder, a page — would wait behind the queries. Runs go a
 * few at a time; the rest of the app always finds a free connection.
 */
const MAX_RUNS = 4
let running = 0
const waiting: (() => void)[] = []

const isRun = (method: string, path: string) => method === 'POST' && /\/run(\?|$)/.test(path)

function runSlot(signal?: AbortSignal | null): Promise<() => void> {
  const release = () => {
    running--
    waiting.shift()?.()
  }
  if (running < MAX_RUNS) {
    running++
    return Promise.resolve(release)
  }
  return new Promise((resolve, reject) => {
    const start = () => {
      signal?.removeEventListener('abort', drop)
      running++
      resolve(release)
    }
    // Abandoned while waiting its turn: it leaves the line and never reaches the server.
    const drop = () => {
      const at = waiting.indexOf(start)
      if (at >= 0) waiting.splice(at, 1)
      reject(signal?.reason ?? new DOMException('Aborted', 'AbortError'))
    }
    if (signal?.aborted) return drop()
    signal?.addEventListener('abort', drop, { once: true })
    waiting.push(start)
  })
}

async function request<T>(
  method: string,
  path: string,
  body?: unknown,
  init: RequestInit = {},
): Promise<T> {
  if (!isRun(method, path)) return send<T>(method, path, body, init)
  const release = await runSlot(init.signal)
  try {
    return await send<T>(method, path, body, init)
  } finally {
    release()
  }
}

async function send<T>(method: string, path: string, body: unknown, init: RequestInit): Promise<T> {
  const res = await fetch(apiUrl(path), {
    method,
    credentials: 'same-origin',
    headers: {
      ...(body === undefined ? {} : { 'content-type': 'application/json' }),
      ...(method === 'GET' ? {} : { 'x-eodia-csrf': '1' }),
      ...workspaceHeader(),
      ...renderHeader(),
    },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
    ...init,
  })
  if (!res.ok) {
    let payload: {
      error?: {
        code?: ErrorCode
        message?: string
        details?: unknown
        ref?: string
        stack?: string
      }
    } = {}
    try {
      payload = await res.json()
    } catch {}
    const err = new ApiError(
      res.status,
      payload.error?.code ?? 'INTERNAL',
      payload.error?.message ?? $t('Erreur {status}', { status: res.status }),
      payload.error?.details,
    )
    if (payload.error?.ref) err.ref = payload.error.ref
    if (payload.error?.stack) err.serverStack = payload.error.stack
    // What was opened lives in another space of the person's: go there, and open it again.
    const elsewhere = (err.details as { workspace?: { id?: string } } | undefined)?.workspace?.id
    if (
      err.code === 'OTHER_WORKSPACE' &&
      elsewhere &&
      typeof window !== 'undefined' &&
      elsewhere !== storedWorkspace()
    ) {
      rememberWorkspace(elsewhere)
      await fetch(apiUrl(`/v1/workspaces/${elsewhere}/switch`), {
        method: 'POST',
        headers: { 'x-eodia-csrf': '1' },
      }).catch(() => undefined)
      window.location.reload()
      return new Promise<T>(() => undefined)
    }
    if (
      res.status === 401 &&
      typeof window !== 'undefined' &&
      !path.startsWith('/auth') &&
      !path.startsWith('/public')
    ) {
      const here = appPath(window.location.pathname)
      const back = here + window.location.search
      if (!here.startsWith('/login'))
        window.location.href = withBase(`/login?return=${encodeURIComponent(back)}`)
    }
    throw err
  }
  const type = res.headers.get('content-type') ?? ''
  return (type.includes('application/json') ? res.json() : res.text()) as Promise<T>
}

export const api = {
  get: <T>(path: string, init?: RequestInit) => request<T>('GET', path, undefined, init),
  post: <T>(path: string, body: unknown = {}, init?: RequestInit) =>
    request<T>('POST', path, body, init),
  put: <T>(path: string, body: unknown = {}) => request<T>('PUT', path, body),
  patch: <T>(path: string, body: unknown = {}) => request<T>('PATCH', path, body),
  delete: <T>(path: string) => request<T>('DELETE', path),
}

/** A result as the API sends it: with the SQL run and the looks of its values. */
export interface RunResult extends QueryResult {
  readonly sql: string
  readonly looks?: Record<
    string,
    {
      value: string
      label?: string | null
      color?: string | null
      icon?: string | null
      image_url?: string | null
    }[]
  >
}

/** Downloads a POSTed export (CSV, JSON, XLSX). */
export async function download(path: string, body: unknown): Promise<void> {
  const res = await fetch(apiUrl(path), {
    method: 'POST',
    headers: { 'content-type': 'application/json', 'x-eodia-csrf': '1', ...workspaceHeader() },
    body: JSON.stringify(body),
  })
  if (!res.ok) {
    const payload = await res.json().catch(() => ({}))
    throw new ApiError(
      res.status,
      payload.error?.code ?? 'INTERNAL',
      payload.error?.message ?? $t('Export impossible.'),
    )
  }
  const blob = await res.blob()
  const name = /filename\*=UTF-8''([^;]+)/.exec(res.headers.get('content-disposition') ?? '')?.[1]
  const a = document.createElement('a')
  a.href = URL.createObjectURL(blob)
  a.download = name ? decodeURIComponent(name) : 'export'
  a.click()
  URL.revokeObjectURL(a.href)
}

/** Reads a server-sent event stream from a POST (the copilot). */
export async function* postStream(
  path: string,
  body: unknown,
  signal?: AbortSignal,
): AsyncGenerator<{ event: string; data: unknown }> {
  const res = await fetch(apiUrl(path), {
    method: 'POST',
    headers: { 'content-type': 'application/json', 'x-eodia-csrf': '1', ...workspaceHeader() },
    body: JSON.stringify(body),
    ...(signal ? { signal } : {}),
  })
  if (!res.ok || !res.body) {
    const payload = await res.json().catch(() => ({}))
    throw new ApiError(
      res.status,
      payload.error?.code ?? 'INTERNAL',
      payload.error?.message ?? $t('Erreur du copilot.'),
    )
  }
  const reader = res.body.getReader()
  const decoder = new TextDecoder()
  let buffer = ''
  for (;;) {
    const { value, done } = await reader.read()
    if (done) break
    buffer += decoder.decode(value, { stream: true })
    let sep = buffer.indexOf('\n\n')
    while (sep >= 0) {
      const chunk = buffer.slice(0, sep)
      buffer = buffer.slice(sep + 2)
      sep = buffer.indexOf('\n\n')
      let event = 'message'
      const data: string[] = []
      for (const line of chunk.split('\n')) {
        if (line.startsWith('event:')) event = line.slice(6).trim()
        else if (line.startsWith('data:')) data.push(line.slice(5).trimStart())
      }
      if (data.length) {
        try {
          yield { event, data: JSON.parse(data.join('\n')) }
        } catch {
          yield { event, data: data.join('\n') }
        }
      }
    }
  }
}
