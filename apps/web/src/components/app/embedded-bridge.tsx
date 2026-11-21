'use client'

import { usePathname, useSearchParams } from 'next/navigation'
import { Suspense, useEffect } from 'react'
import { setTheme } from '@/components/app/sidebar'
import { fromHost, tellHost } from '@/lib/embedded'
import { useMe } from '@/lib/queries'
import { useRouter } from '@/lib/router'
import { useUi } from '@/lib/store'

function Bridge() {
  const path = usePathname()
  const search = useSearchParams().toString()
  const router = useRouter()
  const copilot = useUi((s) => s.copilot)
  const { data: me } = useMe()
  const ai = me?.ai_enabled === true

  // The copilot, open or not, and whether there is one: the host's switch stands for the header's.
  useEffect(() => {
    tellHost({ type: 'copilot', open: copilot, available: ai })
  }, [copilot, ai])

  // Ctrl + J inside the frame, as in the header it replaces.
  useEffect(() => {
    if (!ai) return
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'j') {
        e.preventDefault()
        const ui = useUi.getState()
        if (ui.copilot) ui.closeCopilot()
        else ui.openCopilot()
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [ai])

  // Where the reader is: the host keeps its address and its navigation in step.
  useEffect(() => {
    tellHost({ type: 'location', path: search ? `${path}?${search}` : path })
  }, [path, search])

  // What the host asks for: a page of the interface (one of its own paths), its theme, or the
  // copilot opened or closed.
  useEffect(() => {
    const listen = (event: MessageEvent) => {
      const message = fromHost(event)
      if (!message) return
      if (
        message.type === 'navigate' &&
        typeof message.path === 'string' &&
        message.path.startsWith('/') &&
        !message.path.startsWith('//')
      ) {
        router.push(message.path)
      } else if (
        message.type === 'theme' &&
        (message.theme === 'dark' || message.theme === 'light')
      ) {
        setTheme(message.theme === 'dark')
      } else if (message.type === 'copilot' && typeof message.open === 'boolean') {
        const ui = useUi.getState()
        if (message.open && !ui.copilot) ui.openCopilot()
        else if (!message.open && ui.copilot) ui.closeCopilot()
      }
    }
    window.addEventListener('message', listen)
    return () => window.removeEventListener('message', listen)
  }, [router])

  return null
}

/**
 * The interface shown inside the host application speaks with it (`postMessage`): its address, its theme,
 * its copilot.
 */
export function EmbeddedBridge() {
  return (
    <Suspense fallback={null}>
      <Bridge />
    </Suspense>
  )
}
