'use client'

import { Map as MapIcon, Palette } from 'lucide-react'
import { SectionTabs } from '@/components/app/admin/section-tabs'
import { $t } from '@/lib/i18n'

/** The look of the space: its themes and its map divisions, one tab each. */
export default function CustomizeLayout({ children }: { children: React.ReactNode }) {
  return (
    <div className="flex h-full flex-col">
      <SectionTabs
        label={$t('Personnaliser')}
        tabs={[
          { href: '/admin/themes', icon: Palette, label: $t('Thèmes') },
          { href: '/admin/maps', icon: MapIcon, label: $t('Découpages de cartes') },
        ]}
      />
      <div className="min-h-0 flex-1 overflow-y-auto">{children}</div>
    </div>
  )
}
