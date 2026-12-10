'use client'

import { AdminOnly } from '@/components/app/admin/common'
import { MapsScreen } from '@/components/app/admin/maps'
import { $t } from '@/lib/i18n'
import { useCrumbs } from '@/lib/store'

export default function MapsAdminPage() {
  useCrumbs([
    { label: $t('Administration') },
    { label: $t('Personnaliser') },
    { label: $t('Découpages de cartes') },
  ])
  return (
    <AdminOnly>
      <MapsScreen />
    </AdminOnly>
  )
}
