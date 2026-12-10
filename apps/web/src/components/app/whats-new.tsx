'use client'

import { ArrowLeft, ArrowRight, Sparkles } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogDescription, DialogTitle } from '@/components/ui/dialog'
import { withBase } from '@/lib/base-path'
import { useEmbedded } from '@/lib/embedded'
import { $t, msg } from '@/lib/i18n'
import { useMe } from '@/lib/queries'
import { useRouter } from '@/lib/router'
import { useUi } from '@/lib/store'
import { cn } from '@/lib/utils'

/** The release this « Quoi de neuf » tells about; a new one shows itself once more. */
const RELEASE = '0.8.8'
const SEEN_KEY = 'eodia.whats-new'

type Action = 'copilot' | 'admin-ai'

interface Slide {
  readonly id: string
  readonly eyebrow: string
  readonly title: string
  readonly text: string
  readonly points: readonly string[]
  readonly image: string
  /** A second, smaller capture laid over the first one. */
  readonly inset?: string
  readonly needsAi?: boolean
  readonly action?: { readonly kind: Action; readonly label: string; readonly adminOnly?: boolean }
}

const SLIDES: readonly Slide[] = [
  {
    id: 'vision',
    eyebrow: msg('Copilote'),
    title: msg('Le copilote voit ce que vous voyez'),
    text: msg(
      '« Ce graphique a l’air bizarre » suffit : le copilote regarde la carte à l’écran, repère le mois incomplet, l’échelle trompeuse ou la série qui décroche, et vous dit quoi corriger.',
    ),
    points: [
      msg('Une capture du graphique ou du tableau de bord, prise à la demande'),
      msg('Les mêmes droits que vous : il ne voit que ce que vous voyez'),
    ],
    image: 'vision',
    needsAi: true,
    action: { kind: 'copilot', label: msg('Essayer le copilote') },
  },
  {
    id: 'skills',
    eyebrow: msg('IA de l’équipe'),
    title: msg('Apprenez votre métier à l’IA'),
    text: msg(
      'Les compétences rassemblent le savoir-faire de l’équipe : la bonne table, la règle de calcul, le piège à éviter. Le copilote les charge de lui-même, au bon moment.',
    ),
    points: [
      msg('Écrites en français, sans code, par les administrateurs'),
      msg('Chaque réponse indique la compétence utilisée'),
    ],
    image: 'skills',
    needsAi: true,
    action: { kind: 'admin-ai', label: msg('Créer une compétence'), adminOnly: true },
  },
  {
    id: 'glossary',
    eyebrow: msg('IA de l’équipe'),
    title: msg('Un glossaire qui parle comme vous'),
    text: msg(
      '« CA », « panier », « actifs » : reliez les mots de l’équipe aux colonnes et aux métriques. Le copilote comprend votre jargon et va droit à la bonne donnée.',
    ),
    points: [
      msg('Synonymes, définition, colonnes et métriques liées'),
      msg('Le copilote ne voit que les termes reliés à ce que chacun peut lire'),
    ],
    image: 'glossary',
    needsAi: true,
    action: { kind: 'admin-ai', label: msg('Ouvrir le glossaire'), adminOnly: true },
  },
  {
    id: 'feedback',
    eyebrow: msg('IA de l’équipe'),
    title: msg('👍 👎 : l’IA progresse avec vous'),
    text: msg(
      'Un pouce sous chaque réponse, un mot pour dire ce qui n’allait pas. Les administrateurs retrouvent les avis, la question, la réponse et la compétence en cause, pour l’améliorer aussitôt.',
    ),
    points: [
      msg('Les avis remontent sur chaque compétence'),
      msg('Filtrez les réponses à améliorer, marquez-les traitées'),
    ],
    image: 'feedback',
    inset: 'thumbs',
    needsAi: true,
    action: { kind: 'admin-ai', label: msg('Voir les avis'), adminOnly: true },
  },
  {
    id: 'kpi',
    eyebrow: msg('Tableaux de bord'),
    title: msg('Des KPI empilés, nets à l’écran comme sur papier'),
    text: msg(
      'Les indicateurs fusionnés gagnent un espacement soigné et un séparateur discret quand les tuiles se fondent. À l’impression et en PDF, chaque pile garde sa forme, sans coupure ni chevauchement.',
    ),
    points: [
      msg('Espacement automatique, sauf sur fond transparent'),
      msg('Exports PDF fidèles à l’écran'),
    ],
    image: 'kpi',
  },
  {
    id: 'filter',
    eyebrow: msg('SQL'),
    title: msg('Vos filtres SQL proposent leurs valeurs'),
    text: msg(
      'Une variable {{canal}} dans une requête SQL devient un vrai filtre : les valeurs possibles s’affichent, avec leur volume, prêtes à cocher. Fini la saisie à l’aveugle.',
    ),
    points: [
      msg('Recherche, sélection multiple, exclusion'),
      msg('Et aussi : le copilote sait passer par l’API Responses d’OpenAI'),
    ],
    image: 'filter',
  },
]

function imageUrl(name: string): string {
  return withBase(`/whats-new/${RELEASE}/${name}.webp`)
}

/**
 * Leans toward the pointer like an Apple TV poster; the captures inside catch the light
 * (`--gx`, `--gy`, `--glare`). Still for a touch screen or a reduced motion.
 */
function Tilt({ className, children }: { className?: string; children: React.ReactNode }) {
  const card = useRef<HTMLDivElement>(null)

  function move(e: React.PointerEvent<HTMLDivElement>) {
    const el = card.current
    if (!el || e.pointerType !== 'mouse') return
    if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return
    const r = e.currentTarget.getBoundingClientRect()
    const x = (e.clientX - r.left) / r.width
    const y = (e.clientY - r.top) / r.height
    el.style.setProperty('--rx', `${(0.5 - y) * 10}deg`)
    el.style.setProperty('--ry', `${(x - 0.5) * 12}deg`)
    el.style.setProperty('--s', '1.03')
    el.style.setProperty('--gx', `${x * 100}%`)
    el.style.setProperty('--gy', `${y * 100}%`)
    el.style.setProperty('--glare', '1')
  }

  function leave() {
    const el = card.current
    if (!el) return
    for (const p of ['--rx', '--ry', '--s', '--glare']) el.style.removeProperty(p)
  }

  return (
    <div className="flex w-full [perspective:1200px]" onPointerMove={move} onPointerLeave={leave}>
      <div
        ref={card}
        className={cn(
          'relative transition-transform duration-300 ease-out [transform-style:preserve-3d] [transform:rotateX(var(--rx,0deg))_rotateY(var(--ry,0deg))_scale(var(--s,1))]',
          className,
        )}
      >
        {children}
      </div>
    </div>
  )
}

/** A capture with no frame, a soft shadow and the light of its `Tilt`. */
function Shine({
  src,
  className,
  imageClassName,
}: {
  src: string
  className?: string
  imageClassName?: string
}) {
  return (
    <div
      className={cn(
        'relative w-fit overflow-hidden rounded-2xl shadow-[0_24px_60px_-16px_rgba(0,0,0,0.45)]',
        className,
      )}
    >
      {/* biome-ignore lint/performance/noImgElement: static capture from public, no optimizer */}
      <img src={src} alt="" className={cn('block h-auto w-auto max-w-full', imageClassName)} />
      <span
        aria-hidden
        className="pointer-events-none absolute inset-0 transition-opacity duration-300"
        style={{
          opacity: 'var(--glare, 0)',
          background:
            'radial-gradient(circle at var(--gx, 50%) var(--gy, 50%), rgba(255,255,255,0.55), rgba(255,255,255,0) 45%, rgba(0,0,0,0.07) 100%)',
        }}
      />
      <span
        aria-hidden
        className="pointer-events-none absolute inset-0 rounded-2xl ring-1 ring-white/40 ring-inset"
      />
    </div>
  )
}

/** « Quoi de neuf » : the release told in a few slides, with real captures of the product. */
export function WhatsNew() {
  const open = useUi((s) => s.whatsNew)
  const setOpen = useUi((s) => s.setWhatsNew)
  const openCopilot = useUi((s) => s.openCopilot)
  const embedded = useEmbedded()
  const router = useRouter()
  const { data: me } = useMe()
  const [index, setIndex] = useState(0)
  const primary = useRef<HTMLButtonElement>(null)

  // Once per release, on its own; the host application of an embedding keeps its own news.
  useEffect(() => {
    if (embedded) return
    try {
      if (localStorage.getItem(SEEN_KEY) !== RELEASE) setOpen(true)
    } catch {
      // No storage: the profile menu still tells.
    }
  }, [embedded, setOpen])

  const slides = SLIDES.filter((s) => !s.needsAi || me?.ai_enabled)
  const last = slides.length - 1
  const at = Math.min(index, last)
  const slide = slides[at]

  function change(next: boolean) {
    setOpen(next)
    if (next) return
    setIndex(0)
    try {
      localStorage.setItem(SEEN_KEY, RELEASE)
    } catch {
      // Shown again next time: no harm.
    }
  }

  function act(kind: Action) {
    change(false)
    if (kind === 'copilot') openCopilot()
    else router.push('/admin/ai')
  }

  if (!slide) return null
  const action =
    slide.action && (!slide.action.adminOnly || me?.is_admin) ? slide.action : undefined

  return (
    <Dialog open={open} onOpenChange={change}>
      <DialogContent
        className="max-w-4xl gap-0 overflow-hidden p-0"
        onOpenAutoFocus={(e) => {
          e.preventDefault()
          primary.current?.focus()
        }}
        onKeyDown={(e) => {
          if (e.key === 'ArrowRight') setIndex(Math.min(at + 1, last))
          if (e.key === 'ArrowLeft') setIndex(Math.max(at - 1, 0))
        }}
      >
        <div className="relative flex h-[340px] items-center justify-center overflow-hidden bg-gradient-to-br from-primary/25 via-primary/5 to-violet-500/20 px-10 pt-12 pb-8 max-sm:h-[220px] max-sm:px-4">
          <div className="pointer-events-none absolute -top-24 -left-24 size-72 rounded-full bg-primary/30 blur-3xl" />
          <div className="pointer-events-none absolute -right-16 -bottom-28 size-72 rounded-full bg-violet-500/25 blur-3xl" />
          <div className="absolute top-4 left-5 flex items-center gap-1.5 rounded-full border border-primary/30 bg-background/80 px-3 py-1 text-xs font-semibold text-primary shadow-sm backdrop-blur">
            <Sparkles className="size-3.5" />
            {$t('Nouveau dans insights {version}', { version: RELEASE })}
          </div>
          <div
            key={slide.id}
            className="flex max-h-full w-full animate-in fade-in-0 zoom-in-95 duration-300"
          >
            <Tilt className={cn('flex w-full', slide.inset ? 'justify-start' : 'justify-center')}>
              <Shine
                src={imageUrl(slide.image)}
                className={cn(slide.inset && 'max-w-[78%]')}
                imageClassName="max-h-[260px] max-sm:max-h-[160px]"
              />
              {slide.inset ? (
                <Shine
                  src={imageUrl(slide.inset)}
                  className="absolute right-2 -bottom-1 [transform:translateZ(24px)]"
                  imageClassName="max-h-[210px] max-sm:max-h-[120px]"
                />
              ) : null}
            </Tilt>
          </div>
        </div>

        <div className="grid gap-3 px-8 pt-6 pb-2 max-sm:px-5">
          <div className="text-xs font-semibold tracking-wider text-primary uppercase">
            {$t(slide.eyebrow)}
          </div>
          <DialogTitle className="text-2xl leading-tight font-bold tracking-tight">
            {$t(slide.title)}
          </DialogTitle>
          <DialogDescription className="text-[15px] leading-relaxed">
            {$t(slide.text)}
          </DialogDescription>
          <ul className="grid gap-1.5 text-sm">
            {slide.points.map((p) => (
              <li key={p} className="flex items-start gap-2">
                <span className="mt-1.5 size-1.5 shrink-0 rounded-full bg-primary" />
                {$t(p)}
              </li>
            ))}
          </ul>
        </div>

        <div className="flex items-center gap-3 px-8 pt-4 pb-6 max-sm:px-5">
          <div className="flex items-center gap-1.5">
            {slides.map((s, i) => (
              <button
                key={s.id}
                type="button"
                aria-label={$t(s.title)}
                aria-current={i === at}
                onClick={() => setIndex(i)}
                className={cn(
                  'h-2 rounded-full transition-all',
                  i === at ? 'w-6 bg-primary' : 'w-2 bg-muted-foreground/30 hover:bg-primary/50',
                )}
              />
            ))}
          </div>
          <div className="ml-auto flex items-center gap-2">
            {action ? (
              <Button variant="outline" onClick={() => act(action.kind)}>
                {$t(action.label)}
              </Button>
            ) : null}
            {at > 0 ? (
              <Button variant="ghost" size="icon" onClick={() => setIndex(at - 1)}>
                <ArrowLeft />
                <span className="sr-only">{$t('Précédent')}</span>
              </Button>
            ) : null}
            {at < last ? (
              <Button ref={primary} onClick={() => setIndex(at + 1)}>
                {$t('Suivant')} <ArrowRight />
              </Button>
            ) : (
              <Button ref={primary} onClick={() => change(false)}>
                {$t('C’est parti')}
              </Button>
            )}
          </div>
        </div>
      </DialogContent>
    </Dialog>
  )
}
