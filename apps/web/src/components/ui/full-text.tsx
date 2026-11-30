'use client'

import { useRef, useState } from 'react'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'

/** A text cut to its row (`truncate`): hovered, it shows whole — only when it is cut. */
export function FullText({
  text,
  className,
  side = 'right',
}: {
  text: string
  className?: string
  side?: 'top' | 'right' | 'bottom' | 'left'
}) {
  const [open, setOpen] = useState(false)
  const ref = useRef<HTMLSpanElement>(null)
  return (
    <Tooltip
      open={open}
      onOpenChange={(o) => {
        const el = ref.current
        setOpen(o && !!el && el.scrollWidth > el.clientWidth)
      }}
    >
      <TooltipTrigger asChild>
        <span ref={ref} className={className}>
          {text}
        </span>
      </TooltipTrigger>
      <TooltipContent side={side} align="start" className="max-w-md break-words whitespace-normal">
        {text}
      </TooltipContent>
    </Tooltip>
  )
}
