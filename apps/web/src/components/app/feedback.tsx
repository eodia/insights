'use client'

import { useQueryClient } from '@tanstack/react-query'
import { ThumbsDown, ThumbsUp } from 'lucide-react'
import { useEffect, useState } from 'react'
import { toast } from 'sonner'
import { Button } from '@/components/ui/button'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { Textarea } from '@/components/ui/textarea'
import { Hint } from '@/components/ui/tooltip'
import { api } from '@/lib/api'
import { $t } from '@/lib/i18n'
import { cn } from '@/lib/utils'

/** The opinion given on an answer, as the server keeps it. */
export interface Feedback {
  readonly rating: 1 | -1
  readonly comment?: string
}

/** For each answer of a list of turns, the rank of the question it follows (0 for the first). */
export function questionRanks(turns: readonly { role: string }[]): number[] {
  let users = -1
  return turns.map((t) => (t.role === 'user' ? ++users : users))
}

/**
 * 👍 / 👎 under an answer. A 👎 asks, if one wishes, what was wrong. The administrators read
 * both in Administration › IA, to improve the skills and the glossary.
 */
export function FeedbackButtons({
  conversation,
  turn,
  value,
  className,
}: {
  conversation: string | null
  /** The rank of the question the answer follows. */
  turn: number
  value?: Feedback | undefined
  className?: string
}) {
  const [given, setGiven] = useState<Feedback | undefined>(value)
  const qc = useQueryClient()
  const [open, setOpen] = useState(false)
  const [comment, setComment] = useState(value?.comment ?? '')
  useEffect(() => {
    setGiven(value)
    setComment(value?.comment ?? '')
  }, [value])
  if (!conversation || turn < 0) return null

  const send = async (rating: 1 | -1 | 0, words = '') => {
    const before = given
    setGiven(rating === 0 ? undefined : { rating, comment: words })
    try {
      await api.post(`/v1/copilot/conversations/${conversation}/feedback`, {
        turn,
        rating,
        comment: words,
      })
      void qc.invalidateQueries({ queryKey: ['admin', 'ai', 'feedback'] })
      if (rating !== 0) toast.success($t('Merci pour votre avis.'))
    } catch (err) {
      setGiven(before)
      toast.error(err instanceof Error ? err.message : String(err))
    }
  }

  const button = 'rounded-md p-1.5 text-muted-foreground hover:bg-accent hover:text-foreground'
  return (
    <span className={cn('inline-flex items-center gap-0.5', className)}>
      <Hint label={given?.rating === 1 ? $t('Retirer mon avis') : $t('Bonne réponse')}>
        <button
          type="button"
          onClick={() => void send(given?.rating === 1 ? 0 : 1)}
          className={cn(button, given?.rating === 1 && 'text-primary')}
          aria-label={$t('Bonne réponse')}
          aria-pressed={given?.rating === 1}
        >
          <ThumbsUp className={cn('size-3.5', given?.rating === 1 && 'fill-current')} />
        </button>
      </Hint>
      <Popover open={open} onOpenChange={setOpen}>
        <Hint label={$t('Réponse à améliorer')}>
          <PopoverTrigger asChild>
            <button
              type="button"
              className={cn(button, given?.rating === -1 && 'text-destructive')}
              aria-label={$t('Réponse à améliorer')}
              aria-pressed={given?.rating === -1}
            >
              <ThumbsDown className={cn('size-3.5', given?.rating === -1 && 'fill-current')} />
            </button>
          </PopoverTrigger>
        </Hint>
        <PopoverContent align="start" className="w-80 space-y-2 p-3">
          <p className="text-sm font-medium">{$t('Qu’est-ce qui n’allait pas ?')}</p>
          <Textarea
            value={comment}
            onChange={(e) => setComment(e.target.value)}
            maxLength={2000}
            rows={3}
            placeholder={$t('Mauvaise colonne, chiffre faux, réponse hors sujet… (facultatif)')}
            className="text-sm"
          />
          <p className="text-[11px] text-muted-foreground">
            {$t('La question et la réponse sont transmises aux administrateurs.')}
          </p>
          <div className="flex items-center gap-2">
            <Button
              size="sm"
              onClick={() => {
                setOpen(false)
                void send(-1, comment.trim())
              }}
            >
              {$t('Envoyer')}
            </Button>
            {given?.rating === -1 ? (
              <Button
                size="sm"
                variant="ghost"
                onClick={() => {
                  setOpen(false)
                  setComment('')
                  void send(0)
                }}
              >
                {$t('Retirer mon avis')}
              </Button>
            ) : null}
          </div>
        </PopoverContent>
      </Popover>
    </span>
  )
}
