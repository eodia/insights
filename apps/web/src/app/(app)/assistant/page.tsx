'use client'

import { Suspense } from 'react'
import { Assistant } from '@/components/app/assistant/assistant'

export default function AssistantPage() {
  return (
    <Suspense>
      <Assistant />
    </Suspense>
  )
}
