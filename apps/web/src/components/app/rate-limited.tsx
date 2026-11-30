'use client'

import { Hourglass, RefreshCw } from 'lucide-react'
import { useEffect, useId, useRef, useState } from 'react'
import { Button } from '@/components/ui/button'
import { $t } from '@/lib/i18n'
import { cn } from '@/lib/utils'

/** The provider over its rate limit: how long it asks to wait, and which attempt this is. */
export interface RateLimit {
  seconds: number
  attempt: number
}

/** Attempts made on their own; past them, only the button tries again. */
export const AUTO_RETRIES = 5

/** The `error` event of a turn stopped by the provider's rate limit, as a wait — or null. */
export function rateLimitOf(d: Record<string, unknown>, attempt: number): RateLimit | null {
  if (d.code !== 'rate_limited') return null
  const seconds = Number(d.retry_after)
  return { seconds: Number.isFinite(seconds) && seconds > 0 ? Math.ceil(seconds) : 20, attempt }
}

/**
 * The wait, shown rather than an error: what happens, a ring emptying until the next attempt —
 * made on its own —, and a button not to wait.
 */
export function RateLimited({
  wait,
  onRetry,
  className,
}: {
  wait: RateLimit
  onRetry: () => void
  className?: string
}) {
  const auto = wait.attempt <= AUTO_RETRIES
  const [left, setLeft] = useState(wait.seconds)
  const retry = useRef(onRetry)
  retry.current = onRetry
  const gradient = useId()

  useEffect(() => {
    setLeft(wait.seconds)
    if (!auto) return
    const end = Date.now() + wait.seconds * 1000
    let fired = false
    const tick = setInterval(() => {
      const rest = Math.max(0, (end - Date.now()) / 1000)
      setLeft(rest)
      if (rest <= 0 && !fired) {
        fired = true
        clearInterval(tick)
        retry.current()
      }
    }, 100)
    return () => clearInterval(tick)
  }, [wait.seconds, auto])

  const r = 22
  const around = 2 * Math.PI * r
  const shown = Math.ceil(left)
  return (
    <div
      role="status"
      aria-live="polite"
      className={cn(
        'ai-rise relative overflow-hidden rounded-2xl border border-primary/20 bg-gradient-to-br from-primary/[0.06] via-cyan-400/[0.05] to-violet-500/[0.07] p-3.5',
        className,
      )}
    >
      <div className="flex items-center gap-3.5">
        <div className="relative size-14 shrink-0">
          <svg viewBox="0 0 52 52" className="size-14 -rotate-90" aria-hidden>
            <defs>
              <linearGradient id={gradient} x1="0" y1="0" x2="1" y2="1">
                <stop offset="0%" stopColor="var(--primary)" />
                <stop offset="55%" stopColor="#22d3ee" />
                <stop offset="100%" stopColor="#8b5cf6" />
              </linearGradient>
            </defs>
            <circle cx="26" cy="26" r={r} fill="none" strokeWidth="4" className="stroke-muted" />
            <circle
              cx="26"
              cy="26"
              r={r}
              fill="none"
              strokeWidth="4"
              strokeLinecap="round"
              stroke={`url(#${gradient})`}
              strokeDasharray={around}
              strokeDashoffset={auto ? around * (1 - left / wait.seconds) : around}
              className="transition-[stroke-dashoffset] duration-100 ease-linear"
            />
          </svg>
          <div className="absolute inset-0 flex flex-col items-center justify-center">
            {auto ? (
              <span className="text-sm font-semibold tabular-nums">{shown}</span>
            ) : (
              <Hourglass className="size-5 animate-[ai-breathe_2.4s_ease-in-out_infinite] text-primary" />
            )}
          </div>
        </div>
        <div className="min-w-0 flex-1 space-y-0.5">
          <p className="flex items-center gap-1.5 text-sm font-medium">
            <Hourglass className="size-3.5 animate-[ai-breathe_2.4s_ease-in-out_infinite] text-primary" />
            {$t("Le fournisseur d'IA reprend son souffle")}
          </p>
          <p className="text-[13px] leading-snug text-muted-foreground">
            {$t(
              'Trop de demandes en peu de temps : il demande de patienter un instant. Rien n’est perdu, la réponse reprendra là où elle s’est arrêtée.',
            )}
          </p>
          <p className="text-xs text-muted-foreground">
            {auto ? (
              <span className="ai-shimmer">
                {$t('Nouvelle tentative dans {n} s · essai {attempt} sur {max}', {
                  n: shown,
                  attempt: wait.attempt,
                  max: AUTO_RETRIES,
                })}
              </span>
            ) : (
              $t('Toujours saturé après {max} essais : réessayez dans un moment.', {
                max: AUTO_RETRIES,
              })
            )}
          </p>
        </div>
        <Button size="sm" variant="outline" onClick={() => retry.current()} className="shrink-0">
          <RefreshCw className="size-3.5" />
          {$t('Réessayer maintenant')}
        </Button>
      </div>
    </div>
  )
}
