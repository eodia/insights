/*
 * Ce que QuickJS n'a pas, ou pas comme Node, posé avant tout le reste de `render.js` :
 *
 * - `Date` en heure locale : QuickJS, sous Windows, applique à toute date le décalage horaire
 *   du moment présent (sans l'heure d'été d'une autre saison). Le décalage vient donc de l'hôte
 *   (`__eodiaTzOffset(ms)`, en minutes comme `getTimezoneOffset`), comme V8 le lit d'ICU ; une
 *   heure qui n'existe pas (passage à l'heure d'été) ou qui existe deux fois se résout comme V8.
 * - `Intl.Collator` et `String.prototype.localeCompare` : ICU4X côté hôte (`__eodiaCollate`).
 * - `setTimeout`/`clearTimeout` : le rendu est synchrone, rien n'attend un minuteur.
 *
 * Les autres services `Intl` viennent des polyfills de FormatJS, importés après ce module.
 */
const N = Date
const tzOffset = globalThis.__eodiaTzOffset
const collate = globalThis.__eodiaCollate
const DAY = 864e5
const MIN = 6e4

const off = (t) => tzOffset(t)
const localOf = (t) => t - off(t) * MIN

function utcOf(l) {
  if (!Number.isFinite(l)) return NaN
  const oa = off(l - DAY)
  const ob = off(l + DAY)
  const ta = l + oa * MIN
  const tb = l + ob * MIN
  const va = off(ta) === oa
  const vb = off(tb) === ob
  if (va && vb) return Math.min(ta, tb)
  if (va) return ta
  if (vb) return tb
  return ta
}

const EXPLICIT_ZONE = /(?:Z|[+-]\d{2}(?::?\d{2})?|GMT|UTC|UT)\s*(?:\([^)]*\))?\s*$/i
const DATE_ONLY = /^\s*[+-]?\d{4,6}(?:-\d{2}(?:-\d{2})?)?\s*$/

function parse(s) {
  s = String(s)
  const t = N.parse(s)
  if (Number.isNaN(t) || DATE_ONLY.test(s) || EXPLICIT_ZONE.test(s)) return t
  // Read by QuickJS in its own local time: back to the wall clock, then to the right offset.
  return utcOf(t - N.prototype.getTimezoneOffset.call(new N(t)) * MIN)
}

function fields(a) {
  const n = a.map(Number)
  const y = n[0]
  const yi = Math.trunc(y)
  const year = !Number.isNaN(y) && yi >= 0 && yi <= 99 ? 1900 + yi : y
  return N.UTC(
    year,
    n[1],
    a.length > 2 ? n[2] : 1,
    a.length > 3 ? n[3] : 0,
    a.length > 4 ? n[4] : 0,
    a.length > 5 ? n[5] : 0,
    a.length > 6 ? n[6] : 0,
  )
}

function D(...a) {
  if (!new.target) return new D().toString()
  let t
  if (a.length === 0) t = N.now()
  else if (a.length === 1) {
    const v = a[0]
    if (v instanceof N) t = N.prototype.getTime.call(v)
    else {
      const p =
        typeof v === 'object' && v !== null
          ? (v[Symbol.toPrimitive]?.('default') ?? v.valueOf())
          : v
      t = typeof p === 'string' ? parse(p) : Number(p)
    }
  } else t = utcOf(fields(a))
  return Reflect.construct(N, [t], new.target)
}
D.prototype = N.prototype
D.now = N.now
D.UTC = N.UTC
D.parse = parse
Object.defineProperty(D, 'length', { value: 7 })
Object.defineProperty(D, 'name', { value: 'Date' })
Object.defineProperty(N.prototype, 'constructor', { value: D, writable: true, configurable: true })

const P = N.prototype
const getTime = P.getTime
const setTime = P.setTime
const local = (d) => {
  const t = getTime.call(d)
  return Number.isNaN(t) ? NaN : localOf(t)
}
const define = (name, value) =>
  Object.defineProperty(P, name, { value, writable: true, configurable: true, enumerable: false })

for (const f of [
  'FullYear',
  'Month',
  'Date',
  'Day',
  'Hours',
  'Minutes',
  'Seconds',
  'Milliseconds',
]) {
  const utcGet = P[`getUTC${f}`]
  define(`get${f}`, function () {
    return utcGet.call(new N(local(this)))
  })
}
for (const f of ['FullYear', 'Month', 'Date', 'Hours', 'Minutes', 'Seconds', 'Milliseconds']) {
  const utcSet = P[`setUTC${f}`]
  define(`set${f}`, function (...a) {
    const t = getTime.call(this)
    const u = new N(Number.isNaN(t) ? (f === 'FullYear' ? 0 : NaN) : localOf(t))
    utcSet.apply(u, a)
    return setTime.call(this, utcOf(getTime.call(u)))
  })
}
define('getTimezoneOffset', function () {
  const t = getTime.call(this)
  return Number.isNaN(t) ? NaN : off(t)
})
define('getYear', function () {
  return this.getFullYear() - 1900
})
define('setYear', function (y) {
  const n = Math.trunc(Number(y))
  return this.setFullYear(n >= 0 && n <= 99 ? 1900 + n : Number(y))
})

const pad = (n, w = 2) => String(n).padStart(w, '0')
const WEEK = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat']
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']
function dateString(d) {
  const y = d.getFullYear()
  return `${WEEK[d.getDay()]} ${MONTHS[d.getMonth()]} ${pad(d.getDate())} ${y < 0 ? '-' + pad(-y, 6) : pad(y, 4)}`
}
function timeString(d) {
  const o = -d.getTimezoneOffset()
  const z = `GMT${o < 0 ? '-' : '+'}${pad(Math.floor(Math.abs(o) / 60))}${pad(Math.abs(o) % 60)}`
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())} ${z}`
}
define('toString', function () {
  return Number.isNaN(getTime.call(this))
    ? 'Invalid Date'
    : `${dateString(this)} ${timeString(this)}`
})
define('toDateString', function () {
  return Number.isNaN(getTime.call(this)) ? 'Invalid Date' : dateString(this)
})
define('toTimeString', function () {
  return Number.isNaN(getTime.call(this)) ? 'Invalid Date' : timeString(this)
})
globalThis.Date = D

// ── Intl.Collator ───────────────────────────────────────────────────────────

const SENSITIVITIES = ['base', 'accent', 'case', 'variant']
class Collator {
  #numeric
  #sensitivity
  #compare
  constructor(_locales, options) {
    const o = options ?? {}
    this.#numeric = !!o.numeric
    this.#sensitivity = SENSITIVITIES.includes(o.sensitivity) ? o.sensitivity : 'variant'
    const numeric = this.#numeric
    const sensitivity = this.#sensitivity
    this.#compare = (a, b) => collate(String(a), String(b), numeric, sensitivity)
  }
  get compare() {
    return this.#compare
  }
  resolvedOptions() {
    return {
      locale: 'fr-FR',
      usage: 'sort',
      sensitivity: this.#sensitivity,
      ignorePunctuation: false,
      collation: 'default',
      numeric: this.#numeric,
      caseFirst: 'false',
    }
  }
  static supportedLocalesOf(locales) {
    return locales === undefined ? [] : [].concat(locales).map(String)
  }
}
if (typeof globalThis.Intl !== 'object') {
  Object.defineProperty(globalThis, 'Intl', { value: {}, writable: true, configurable: true })
}
Object.defineProperty(Intl, 'Collator', { value: Collator, writable: true, configurable: true })
Object.defineProperty(String.prototype, 'localeCompare', {
  value: function localeCompare(that, locales, options) {
    return new Collator(locales, options).compare(String(this), String(that))
  },
  writable: true,
  configurable: true,
})

// ── Minuteurs ───────────────────────────────────────────────────────────────

if (typeof globalThis.setTimeout !== 'function') {
  globalThis.setTimeout = () => 0
  globalThis.clearTimeout = () => {}
  globalThis.setInterval = () => 0
  globalThis.clearInterval = () => {}
}
if (typeof globalThis.console !== 'object') {
  const noop = () => {}
  globalThis.console = { log: noop, info: noop, warn: noop, error: noop, debug: noop }
}
