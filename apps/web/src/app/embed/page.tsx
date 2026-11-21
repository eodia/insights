'use client'

import { useQuery } from '@tanstack/react-query'
import { Loader2 } from 'lucide-react'
import { useSearchParams } from 'next/navigation'
import { Suspense } from 'react'
import { PublicView, type SharedContent } from '@/components/app/public-view'
import { api, type RunResult } from '@/lib/api'

/** Signed embedding: `/embed?token=<JWT HS256 signed by the host application>`. */
function Embedded() {
  const token = useSearchParams().get('token') ?? ''
  const { data, error } = useQuery({
    queryKey: ['embed', token],
    queryFn: () => api.get<SharedContent>(`/public/embed?token=${encodeURIComponent(token)}`),
    retry: false,
  })
  if (error)
    return (
      <p className="p-10 text-center text-sm text-muted-foreground">{(error as Error).message}</p>
    )
  if (!data) return <Loader2 className="m-auto mt-24 size-5 animate-spin text-muted-foreground" />
  return (
    <PublicView
      content={data}
      embed
      runner={(card, values, { signal, stale }) =>
        api.post<RunResult>(
          '/public/embed/run',
          { token, card: card.id, values, ...(stale ? { stale } : {}) },
          signal ? { signal } : undefined,
        )
      }
      runQuestion={() => api.post<RunResult>('/public/embed/run', { token })}
    />
  )
}

export default function EmbedPage() {
  return (
    <Suspense>
      <Embedded />
    </Suspense>
  )
}
