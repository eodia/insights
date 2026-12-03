'use client'

import type { DashboardStatus, DashboardStatusValue } from '@eodia/contracts'
import { BadgeCheck, CircleDashed, type LucideIcon, Minus, PencilLine } from 'lucide-react'
import { Hint } from '@/components/ui/tooltip'
import { formatAgo, formatDay } from '@/lib/format'
import { $t } from '@/lib/i18n'
import { cn } from '@/lib/utils'

const STATUSES: Record<
  DashboardStatusValue,
  { label: () => string; hint: () => string; icon: LucideIcon; tone: string; dot: string }
> = {
  draft: {
    label: () => $t('Brouillon'),
    hint: () => $t('En construction, à ne pas encore diffuser'),
    icon: PencilLine,
    tone: 'bg-zinc-500/10 text-zinc-600 ring-zinc-500/20 dark:text-zinc-300',
    dot: 'bg-zinc-400',
  },
  in_progress: {
    label: () => $t('En cours'),
    hint: () => $t('Utilisable, encore en relecture'),
    icon: CircleDashed,
    tone: 'bg-amber-500/10 text-amber-700 ring-amber-500/25 dark:text-amber-300',
    dot: 'bg-amber-500',
  },
  validated: {
    label: () => $t('Validé'),
    hint: () => $t('Les chiffres font foi : signé de votre nom'),
    icon: BadgeCheck,
    tone: 'bg-emerald-500/10 text-emerald-700 ring-emerald-500/25 dark:text-emerald-300',
    dot: 'bg-emerald-500',
  },
}

const firstName = (name: string) => name.trim().split(/\s+/)[0] ?? name

/** Beside a dashboard's name: where it stands, and — validated — who signed it. */
export function StatusBadge({
  status,
  compact = false,
  className,
}: {
  status: DashboardStatus | null | undefined
  /** In a list: smaller, without the time. */
  compact?: boolean
  className?: string
}) {
  if (!status) return null
  const s = STATUSES[status.value]
  const Icon = s.icon
  const by = status.by?.name
  const label =
    status.value === 'validated' && by
      ? $t('Validé par {name}', { name: firstName(by) })
      : s.label()
  const detail = by
    ? status.at
      ? $t('{status} par {name}, le {day}', {
          status: s.label(),
          name: by,
          day: formatDay(status.at),
        })
      : $t('{status} par {name}', { status: s.label(), name: by })
    : null
  return (
    <Hint label={detail}>
      <span
        className={cn(
          'inline-flex shrink-0 items-center gap-1 rounded-full font-medium whitespace-nowrap ring-1 ring-inset',
          compact ? 'h-5 px-1.5 text-[11px] [&>svg]:size-3' : 'h-6 px-2 text-xs [&>svg]:size-3.5',
          s.tone,
          className,
        )}
      >
        <Icon />
        {label}
        {!compact && status.at && status.value !== 'validated' ? (
          <span className="font-normal opacity-70">· {formatAgo(status.at)}</span>
        ) : null}
      </span>
    </Hint>
  )
}

/** The status chosen in a dashboard's settings: none, draft, in progress, validated. */
export function StatusPicker({
  value,
  onChange,
}: {
  value: DashboardStatusValue | null
  onChange: (v: DashboardStatusValue | null) => void
}) {
  const options: {
    value: DashboardStatusValue | null
    label: string
    hint: string
    icon: LucideIcon
    dot: string
  }[] = [
    {
      value: null,
      label: $t('Aucun'),
      hint: $t('Pas de statut affiché'),
      icon: Minus,
      dot: 'bg-transparent ring-1 ring-border',
    },
    ...(Object.keys(STATUSES) as DashboardStatusValue[]).map((k) => ({
      value: k,
      label: STATUSES[k].label(),
      hint: STATUSES[k].hint(),
      icon: STATUSES[k].icon,
      dot: STATUSES[k].dot,
    })),
  ]
  return (
    <div className="grid grid-cols-2 gap-2" role="radiogroup" aria-label={$t('Statut')}>
      {options.map((o) => {
        const Icon = o.icon
        const on = value === o.value
        return (
          <button
            key={o.value ?? 'none'}
            type="button"
            role="radio"
            aria-checked={on}
            onClick={() => onChange(o.value)}
            className={cn(
              'flex items-start gap-2.5 rounded-xl p-2.5 text-left ring-1 transition-colors',
              on ? 'bg-primary/8 ring-2 ring-primary' : 'ring-border hover:bg-muted/60',
            )}
          >
            <span className="relative mt-0.5 flex size-7 shrink-0 items-center justify-center rounded-lg bg-muted">
              <Icon className="size-4 text-muted-foreground" />
              <span className={cn('absolute -top-0.5 -right-0.5 size-2.5 rounded-full', o.dot)} />
            </span>
            <span className="min-w-0">
              <span className="block text-[13px] font-medium">{o.label}</span>
              <span className="block text-[11.5px] leading-snug text-muted-foreground">
                {o.hint}
              </span>
            </span>
          </button>
        )
      })}
    </div>
  )
}
