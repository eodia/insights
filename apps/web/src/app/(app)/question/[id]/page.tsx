'use client'

import { Loader2 } from 'lucide-react'
import { use } from 'react'
import { QuestionEditor } from '@/components/app/question/editor'
import { useQuestion } from '@/lib/queries'
import { idOf, useSlug } from '@/lib/slug'

export default function QuestionPage({ params }: { params: Promise<{ id: string }> }) {
  const id = idOf(use(params).id)
  const { data: q, error } = useQuestion(id)
  useSlug('/question', id, q?.id === id ? q.name : undefined)
  if (error) return <p className="p-8 text-sm text-destructive">{(error as Error).message}</p>
  if (!q) return <Loader2 className="m-auto mt-20 size-5 animate-spin text-muted-foreground" />
  return (
    <QuestionEditor
      key={q.id}
      initial={{
        id: q.id,
        name: q.name,
        description: q.description,
        type: q.type,
        folder: q.folder,
        dashboard: q.dashboard,
        query: q.query,
        visualization: q.visualization,
        access: q.access,
      }}
    />
  )
}
