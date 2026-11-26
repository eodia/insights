'use client'

import { useQuery } from '@tanstack/react-query'
import { Loader2 } from 'lucide-react'
import { use, useState } from 'react'
import { Brand } from '@/components/app/brand'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { ApiError, api } from '@/lib/api'
import { withBase } from '@/lib/base-path'
import { $t } from '@/lib/i18n'

export default function ResetPasswordPage({ params }: { params: Promise<{ token: string }> }) {
  const { token } = use(params)
  const { data, error } = useQuery({
    queryKey: ['password-reset', token],
    queryFn: () => api.get<{ email: string; name: string | null }>(`/auth/password-reset/${token}`),
    retry: false,
  })
  const [password, setPassword] = useState('')
  const [confirm, setConfirm] = useState('')
  const [busy, setBusy] = useState(false)
  const [failure, setFailure] = useState<string | null>(null)
  return (
    <div className="flex min-h-screen items-center justify-center p-6">
      <div className="w-full max-w-[400px] space-y-6">
        <Brand />
        {error ? (
          <p className="text-sm text-destructive">{(error as Error).message}</p>
        ) : !data ? (
          <Loader2 className="size-5 animate-spin text-muted-foreground" />
        ) : (
          <form
            className="space-y-4"
            onSubmit={async (e) => {
              e.preventDefault()
              if (password !== confirm) {
                setFailure($t('Les deux mots de passe ne correspondent pas.'))
                return
              }
              setBusy(true)
              setFailure(null)
              try {
                await api.post(`/auth/password-reset/${token}`, { password })
                window.location.href = withBase('/')
              } catch (err) {
                setFailure(err instanceof ApiError ? err.message : String(err))
                setBusy(false)
              }
            }}
          >
            <div>
              <h1 className="text-xl font-semibold">{$t('Choisir un nouveau mot de passe')}</h1>
              <p className="text-sm text-muted-foreground">{data.email}</p>
            </div>
            <div className="space-y-1.5">
              <Label htmlFor="p">{$t('Nouveau mot de passe (8 caractères au moins)')}</Label>
              <Input
                id="p"
                type="password"
                autoComplete="new-password"
                minLength={8}
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                required
              />
            </div>
            <div className="space-y-1.5">
              <Label htmlFor="c">{$t('Confirmer le mot de passe')}</Label>
              <Input
                id="c"
                type="password"
                autoComplete="new-password"
                minLength={8}
                value={confirm}
                onChange={(e) => setConfirm(e.target.value)}
                required
              />
            </div>
            {failure ? <p className="text-sm text-destructive">{failure}</p> : null}
            <Button type="submit" className="w-full" disabled={busy}>
              {busy ? <Loader2 className="animate-spin" /> : null}
              {$t('Enregistrer et se connecter')}
            </Button>
            <p className="text-xs text-muted-foreground">
              {$t('Vos autres sessions seront fermées.')}
            </p>
          </form>
        )}
      </div>
    </div>
  )
}
