'use client'

import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import {
  BookA,
  Check,
  GraduationCap,
  MessageSquareText,
  Plus,
  ThumbsDown,
  ThumbsUp,
  Trash2,
  X,
} from 'lucide-react'
import { useEffect, useState } from 'react'
import { toast } from 'sonner'
import { dateTime, Empty, fail, Notice, PageHeader, Spinner } from '@/components/app/admin/common'
import { Prose } from '@/components/app/assistant/parts'
import { toolLabel } from '@/components/app/copilot'
import { ConfirmDialog } from '@/components/app/dialogs'
import { Button } from '@/components/ui/button'
import { Combobox } from '@/components/ui/combobox'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Segmented } from '@/components/ui/segmented'
import { Switch } from '@/components/ui/switch'
import { Textarea } from '@/components/ui/textarea'
import { api } from '@/lib/api'
import { $t, $tp } from '@/lib/i18n'
import { useMetrics, useTables } from '@/lib/queries'
import { cn } from '@/lib/utils'

interface Skill {
  readonly id: string
  readonly name: string
  readonly description: string
  readonly instructions: string
  readonly enabled: boolean
  readonly updated_at: string
}

interface Ref {
  readonly kind: 'column' | 'metric'
  readonly id: string
}

interface Term {
  readonly id: string
  readonly term: string
  readonly synonyms: readonly string[]
  readonly definition: string
  readonly refs: readonly Ref[]
  readonly updated_at: string
}

interface Opinion {
  readonly id: string
  readonly rating: 1 | -1
  readonly comment: string | null
  readonly question: string
  readonly answer: string
  readonly tools: readonly string[]
  readonly skills: readonly string[]
  readonly created_at: string
  readonly user_name: string | null
  readonly user_email: string | null
}

interface Opinions {
  readonly items: readonly Opinion[]
  readonly up: number
  readonly down: number
  readonly skills: readonly { skill: string; up: number; down: number }[]
}

const aiKeys = {
  skills: ['admin', 'ai', 'skills'] as const,
  glossary: ['admin', 'ai', 'glossary'] as const,
  feedback: ['admin', 'ai', 'feedback'] as const,
}

type Tab = 'skills' | 'glossary' | 'feedback'

function Field({
  label,
  children,
  hint,
}: {
  label: string
  children: React.ReactNode
  hint?: string
}) {
  return (
    <div className="space-y-1.5">
      <Label className="text-xs text-muted-foreground">{label}</Label>
      {children}
      {hint ? <p className="text-[11px] text-muted-foreground">{hint}</p> : null}
    </div>
  )
}

/** An entry of the list on the left; the one chosen is edited on the right. */
function ListRow({
  active,
  onClick,
  title,
  subtitle,
  aside,
  muted,
}: {
  active: boolean
  onClick: () => void
  title: string
  subtitle?: string
  aside?: React.ReactNode
  muted?: boolean
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      className={cn(
        'flex w-full items-start gap-2 rounded-lg px-3 py-2 text-left transition-colors hover:bg-accent',
        active && 'bg-accent',
      )}
    >
      <span className="min-w-0 flex-1">
        <span
          className={cn('block truncate text-sm font-medium', muted && 'text-muted-foreground')}
        >
          {title}
        </span>
        {subtitle ? (
          <span className="block truncate text-xs text-muted-foreground">{subtitle}</span>
        ) : null}
      </span>
      {aside}
    </button>
  )
}

function Tally({ up, down }: { up: number; down: number }) {
  if (up === 0 && down === 0) return null
  return (
    <span className="flex shrink-0 items-center gap-2 pt-0.5 text-[11px] text-muted-foreground tabular-nums">
      <span className="inline-flex items-center gap-0.5">
        <ThumbsUp className="size-3" />
        {up}
      </span>
      <span className={cn('inline-flex items-center gap-0.5', down > 0 && 'text-destructive')}>
        <ThumbsDown className="size-3" />
        {down}
      </span>
    </span>
  )
}

function Actions({
  editing,
  disabled,
  onRemove,
}: {
  editing: boolean
  disabled: boolean
  onRemove: () => void
}) {
  return (
    <div className="flex items-center gap-2 border-t pt-4">
      <Button type="submit" disabled={disabled}>
        <Check />
        {editing ? $t('Enregistrer') : $t('Créer')}
      </Button>
      {editing ? (
        <Button
          type="button"
          variant="ghost"
          className="ml-auto text-destructive"
          onClick={onRemove}
        >
          <Trash2 />
          {$t('Supprimer')}
        </Button>
      ) : null}
    </div>
  )
}

// ── Compétences ─────────────────────────────────────────────────────────────

const NEW_SKILL = { name: '', description: '', instructions: '', enabled: true }

function Skills({ tally }: { tally: Opinions['skills'] }) {
  const qc = useQueryClient()
  const { data: skills, isLoading } = useQuery({
    queryKey: aiKeys.skills,
    queryFn: () => api.get<Skill[]>('/v1/ai/skills'),
  })
  const [selected, setSelected] = useState<string | null>(null)
  const [draft, setDraft] = useState(NEW_SKILL)
  const [removing, setRemoving] = useState(false)
  const current = skills?.find((s) => s.id === selected)

  useEffect(() => {
    setDraft(
      current
        ? {
            name: current.name,
            description: current.description,
            instructions: current.instructions,
            enabled: current.enabled,
          }
        : NEW_SKILL,
    )
  }, [current])

  const save = useMutation({
    mutationFn: () =>
      selected
        ? api.patch<Skill>(`/v1/ai/skills/${selected}`, draft)
        : api.post<Skill>('/v1/ai/skills', draft),
    onSuccess: (saved) => {
      void qc.invalidateQueries({ queryKey: aiKeys.skills })
      setSelected(saved.id)
      toast.success($t('Compétence enregistrée'))
    },
    onError: fail,
  })

  if (isLoading) return <Spinner />
  const valid = draft.name.trim() !== '' && draft.instructions.trim() !== ''

  return (
    <div className="grid gap-6 lg:grid-cols-[minmax(0,320px)_minmax(0,1fr)]">
      <div className="space-y-1">
        <Button
          variant="outline"
          size="sm"
          className="mb-2 w-full"
          onClick={() => setSelected(null)}
        >
          <Plus />
          {$t('Nouvelle compétence')}
        </Button>
        {(skills ?? []).map((s) => {
          const score = tally.find((t) => t.skill === s.name)
          return (
            <ListRow
              key={s.id}
              active={s.id === selected}
              onClick={() => setSelected(s.id)}
              title={s.name}
              subtitle={s.enabled ? s.description : $t('Désactivée')}
              muted={!s.enabled}
              aside={<Tally up={score?.up ?? 0} down={score?.down ?? 0} />}
            />
          )
        })}
        {skills?.length === 0 ? (
          <p className="px-3 py-2 text-xs text-muted-foreground">
            {$t('Aucune compétence pour l’instant.')}
          </p>
        ) : null}
      </div>
      <form
        className="space-y-4 rounded-xl border bg-card p-5"
        onSubmit={(e) => {
          e.preventDefault()
          if (valid) save.mutate()
        }}
      >
        <Field label={$t('Nom')}>
          <Input
            value={draft.name}
            maxLength={80}
            onChange={(e) => setDraft({ ...draft, name: e.target.value })}
            placeholder={$t('Analyse des ventes')}
          />
        </Field>
        <Field
          label={$t('Quand s’en servir')}
          hint={$t('Le copilot lit cette phrase pour décider de charger la compétence.')}
        >
          <Input
            value={draft.description}
            maxLength={300}
            onChange={(e) => setDraft({ ...draft, description: e.target.value })}
            placeholder={$t('Questions sur le chiffre d’affaires, les marges ou les remises')}
          />
        </Field>
        <Field
          label={$t('Consignes')}
          hint={$t(
            'Le savoir-faire de l’équipe : tables à préférer, règles de calcul, pièges à éviter, présentation attendue.',
          )}
        >
          <Textarea
            value={draft.instructions}
            maxLength={20000}
            rows={14}
            onChange={(e) => setDraft({ ...draft, instructions: e.target.value })}
            placeholder={$t(
              'Le CA se calcule hors taxes, sur les commandes livrées seulement. Toujours le comparer au même mois de l’année précédente…',
            )}
            className="font-mono text-[13px]"
          />
        </Field>
        <Label className="flex w-fit items-center gap-2 text-sm font-normal">
          <Switch
            checked={draft.enabled}
            onCheckedChange={(enabled) => setDraft({ ...draft, enabled })}
          />
          {$t('Active')}
        </Label>
        <Actions
          editing={selected !== null}
          disabled={!valid || save.isPending}
          onRemove={() => setRemoving(true)}
        />
      </form>
      <ConfirmDialog
        open={removing}
        onOpenChange={setRemoving}
        title={$t('Supprimer la compétence « {name} » ?', { name: current?.name ?? '' })}
        onConfirm={async () => {
          try {
            await api.delete(`/v1/ai/skills/${selected}`)
            setSelected(null)
            void qc.invalidateQueries({ queryKey: aiKeys.skills })
          } catch (err) {
            fail(err)
          }
        }}
      />
    </div>
  )
}

// ── Glossaire ───────────────────────────────────────────────────────────────

interface TermDraft {
  term: string
  synonyms: string
  definition: string
  refs: Ref[]
}

const NEW_TERM: TermDraft = { term: '', synonyms: '', definition: '', refs: [] }

function Glossary() {
  const qc = useQueryClient()
  const { data: terms, isLoading } = useQuery({
    queryKey: aiKeys.glossary,
    queryFn: () => api.get<Term[]>('/v1/ai/glossary'),
  })
  const { data: tables } = useTables(undefined, true)
  const { data: metrics } = useMetrics()
  const [selected, setSelected] = useState<string | null>(null)
  const [draft, setDraft] = useState<TermDraft>(NEW_TERM)
  const [removing, setRemoving] = useState(false)
  const current = terms?.find((t) => t.id === selected)

  useEffect(() => {
    setDraft(
      current
        ? {
            term: current.term,
            synonyms: current.synonyms.join(', '),
            definition: current.definition,
            refs: [...current.refs],
          }
        : NEW_TERM,
    )
  }, [current])

  const columns = (tables ?? []).flatMap((t) =>
    (t.columns ?? []).map((c) => ({ value: c.id, label: `${t.label} › ${c.label || c.name}` })),
  )
  const metricOptions = (metrics ?? []).map((m) => ({ value: m.id, label: m.name }))
  const labelOf = (r: Ref) =>
    (r.kind === 'column' ? columns : metricOptions).find((o) => o.value === r.id)?.label ??
    $t('Élément introuvable')
  const toggle = (kind: Ref['kind'], id: string | null) => {
    if (id === null) return
    const has = draft.refs.some((r) => r.kind === kind && r.id === id)
    setDraft({
      ...draft,
      refs: has
        ? draft.refs.filter((r) => !(r.kind === kind && r.id === id))
        : [...draft.refs, { kind, id }],
    })
  }
  const chosen = (kind: Ref['kind']) =>
    new Set(draft.refs.filter((r) => r.kind === kind).map((r) => r.id))

  const save = useMutation({
    mutationFn: () => {
      const body = {
        term: draft.term,
        synonyms: draft.synonyms
          .split(',')
          .map((s) => s.trim())
          .filter(Boolean),
        definition: draft.definition,
        refs: draft.refs,
      }
      return selected
        ? api.patch<Term>(`/v1/ai/glossary/${selected}`, body)
        : api.post<Term>('/v1/ai/glossary', body)
    },
    onSuccess: (saved) => {
      void qc.invalidateQueries({ queryKey: aiKeys.glossary })
      setSelected(saved.id)
      toast.success($t('Terme enregistré'))
    },
    onError: fail,
  })

  if (isLoading) return <Spinner />
  const valid = draft.term.trim() !== '' && draft.definition.trim() !== ''

  return (
    <div className="grid gap-6 lg:grid-cols-[minmax(0,320px)_minmax(0,1fr)]">
      <div className="space-y-1">
        <Button
          variant="outline"
          size="sm"
          className="mb-2 w-full"
          onClick={() => setSelected(null)}
        >
          <Plus />
          {$t('Nouveau terme')}
        </Button>
        {(terms ?? []).map((t) => (
          <ListRow
            key={t.id}
            active={t.id === selected}
            onClick={() => setSelected(t.id)}
            title={t.term}
            subtitle={t.definition}
            aside={
              t.refs.length > 0 ? (
                <span className="shrink-0 pt-0.5 text-[11px] text-muted-foreground">
                  {$tp(t.refs.length, '{count} lien', '{count} liens')}
                </span>
              ) : null
            }
          />
        ))}
        {terms?.length === 0 ? (
          <p className="px-3 py-2 text-xs text-muted-foreground">{$t('Le glossaire est vide.')}</p>
        ) : null}
      </div>
      <form
        className="space-y-4 rounded-xl border bg-card p-5"
        onSubmit={(e) => {
          e.preventDefault()
          if (valid) save.mutate()
        }}
      >
        <div className="grid gap-4 sm:grid-cols-2">
          <Field label={$t('Terme')}>
            <Input
              value={draft.term}
              maxLength={80}
              onChange={(e) => setDraft({ ...draft, term: e.target.value })}
              placeholder={$t('CA')}
            />
          </Field>
          <Field label={$t('Synonymes')} hint={$t('Séparés par des virgules.')}>
            <Input
              value={draft.synonyms}
              onChange={(e) => setDraft({ ...draft, synonyms: e.target.value })}
              placeholder={$t('chiffre d’affaires, ventes')}
            />
          </Field>
        </div>
        <Field label={$t('Définition')}>
          <Textarea
            value={draft.definition}
            maxLength={2000}
            rows={4}
            onChange={(e) => setDraft({ ...draft, definition: e.target.value })}
            placeholder={$t('Montant hors taxes des commandes livrées, remises déduites.')}
          />
        </Field>
        <Field
          label={$t('Relié à')}
          hint={$t(
            'Les colonnes et métriques qui portent ce terme. Le copilot ne voit que celles que la personne peut lire.',
          )}
        >
          <div className="flex flex-wrap gap-2">
            <Combobox
              value={null}
              selected={chosen('column')}
              onValueChange={(v) => toggle('column', v)}
              options={columns}
              aria-label={$t('Colonnes')}
              className="w-64"
            >
              <span className="text-muted-foreground">{$t('Ajouter une colonne')}</span>
            </Combobox>
            <Combobox
              value={null}
              selected={chosen('metric')}
              onValueChange={(v) => toggle('metric', v)}
              options={metricOptions}
              aria-label={$t('Métriques')}
              className="w-64"
            >
              <span className="text-muted-foreground">{$t('Ajouter une métrique')}</span>
            </Combobox>
          </div>
          {draft.refs.length > 0 ? (
            <div className="flex flex-wrap gap-1.5 pt-1">
              {draft.refs.map((r) => (
                <span
                  key={`${r.kind}:${r.id}`}
                  className="inline-flex items-center gap-1 rounded-full bg-muted py-0.5 pr-1 pl-2.5 text-xs"
                >
                  <span className="text-muted-foreground">
                    {r.kind === 'column' ? $t('Colonne') : $t('Métrique')}
                  </span>
                  {labelOf(r)}
                  <button
                    type="button"
                    onClick={() => toggle(r.kind, r.id)}
                    className="rounded-full p-0.5 hover:bg-background"
                    aria-label={$t('Retirer')}
                  >
                    <X className="size-3" />
                  </button>
                </span>
              ))}
            </div>
          ) : null}
        </Field>
        <Actions
          editing={selected !== null}
          disabled={!valid || save.isPending}
          onRemove={() => setRemoving(true)}
        />
      </form>
      <ConfirmDialog
        open={removing}
        onOpenChange={setRemoving}
        title={$t('Retirer « {term} » du glossaire ?', { term: current?.term ?? '' })}
        onConfirm={async () => {
          try {
            await api.delete(`/v1/ai/glossary/${selected}`)
            setSelected(null)
            void qc.invalidateQueries({ queryKey: aiKeys.glossary })
          } catch (err) {
            fail(err)
          }
        }}
      />
    </div>
  )
}

// ── Avis ────────────────────────────────────────────────────────────────────

function OpinionCard({ o, onDone }: { o: Opinion; onDone: () => void }) {
  const [open, setOpen] = useState(false)
  return (
    <article className="space-y-3 rounded-xl border bg-card p-4">
      <header className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
        {o.rating === 1 ? (
          <ThumbsUp className="size-4 text-primary" />
        ) : (
          <ThumbsDown className="size-4 text-destructive" />
        )}
        <span className="font-medium text-foreground">
          {o.user_name ?? o.user_email ?? $t('Personne supprimée')}
        </span>
        <span>{dateTime(o.created_at)}</span>
        {o.skills.map((s) => (
          <span
            key={s}
            className="inline-flex items-center gap-1 rounded-full bg-muted px-2 py-0.5"
          >
            <GraduationCap className="size-3" />
            {s}
          </span>
        ))}
        <Button size="sm" variant="ghost" className="ml-auto h-7" onClick={onDone}>
          <Check />
          {$t('Traité')}
        </Button>
      </header>
      {o.comment ? (
        <p className="rounded-lg bg-destructive/5 px-3 py-2 text-sm">
          <MessageSquareText className="mr-1.5 inline size-3.5 text-muted-foreground" />
          {o.comment}
        </p>
      ) : null}
      <div className="text-sm">
        <p className="text-xs font-medium text-muted-foreground">{$t('Question')}</p>
        <p className="whitespace-pre-wrap">{o.question}</p>
      </div>
      <div className="text-sm">
        <p className="text-xs font-medium text-muted-foreground">{$t('Réponse')}</p>
        <div className={cn('relative', !open && 'max-h-24 overflow-hidden')}>
          <Prose text={o.answer} />
        </div>
        {o.answer.length > 240 ? (
          <button
            type="button"
            className="mt-1 text-xs text-primary hover:underline"
            onClick={() => setOpen(!open)}
          >
            {open ? $t('Réduire') : $t('Tout lire')}
          </button>
        ) : null}
      </div>
      {o.tools.length > 0 ? (
        <p className="text-[11px] text-muted-foreground">
          {[...new Set(o.tools)].map(toolLabel).join(' · ')}
        </p>
      ) : null}
    </article>
  )
}

function Feedback({
  data,
  rating,
  skill,
  onRating,
  onSkill,
}: {
  data: Opinions | undefined
  rating: string
  skill: string
  onRating: (v: string) => void
  onSkill: (v: string) => void
}) {
  const qc = useQueryClient()
  if (!data) return <Spinner />
  const done = async (id: string) => {
    try {
      await api.delete(`/v1/ai/feedback/${id}`)
      void qc.invalidateQueries({ queryKey: aiKeys.feedback })
    } catch (err) {
      fail(err)
    }
  }
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-3">
        <span className="inline-flex items-center gap-1.5 text-sm tabular-nums">
          <ThumbsUp className="size-4 text-primary" />
          {data.up}
        </span>
        <span className="inline-flex items-center gap-1.5 text-sm tabular-nums">
          <ThumbsDown className="size-4 text-destructive" />
          {data.down}
        </span>
        <div className="ml-auto flex flex-wrap items-center gap-2">
          <Segmented
            inline
            value={rating}
            onValueChange={onRating}
            aria-label={$t('Avis')}
            options={[
              { value: 'all', label: $t('Tous') },
              { value: '-1', label: $t('À améliorer'), icon: ThumbsDown },
              { value: '1', label: $t('Réussies'), icon: ThumbsUp },
            ]}
          />
          <Combobox
            value={skill || null}
            onValueChange={(v) => onSkill(v ?? '')}
            options={data.skills.map((s) => ({ value: s.skill, label: s.skill }))}
            clearLabel={$t('Toutes les compétences')}
            aria-label={$t('Compétence')}
            className="w-56"
          >
            {skill || <span className="text-muted-foreground">{$t('Toutes les compétences')}</span>}
          </Combobox>
        </div>
      </div>
      {data.items.length === 0 ? (
        <Empty icon={<ThumbsUp className="size-5" />} title={$t('Aucun avis')}>
          {$t('Les 👍 / 👎 donnés aux réponses du copilot et de l’assistant arrivent ici.')}
        </Empty>
      ) : (
        <div className="space-y-3">
          {data.items.map((o) => (
            <OpinionCard key={o.id} o={o} onDone={() => void done(o.id)} />
          ))}
        </div>
      )}
    </div>
  )
}

/** Administration › IA de l'équipe: skills, glossary, opinions. For administrators only. */
export function AiScreen() {
  const [tab, setTab] = useState<Tab>('skills')
  const [rating, setRating] = useState('all')
  const [skill, setSkill] = useState('')
  const opinions = useQuery({
    queryKey: [...aiKeys.feedback, rating, skill],
    queryFn: () => {
      const q = new URLSearchParams()
      if (rating !== 'all') q.set('rating', rating)
      if (skill) q.set('skill', skill)
      return api.get<Opinions>(`/v1/ai/feedback?${q}`)
    },
  })
  return (
    <div className="mx-auto max-w-6xl p-6">
      <PageHeader
        title={$t('IA de l’équipe')}
        description={$t(
          'Ce que le copilot et l’assistant savent de votre métier : des compétences qu’ils chargent au besoin, un glossaire qui relie vos mots aux colonnes et métriques, et les avis laissés sur leurs réponses.',
        )}
      />
      <Segmented
        className="mb-6 w-fit"
        value={tab}
        onValueChange={(t) => {
          setTab(t)
          if (t === 'feedback') void opinions.refetch()
        }}
        aria-label={$t('Rubrique')}
        inline
        options={[
          { value: 'skills', label: $t('Compétences'), icon: GraduationCap },
          { value: 'glossary', label: $t('Glossaire'), icon: BookA },
          {
            value: 'feedback',
            label: opinions.data?.down
              ? $t('Avis ({count})', { count: opinions.data.down })
              : $t('Avis'),
            icon: ThumbsUp,
          },
        ]}
      />
      {tab === 'skills' ? (
        <>
          <Notice className="mb-4">
            {$t(
              'Le copilot voit le nom et la ligne « Quand s’en servir » de chaque compétence active, et charge ses consignes quand une question s’y rapporte.',
            )}
          </Notice>
          <Skills tally={opinions.data?.skills ?? []} />
        </>
      ) : tab === 'glossary' ? (
        <>
          <Notice className="mb-4">
            {$t(
              'Quand une question emploie un terme ou l’un de ses synonymes, sa définition et ses liens sont donnés au copilot.',
            )}
          </Notice>
          <Glossary />
        </>
      ) : (
        <Feedback
          data={opinions.data}
          rating={rating}
          skill={skill}
          onRating={setRating}
          onSkill={setSkill}
        />
      )}
    </div>
  )
}
