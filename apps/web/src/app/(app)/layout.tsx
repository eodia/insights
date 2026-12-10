'use client'

import type { Dashboard, Folder } from '@eodia/contracts'
import { useQueryClient } from '@tanstack/react-query'
import { Loader2 } from 'lucide-react'
import { usePathname } from 'next/navigation'
import { useEffect, useState } from 'react'
import { CopilotPanel } from '@/components/app/copilot'
import { DemoBanner } from '@/components/app/demo-banner'
import { SaveDialog } from '@/components/app/dialogs'
import { DocumentIdentity } from '@/components/app/document-identity'
import { EmbeddedBridge } from '@/components/app/embedded-bridge'
import { NavigationProgress } from '@/components/app/navigation-progress'
import { Palette } from '@/components/app/palette'
import { Sidebar } from '@/components/app/sidebar'
import { Topbar } from '@/components/app/topbar'
import { WhatsNew } from '@/components/app/whats-new'
import { api, rememberWorkspace, storedWorkspace } from '@/lib/api'
import { useEmbedded } from '@/lib/embedded'
import { $t } from '@/lib/i18n'
import { keys, useMe } from '@/lib/queries'
import { useRouter } from '@/lib/router'
import { barePath } from '@/lib/slug'
import { useUi } from '@/lib/store'

export default function AppLayout({ children }: { children: React.ReactNode }) {
  const { data: me, isLoading, error } = useMe()
  const sidebar = useUi((s) => s.sidebar)
  const copilot = useUi((s) => s.copilot)
  const drawer = useUi((s) => s.drawer)
  const setDrawer = useUi((s) => s.setDrawer)
  const embedded = useEmbedded()
  const router = useRouter()
  const path = barePath(usePathname())
  const qc = useQueryClient()
  const [newFolder, setNewFolder] = useState(false)
  const [newDashboard, setNewDashboard] = useState(false)
  const currentFolder = path.startsWith('/browse/') ? path.split('/')[2] : undefined
  // The space the server settled on (the one asked for, or the one the person works in) is the
  // one this browser asks for from now on.
  useEffect(() => {
    if (me?.workspace && storedWorkspace() !== me.workspace.id) rememberWorkspace(me.workspace.id)
  }, [me?.workspace])
  // Somewhere else: the drawer has done its part.
  // biome-ignore lint/correctness/useExhaustiveDependencies: closed on each new page
  useEffect(() => setDrawer(false), [path, setDrawer])

  if (isLoading || (!me && !error)) {
    return (
      <div className="flex h-screen items-center justify-center text-muted-foreground">
        <Loader2 className="size-5 animate-spin" />
      </div>
    )
  }
  if (!me) return null

  return (
    <div className="flex h-screen overflow-hidden bg-background">
      <DocumentIdentity workspace={me.workspace} />
      {/* Inside the host application, its navigation stands for the sidebar and the header. */}
      {embedded ? (
        <EmbeddedBridge />
      ) : (
        <>
          <div className="hidden md:flex">
            <Sidebar rail={!sidebar} />
          </div>
          {drawer ? (
            <div className="fixed inset-0 z-50 md:hidden">
              <button
                type="button"
                aria-label={$t('Fermer le menu')}
                onClick={() => setDrawer(false)}
                className="absolute inset-0 bg-black/40 animate-in fade-in-0"
              />
              <div className="absolute inset-y-0 left-0 max-w-[85vw] shadow-2xl animate-in slide-in-from-left">
                <Sidebar />
              </div>
            </div>
          ) : null}
        </>
      )}
      <div className="flex min-w-0 flex-1 flex-col">
        <DemoBanner />
        {embedded ? null : (
          <Topbar
            onNewFolder={() => setNewFolder(true)}
            onNewDashboard={() => setNewDashboard(true)}
          />
        )}
        <div className="flex min-h-0 flex-1">
          <main className="min-w-0 flex-1 overflow-auto">{children}</main>
          {copilot ? <CopilotPanel /> : null}
        </div>
      </div>
      <Palette />
      <NavigationProgress />
      {embedded ? null : <WhatsNew />}
      <SaveDialog
        open={newFolder}
        onOpenChange={setNewFolder}
        title={$t('Nouveau dossier')}
        description={$t(
          'Rangez questions et tableaux de bord ; les droits du dossier s’appliquent à son contenu.',
        )}
        initial={{ folder: currentFolder ?? null }}
        submitLabel={$t('Créer')}
        onSubmit={async (v) => {
          const f = await api.post<Folder>('/v1/folders', {
            name: v.name,
            description: v.description || null,
            parent: v.folder,
          })
          await qc.invalidateQueries({ queryKey: keys.folders })
          await qc.invalidateQueries({ queryKey: ['folder-items'] })
          router.push(`/browse/${f.id}`)
        }}
      />
      <SaveDialog
        open={newDashboard}
        onOpenChange={setNewDashboard}
        title={$t('Nouveau tableau de bord')}
        initial={{ folder: currentFolder ?? null }}
        submitLabel={$t('Créer')}
        onSubmit={async (v) => {
          const d = await api.post<Dashboard>('/v1/dashboards', {
            name: v.name,
            description: v.description || null,
            folder: v.folder,
          })
          router.push(`/dashboard/${d.id}?edit=1`)
        }}
      />
    </div>
  )
}
