'use client'

import {
  Check,
  Copy,
  Lock,
  type LucideIcon,
  RotateCw,
  ServerCrash,
  TimerOff,
  TriangleAlert,
  Unplug,
} from 'lucide-react'
import { useState } from 'react'
import { toast } from 'sonner'
import { ApiError } from '@/lib/api'
import { $t } from '@/lib/i18n'
import { cn } from '@/lib/utils'

interface Look {
  readonly icon: LucideIcon
  readonly title: string
  /** A refusal or a wait is no fault: amber, not red. */
  readonly tone: 'warn' | 'fault'
}

function lookOf(code: string | undefined): Look {
  switch (code) {
    case 'DATA_ACCESS_DENIED':
    case 'FORBIDDEN':
      return { icon: Lock, title: $t('Accès aux données refusé'), tone: 'warn' }
    case 'QUERY_TIMEOUT':
      return { icon: TimerOff, title: $t('Requête trop longue'), tone: 'warn' }
    case 'ENGINE_UNAVAILABLE':
    case 'CONNECTION_FAILED':
      return { icon: Unplug, title: $t('Source de données injoignable'), tone: 'fault' }
    case 'QUERY_FAILED':
    case 'INVALID_INPUT':
      return { icon: TriangleAlert, title: $t('La requête a échoué'), tone: 'fault' }
    default:
      return { icon: ServerCrash, title: $t('Erreur inattendue'), tone: 'fault' }
  }
}

/** The message without the title it repeats (« Accès aux données refusé : table… » → « Table… »). */
function restOf(message: string, title: string): string {
  if (!message.toLowerCase().startsWith(title.toLowerCase())) return message
  const rest = message.slice(title.length).replace(/^[\s.:—-]+/, '')
  return rest ? rest.charAt(0).toUpperCase() + rest.slice(1) : ''
}

/** All one needs to find an error again: sent as is to whoever looks into it. */
export function errorReport(
  error: unknown,
  context: Readonly<Record<string, string | undefined>> = {},
): string {
  const err = error instanceof Error ? error : new Error(String(error))
  const api = err instanceof ApiError ? err : null
  const fields: [string, string | undefined][] = [
    ['code', api ? `${api.code} (HTTP ${api.status})` : err.name],
    ['ref', api?.ref],
    ['time', new Date().toISOString()],
    ['url', typeof window === 'undefined' ? undefined : window.location.href],
    ...Object.entries(context),
    ['userAgent', typeof navigator === 'undefined' ? undefined : navigator.userAgent],
  ]
  return [
    err.message,
    '',
    ...fields.filter(([, v]) => v).map(([k, v]) => `${k}: ${v}`),
    ...(api?.serverStack ? ['', 'server stack:', api.serverStack] : []),
    ...(err.stack ? ['', 'client stack:', err.stack] : []),
  ].join('\n')
}

/**
 * An error where a chart would be: a pictogram of its kind, what happened in a few words, and
 * its detail to copy — to send to whoever looks into it. A small card keeps the pictogram and
 * the buttons.
 */
export function ErrorState({
  error,
  context,
  onRetry,
  className,
}: {
  error: unknown
  context?: Readonly<Record<string, string | undefined>>
  onRetry?: () => void
  className?: string
}) {
  const code = error instanceof ApiError ? error.code : undefined
  const look = lookOf(code)
  const message = error instanceof Error ? error.message : String(error)
  const rest = restOf(message, look.title)
  const [copied, setCopied] = useState(false)
  const Icon = look.icon
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(errorReport(error, context))
      setCopied(true)
      setTimeout(() => setCopied(false), 1600)
    } catch {
      toast.error($t('Copie impossible : sélectionnez le texte à la main.'))
    }
  }
  return (
    <div
      role="alert"
      className={cn(
        'flex size-full min-h-0 items-center justify-center overflow-hidden [container-type:size]',
        className,
      )}
    >
      <div className="flex max-w-xs flex-col items-center gap-2 px-3 text-center">
        <div
          className={cn(
            'relative grid size-11 shrink-0 place-items-center rounded-full [@container(max-height:120px)]:size-8',
            look.tone === 'warn'
              ? 'bg-amber-500/10 text-amber-600 dark:text-amber-400'
              : 'bg-destructive/10 text-destructive',
          )}
        >
          <span
            className={cn(
              'absolute inset-1 rounded-full',
              look.tone === 'warn' ? 'bg-amber-500/15' : 'bg-destructive/15',
            )}
          />
          <Icon
            className="relative size-5 [@container(max-height:120px)]:size-4"
            strokeWidth={2.2}
          />
        </div>
        <div className="space-y-0.5">
          <p className="text-sm font-medium text-foreground" title={message}>
            {look.title}
          </p>
          {rest ? (
            <p
              className="line-clamp-2 text-xs text-muted-foreground [@container(max-height:150px)]:hidden"
              title={message}
            >
              {rest}
            </p>
          ) : null}
        </div>
        <div className="card-still flex items-center gap-1 [@container(max-height:90px)]:hidden">
          {onRetry ? (
            <button
              type="button"
              onClick={onRetry}
              className="inline-flex items-center gap-1 rounded-md px-2 py-1 text-xs text-muted-foreground hover:bg-accent hover:text-foreground"
            >
              <RotateCw className="size-3" /> {$t('Réessayer')}
            </button>
          ) : null}
          <button
            type="button"
            onClick={() => void copy()}
            className="inline-flex items-center gap-1 rounded-md px-2 py-1 text-xs text-muted-foreground hover:bg-accent hover:text-foreground"
            title={$t('À joindre quand vous signalez le problème.')}
          >
            {copied ? <Check className="size-3 text-emerald-600" /> : <Copy className="size-3" />}{' '}
            {copied ? $t('Copié') : $t('Copier le détail')}
          </button>
        </div>
      </div>
    </div>
  )
}
