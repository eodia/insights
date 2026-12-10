'use client'

import { Shield, Users, UsersRound } from 'lucide-react'
import { SectionTabs } from '@/components/app/admin/section-tabs'
import { $t } from '@/lib/i18n'
import { useMe } from '@/lib/queries'

/** Who reaches what: the people, their groups and the groups' rights, one tab each. */
export default function AccessLayout({ children }: { children: React.ReactNode }) {
  const { data: me } = useMe()
  const tabs = [
    // The people are the administrators' alone; the groups and rights, also whoever manages permissions.
    ...(me?.is_admin ? [{ href: '/admin/people', icon: Users, label: $t('Personnes') }] : []),
    { href: '/admin/groups', icon: UsersRound, label: $t('Groupes') },
    { href: '/admin/permissions', icon: Shield, label: $t('Permissions') },
  ]
  return (
    <div className="flex h-full flex-col">
      <SectionTabs label={$t('Accès')} tabs={tabs} />
      <div className="min-h-0 flex-1">{children}</div>
    </div>
  )
}
