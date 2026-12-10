'use client'

import { AiScreen } from '@/components/app/admin/ai'
import { AdminOnly } from '@/components/app/admin/common'
import { $t } from '@/lib/i18n'
import { useCrumbs } from '@/lib/store'

export default function AiAdminPage() {
  useCrumbs([{ label: $t('Administration') }, { label: $t('IA de l’équipe') }])
  return (
    <AdminOnly>
      <AiScreen />
    </AdminOnly>
  )
}
