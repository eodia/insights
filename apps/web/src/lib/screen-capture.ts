/** What the copilot sees when it looks at the screen: a card, or the part of the page in view. */

/** The longest side of a picture sent to the model: larger, it is shrunk on arrival anyway. */
const MAX_SIDE = 1600

const fold = (s: string) =>
  s
    .toLowerCase()
    .normalize('NFD')
    .replace(/[\u0300-\u036f]/g, '')
    .replace(/\s+/g, ' ')
    .trim()

/** The card shown under this id or title — the exact title first, then one that contains it. */
export function cardElement(card: string, root: ParentNode = document): HTMLElement | null {
  const byId = root.querySelector<HTMLElement>(`[data-card-ref="${CSS.escape(card)}"]`)
  if (byId) return byId
  const wanted = fold(card)
  const all = [...root.querySelectorAll<HTMLElement>('[data-card-title]')]
  const titled = (el: HTMLElement) => fold(el.dataset.cardTitle ?? '')
  return (
    all.find((el) => titled(el) === wanted) ??
    all.find((el) => wanted && titled(el).includes(wanted)) ??
    all.find((el) => titled(el) && wanted.includes(titled(el))) ??
    null
  )
}

/** The card's own buttons, and what asks not to be photographed, stay out of the picture. */
const shown = (node: Node) =>
  !(
    node instanceof HTMLElement &&
    (node.matches('button[aria-label], [role="toolbar"]') || node.dataset.noshot !== undefined)
  )

/**
 * A JPEG `data:` URL of a card (by its id or title), or without one, of the page as it is in view.
 * Throws, in words for the model, when the card is not on screen.
 */
export async function captureScreen(card?: string): Promise<string> {
  const { domToCanvas } = await import('modern-screenshot')
  const target = card?.trim()
  // The page scrolls inside its frame: what scrolls is drawn, the frame says what is in view.
  const frame = target
    ? null
    : (document.querySelector<HTMLElement>('[data-copilot-screen]') ??
      document.querySelector<HTMLElement>('main'))
  const el = target
    ? cardElement(target)
    : frame?.childElementCount === 1
      ? (frame.firstElementChild as HTMLElement)
      : frame
  if (!el)
    throw new Error(
      target
        ? `Aucune carte « ${target} » n'est affichée (autre onglet, ou titre différent).`
        : "Rien à capturer à l'écran.",
    )
  const rect = el.getBoundingClientRect()
  const view = frame && frame !== el ? frame.getBoundingClientRect() : null
  const viewTop = Math.max(0, view?.top ?? 0)
  const viewBottom = Math.min(window.innerHeight, view?.bottom ?? window.innerHeight)
  // The page: only what is in view, as the person sees it.
  const top = target ? 0 : Math.max(0, viewTop - rect.top)
  const height = target
    ? rect.height
    : Math.max(1, Math.min(rect.bottom, viewBottom) - Math.max(rect.top, viewTop))
  const scale = Math.min(2, MAX_SIDE / Math.max(rect.width, height, 1))
  const background =
    getComputedStyle(el).backgroundColor !== 'rgba(0, 0, 0, 0)'
      ? getComputedStyle(el).backgroundColor
      : getComputedStyle(document.body).backgroundColor || '#ffffff'
  const whole = await domToCanvas(el, { scale, backgroundColor: background, filter: shown })
  const out = document.createElement('canvas')
  out.width = Math.round(rect.width * scale)
  out.height = Math.round(height * scale)
  const ctx = out.getContext('2d')
  if (!ctx) throw new Error('Capture impossible dans ce navigateur.')
  ctx.drawImage(whole, 0, -Math.round(top * scale))
  return out.toDataURL('image/jpeg', 0.85)
}
