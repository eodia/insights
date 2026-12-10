'use client'

import { History, ScrollText } from 'lucide-react'
import Link from 'next/link'
import { usePathname } from 'next/navigation'
import { $t } from '@/lib/i18n'
import { useMe } from '@/lib/queries'
import { barePath } from '@/lib/slug'
import { cn } from '@/lib/utils'

export interface SectionTab {
  readonly href: string
  readonly icon: React.ComponentType<{ className?: string }>
  readonly label: string
}

/** The pages of one section of the administration, as a segmented control in a bar above them. */
export function SectionTabs({ label, tabs }: { label: string; tabs: readonly SectionTab[] }) {
  const path = barePath(usePathname())
  return (
    <div className="flex shrink-0 items-center border-b px-4 py-2.5">
      <nav aria-label={label} className="inline-flex h-10 gap-0.5 rounded-lg bg-muted p-0.5">
        {tabs.map(({ href, icon: Icon, label }) => {
          const active = path === href || path.startsWith(`${href}/`)
          return (
            <Link
              key={href}
              href={href}
              aria-current={active ? 'page' : undefined}
              className={cn(
                'flex items-center gap-2 rounded-md px-4 text-sm transition-all outline-none focus-visible:ring-2 focus-visible:ring-ring/50',
                active
                  ? 'bg-background font-semibold text-foreground shadow-sm ring-1 ring-primary/40'
                  : 'text-muted-foreground hover:bg-background/60 hover:text-foreground',
              )}
            >
              <Icon className={cn('size-4 shrink-0', active && 'text-primary')} />
              {label}
            </Link>
          )
        })}
      </nav>
    </div>
  )
}

/** Who did what: the audit log and the queries run — shown to whoever reads the log. */
export function AuditTabs() {
  const { data: me } = useMe()
  if (!me?.is_admin) return null
  return (
    <SectionTabs
      label={$t('Audit')}
      tabs={[
        { href: '/admin/audit', icon: ScrollText, label: $t("Journal d'audit") },
        { href: '/history', icon: History, label: $t('Historique') },
      ]}
    />
  )
}
