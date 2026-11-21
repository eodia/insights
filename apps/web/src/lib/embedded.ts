'use client'

import { useSyncExternalStore } from 'react'

/** Set by `/api/auth/host?embedded=1`: the session was opened by the host, to be shown inside it. */
const EMBEDDED_COOKIE = 'insights_embedded'

/** The host's origin (`HOST_PUBLIC_URL` at build time): the only parent spoken to, and listened to. */
export const HOST_ORIGIN = process.env.NEXT_PUBLIC_HOST_ORIGIN ?? ''

function embedded(): boolean {
  try {
    // In a tab of its own (a link opened elsewhere), the interface keeps its whole chrome.
    return (
      window.self !== window.top && document.cookie.split('; ').includes(`${EMBEDDED_COOKIE}=1`)
    )
  } catch {
    // A parent of another origin cannot be read: framed, then.
    return document.cookie.split('; ').includes(`${EMBEDDED_COOKIE}=1`)
  }
}

const never = () => () => {}

/**
 * Whether the interface is shown inside the host application: without its own sidebar and
 * header, the host navigating around it. False on the server, then settled at the first render in the browser.
 */
export function useEmbedded(): boolean {
  return useSyncExternalStore(never, embedded, () => false)
}

/** A message for the host, which frames the interface. */
export function tellHost(message: Record<string, unknown>): void {
  window.parent.postMessage({ source: 'insights', ...message }, HOST_ORIGIN || '*')
}

/** A message the host sent: from the host itself when its origin is known, and in its shape. */
export function fromHost(
  event: MessageEvent,
): { type: string; path?: unknown; theme?: unknown; open?: unknown } | null {
  if (event.source !== window.parent) return null
  if (HOST_ORIGIN && event.origin !== HOST_ORIGIN) return null
  const data = event.data as { source?: unknown; type?: unknown } | null
  if (!data || typeof data !== 'object' || data.source !== 'host' || typeof data.type !== 'string')
    return null
  return data as { type: string; path?: unknown; theme?: unknown; open?: unknown }
}
