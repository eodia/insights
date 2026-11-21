'use client'

import type { ColumnFormat, ColumnMeta } from '@eodia/contracts'
import { kindOfTrinoType } from '@eodia/contracts'
import { Clock, Eye, EyeOff, Timer } from 'lucide-react'
import { useEffect, useId, useRef, useState } from 'react'
import { Choice } from '@/components/ui/choice'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Segmented } from '@/components/ui/segmented'
import { Switch } from '@/components/ui/switch'
import { formatDate, formatValue } from '@/lib/format'
import { $t, intlLocale, msg } from '@/lib/i18n'

type Mutable<T> = { -readonly [K in keyof T]: T[K] }

const NUMBER_STYLE_LABELS = {
  '': msg('Automatique (selon le type sémantique)'),
  integer: msg('Entier'),
  decimal: msg('Décimal'),
  percent: msg('Pourcentage'),
  currency: msg('Devise'),
  duration: msg('Durée'),
  rating: msg('Note'),
  compact: msg('Compact (1,2 k)'),
} as const

const DATE_STYLE_LABELS = {
  default: msg('Par défaut ({example})'),
  short: msg('Court ({example})'),
  long: msg('Long ({example})'),
  relative: msg('Relative ({example})'),
  custom: msg('Motif personnalisé'),
} as const

/** Each date style shown on one date, as the reader's language writes it. */
function dateExample(style: keyof typeof DATE_STYLE_LABELS): string {
  if (style === 'relative') return new Intl.RelativeTimeFormat(intlLocale()).format(-2, 'day')
  if (style === 'custom') return ''
  return formatDate('2026-03-03', 'date', undefined, { date_style: style })
}

const CURRENCIES = ['EUR', 'USD', 'GBP', 'CHF', 'CAD', 'JPY', 'CNY', 'XOF', 'MAD']

function Row({
  label,
  htmlFor,
  children,
}: {
  label: string
  htmlFor?: string
  children: React.ReactNode
}) {
  return (
    <div className="space-y-1.5">
      <Label htmlFor={htmlFor} className="text-xs text-muted-foreground">
        {label}
      </Label>
      {children}
    </div>
  )
}

/** Values to preview a format on: what the fingerprint measured, or plausible stand-ins. */
function samples(column: ColumnMeta, kind: string): unknown[] {
  const fp = column.fingerprint
  if (kind === 'number') {
    const out = [fp?.min, fp?.avg, fp?.max]
      .filter((v): v is number | string => v !== null && v !== undefined)
      .map(Number)
      .filter(Number.isFinite)
      .map((n) => Math.round(n * 100) / 100)
    return out.length ? [...new Set(out)] : [0.4215, 1234.5, 98765.432]
  }
  if (kind === 'date' || kind === 'datetime') {
    const out = [fp?.min, fp?.max].filter((v): v is string => typeof v === 'string')
    const now = new Date(Date.now() - 2 * 86_400_000)
    const pad = (n: number) => String(n).padStart(2, '0')
    const recent = `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}T${pad(now.getHours())}:${pad(now.getMinutes())}:${pad(now.getSeconds())}`
    return [...out, recent]
  }
  return []
}

/** Sets one key of a format, dropping it when emptied. */
function withKey<K extends keyof ColumnFormat>(
  format: ColumnFormat,
  key: K,
  value: ColumnFormat[K] | undefined,
): ColumnFormat {
  const next: Mutable<ColumnFormat> = { ...format }
  if (value === undefined || value === '') delete next[key]
  else next[key] = value as Mutable<ColumnFormat>[K]
  return next
}

/** The fields of a number's format: style, decimals, currency, affixes… Controlled. */
export function NumberFormatFields({
  value,
  onChange,
  disabled,
}: {
  value: ColumnFormat
  onChange: (format: ColumnFormat) => void
  disabled?: boolean
}) {
  const draft = value
  const set = <K extends keyof ColumnFormat>(key: K, v: ColumnFormat[K] | undefined) =>
    onChange(withKey(draft, key, v))
  const ids = { decimals: useId(), prefix: useId(), suffix: useId(), rating: useId() }
  return (
    <div className="grid grid-cols-2 gap-3">
      <div className="col-span-2">
        <Row label={$t('Style')}>
          <Choice
            value={draft.number_style ?? ''}
            onValueChange={(v) =>
              set('number_style', (v || undefined) as ColumnFormat['number_style'])
            }
            options={Object.entries(NUMBER_STYLE_LABELS).map(([value, label]) => ({
              value,
              label: $t(label),
            }))}
            aria-label={$t('Style de nombre')}
            size="default"
            className="w-full"
            disabled={disabled}
            searchable={false}
          />
        </Row>
      </div>
      {draft.number_style === 'currency' ? (
        <Row label={$t('Devise')}>
          <Choice
            value={draft.currency ?? 'EUR'}
            onValueChange={(v) => set('currency', v)}
            options={CURRENCIES.map((c) => ({ value: c, label: c }))}
            aria-label={$t('Devise')}
            size="default"
            className="w-full"
            disabled={disabled}
          />
        </Row>
      ) : null}
      {draft.number_style !== 'duration' && draft.number_style !== 'compact' ? (
        <Row label={$t('Décimales')} htmlFor={ids.decimals}>
          <Input
            id={ids.decimals}
            type="number"
            min={0}
            max={10}
            value={draft.decimals ?? ''}
            placeholder={$t('Auto')}
            onChange={(e) =>
              set(
                'decimals',
                e.target.value === ''
                  ? undefined
                  : Math.max(0, Math.min(10, Math.trunc(Number(e.target.value)))),
              )
            }
            disabled={disabled}
          />
        </Row>
      ) : null}
      {draft.number_style === 'duration' ? (
        <Row label={$t('Unité stockée')}>
          <Choice
            value={draft.duration_unit ?? 's'}
            onValueChange={(v) => set('duration_unit', v as ColumnFormat['duration_unit'])}
            options={[
              { value: 'ms', label: $t('Millisecondes') },
              { value: 's', label: $t('Secondes') },
              { value: 'min', label: $t('Minutes') },
              { value: 'h', label: $t('Heures') },
              { value: 'd', label: $t('Jours') },
            ]}
            aria-label={$t('Unité de durée')}
            size="default"
            className="w-full"
            disabled={disabled}
          />
        </Row>
      ) : null}
      {draft.number_style === 'rating' ? (
        <Row label={$t('Note maximale')} htmlFor={ids.rating}>
          <Input
            id={ids.rating}
            type="number"
            min={1}
            max={10}
            value={draft.rating_max ?? 5}
            onChange={(e) =>
              set('rating_max', Math.max(1, Math.min(10, Math.trunc(Number(e.target.value) || 5))))
            }
            disabled={disabled}
          />
        </Row>
      ) : null}
      <Row label={$t('Préfixe')} htmlFor={ids.prefix}>
        <Input
          id={ids.prefix}
          value={draft.prefix ?? ''}
          onChange={(e) => set('prefix', e.target.value)}
          placeholder="≈ "
          maxLength={20}
          disabled={disabled}
        />
      </Row>
      <Row label={$t('Suffixe')} htmlFor={ids.suffix}>
        <Input
          id={ids.suffix}
          value={draft.suffix ?? ''}
          onChange={(e) => set('suffix', e.target.value)}
          placeholder=" kg"
          maxLength={20}
          disabled={disabled}
        />
      </Row>
      <div className="col-span-2 flex items-center justify-between gap-3 rounded-lg border px-3 py-2">
        <span className="text-sm">{$t('Séparateurs de milliers')}</span>
        <Switch
          aria-label={$t('Séparateurs de milliers')}
          checked={draft.separators !== false}
          onCheckedChange={(on) => set('separators', on ? undefined : false)}
          disabled={disabled}
        />
      </div>
      {draft.number_style === 'percent' ? (
        <div className="col-span-2 flex items-center justify-between gap-3 rounded-lg border px-3 py-2">
          <span className="min-w-0">
            <span className="block text-sm">{$t('Stocké en ratio')}</span>
            <span className="block text-xs text-muted-foreground">
              {$t('0,42 signifie 42 % ; désactivé : 42 signifie 42 %.')}
            </span>
          </span>
          <Switch
            aria-label={$t('Stocké en ratio')}
            checked={draft.percent_ratio !== false}
            onCheckedChange={(on) => set('percent_ratio', on)}
            disabled={disabled}
          />
        </div>
      ) : null}
    </div>
  )
}

/**
 * A number format being chosen for one result column, over the column's own, with a preview of
 * a few of its values.
 */
export function NumberFormatPicker({
  base,
  value,
  onChange,
  samples: values,
}: {
  base: { type: string; semantic?: string | null; format?: ColumnFormat }
  value: ColumnFormat
  onChange: (format: ColumnFormat) => void
  samples: readonly unknown[]
}) {
  const shown = values
    .filter((v) => v !== null && v !== undefined && Number.isFinite(Number(v)))
    .slice(0, 3)
  const preview = (shown.length ? shown : [0.4215, 1234.5]).map((v) => ({
    raw: String(v),
    shown: formatValue(v, {
      type: base.type,
      semantic: base.semantic ?? undefined,
      format: { ...(base.format ?? {}), ...value },
    }),
  }))
  return (
    <div className="space-y-3">
      <NumberFormatFields value={value} onChange={onChange} />
      <div className="rounded-xl border bg-muted/30 p-3">
        <div className="mb-2 flex items-center gap-1.5 text-xs font-semibold tracking-wide text-muted-foreground uppercase">
          <Eye className="size-3.5" /> {$t('Aperçu')}
        </div>
        <div className="space-y-1">
          {[...new Map(preview.map((p) => [p.raw, p])).values()].map((p) => (
            <div key={p.raw} className="flex items-center gap-3 text-sm">
              <span className="w-1/2 truncate font-mono text-xs text-muted-foreground">
                {p.raw}
              </span>
              <span className="font-medium">{p.shown}</span>
            </div>
          ))}
        </div>
      </div>
    </div>
  )
}

/**
 * The display format of a column — numbers or dates — with a live preview through the very
 * function every table and chart formats with. Saves itself shortly after each change.
 */
export function FormatEditor({
  column,
  disabled,
  onSave,
}: {
  column: ColumnMeta
  disabled: boolean
  onSave: (format: ColumnFormat) => Promise<unknown>
}) {
  const kind = kindOfTrinoType(column.type)
  const [draft, setDraft] = useState<ColumnFormat>(column.format ?? {})
  const saved = useRef(JSON.stringify(column.format ?? {}))
  const lastId = useRef(column.id)
  const ids = { pattern: useId(), tz: useId() }

  const formatJson = JSON.stringify(column.format ?? {})
  useEffect(() => {
    // Only when the column or its saved format really changes — not on every refetch.
    if (formatJson === saved.current && column.id === lastId.current) return
    lastId.current = column.id
    saved.current = formatJson
    setDraft(JSON.parse(formatJson) as ColumnFormat)
  }, [column.id, formatJson])

  useEffect(() => {
    const json = JSON.stringify(draft)
    if (json === saved.current || disabled) return
    const t = setTimeout(() => {
      saved.current = json
      void onSave(draft).catch(() => {
        saved.current = ''
      })
    }, 600)
    return () => clearTimeout(t)
  }, [draft, disabled, onSave])

  const set = <K extends keyof ColumnFormat>(key: K, value: ColumnFormat[K] | undefined) =>
    setDraft((f) => withKey(f, key, value))

  if (kind !== 'number' && kind !== 'date' && kind !== 'datetime') {
    return (
      <p className="rounded-lg border border-dashed px-3 py-6 text-center text-sm text-muted-foreground">
        {$t('Pas de format d’affichage pour une colonne de type {type}.', { type: column.type })}
      </p>
    )
  }

  const preview = samples(column, kind).map((v) => ({
    raw: String(v),
    shown: formatValue(v, { type: kind, semantic: column.semantic ?? undefined, format: draft }),
  }))

  return (
    <div className="space-y-4">
      {kind === 'number' ? (
        <NumberFormatFields value={draft} onChange={setDraft} disabled={disabled} />
      ) : (
        <div className="grid grid-cols-2 gap-3">
          <div className="col-span-2">
            <Row label={$t('Style de date')}>
              <Choice
                value={draft.date_style ?? 'default'}
                onValueChange={(v) =>
                  set('date_style', v === 'default' ? undefined : (v as ColumnFormat['date_style']))
                }
                options={Object.entries(DATE_STYLE_LABELS).map(([value, label]) => ({
                  value,
                  label: $t(label, {
                    example: dateExample(value as keyof typeof DATE_STYLE_LABELS),
                  }),
                }))}
                aria-label={$t('Style de date')}
                size="default"
                className="w-full"
                disabled={disabled}
              />
            </Row>
          </div>
          {draft.date_style === 'custom' ? (
            <div className="col-span-2">
              <Row label={$t('Motif')} htmlFor={ids.pattern}>
                <Input
                  id={ids.pattern}
                  value={draft.date_pattern ?? ''}
                  onChange={(e) => set('date_pattern', e.target.value)}
                  placeholder="dd/MM/yyyy HH:mm"
                  className="font-mono"
                  maxLength={60}
                  disabled={disabled}
                />
              </Row>
            </div>
          ) : null}
          {kind === 'datetime' ? (
            <Row label={$t('Heure')}>
              <Segmented
                value={draft.time ?? 'minutes'}
                onValueChange={(v) =>
                  set('time', v === 'minutes' ? undefined : (v as ColumnFormat['time']))
                }
                options={[
                  { value: 'none', label: $t('Masquée'), icon: EyeOff },
                  {
                    value: 'minutes',
                    label: $t('hh:mm'),
                    icon: Clock,
                    hint: $t('Heures et minutes'),
                  },
                  {
                    value: 'seconds',
                    label: $t('hh:mm:ss'),
                    icon: Timer,
                    hint: $t('Avec les secondes'),
                  },
                ]}
                aria-label={$t('Heure')}
                className="w-full"
              />
            </Row>
          ) : null}
          <Row label={$t('Granularité par défaut')}>
            <Choice
              value={draft.default_unit ?? ''}
              onValueChange={(v) =>
                set('default_unit', (v || undefined) as ColumnFormat['default_unit'])
              }
              options={[
                { value: '', label: $t('Automatique') },
                { value: 'day', label: $t('Jour') },
                { value: 'week', label: $t('Semaine') },
                { value: 'month', label: $t('Mois') },
                { value: 'quarter', label: $t('Trimestre') },
                { value: 'year', label: $t('Année') },
              ]}
              aria-label={$t('Granularité par défaut')}
              size="default"
              className="w-full"
              disabled={disabled}
            />
          </Row>
          <div className="col-span-2">
            <Row label={$t('Fuseau horaire')} htmlFor={ids.tz}>
              <Input
                id={ids.tz}
                value={draft.timezone ?? ''}
                onChange={(e) => set('timezone', e.target.value)}
                placeholder={$t('Celui de la source (Europe/Paris…)')}
                maxLength={60}
                disabled={disabled}
              />
            </Row>
          </div>
        </div>
      )}

      <div className="rounded-xl border bg-muted/30 p-3">
        <div className="mb-2 flex items-center gap-1.5 text-xs font-semibold tracking-wide text-muted-foreground uppercase">
          <Eye className="size-3.5" /> {$t('Aperçu')}
        </div>
        <div className="space-y-1">
          {preview.map((p) => (
            <div key={p.raw} className="flex items-center gap-3 text-sm">
              <span className="w-1/2 truncate font-mono text-xs text-muted-foreground">
                {p.raw}
              </span>
              <span className="font-medium">{p.shown}</span>
            </div>
          ))}
        </div>
      </div>
    </div>
  )
}
