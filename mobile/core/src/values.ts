// Reads what a person types as attn-values does on a computer: both are judged by
// rust/attn-values/testdata/values.json.

export const valueTypes = ['text', 'integer', 'number', 'size'] as const
export type ValueType = (typeof valueTypes)[number]

/** What a field takes. The bounds of a size are bytes. */
export type Wanted = {
  readonly type: ValueType
  readonly required: boolean
  readonly min: number | null
  readonly max: number | null
}

export type Read = { readonly value: string | number } | { readonly refused: string }

const decimalPattern = /^[+-]?(\d+(\.\d+)?|\.\d+)([eE][+-]?\d+)?$/
const sizePattern = /^(\d+\.?\d*(?:e[+-]?\d+)?)\s*(mb|gb|tb)$/
const unitBytes: Readonly<Record<string, number>> = { mb: 1e6, gb: 1e9, tb: 1e12 }

const finite = (value: number): number | null => (Number.isFinite(value) ? value + 0 : null)

const parseNumber = (typed: string): number | null =>
  decimalPattern.test(typed) ? finite(Number(typed)) : null

const parseSize = (typed: string): number | null => {
  const [, amount, unit] = sizePattern.exec(typed.toLowerCase()) ?? []
  return amount === undefined || unit === undefined
    ? null
    : finite(Math.round(Number(amount) * unitBytes[unit]!))
}

export const formatNumber = (value: number): string => {
  const size = Math.abs(value)
  if (size === 0) return '0'
  if (size >= 1e-6 && size < 1e15) return String(value)
  return value.toExponential().replace(/([+-])(\d)$/, '$10$2')
}

const formatSize = (bytes: number, rounded: (count: number) => number): string =>
  bytes < 1e9 ? `${rounded(bytes / 1e6)} MB` : `${rounded(bytes / 1e8) / 10} GB`

const unreadable: Readonly<Record<ValueType, string>> = {
  text: 'Enter a value',
  integer: 'Enter a whole number',
  number: 'Enter a number',
  size: 'Enter a size, such as 60GB',
}

const rangeOf = ({ type, min, max }: Wanted): string => {
  const atLeast = (bound: number) => (type === 'size' ? formatSize(bound, Math.ceil) : formatNumber(bound))
  const atMost = (bound: number) => (type === 'size' ? formatSize(bound, Math.floor) : formatNumber(bound))
  if (min !== null && max !== null) return `Must be between ${atLeast(min)} and ${atMost(max)}`
  return min !== null ? `Must be at least ${atLeast(min)}` : `Must be at most ${atMost(max ?? 0)}`
}

export const readValue = (wanted: Wanted, typed: string): Read => {
  const { type, required, min, max } = wanted
  const text = typed.trim()
  if (text === '' && required) return { refused: unreadable[type] }
  if (type === 'text') return { value: typed }
  if (text === '') return { value: '' }
  const value = type === 'size' ? parseSize(text) : parseNumber(text)
  if (value === null || (type === 'integer' && !Number.isInteger(value))) return { refused: unreadable[type] }
  const fits = (min === null || value >= min) && (max === null || value <= max)
  return fits ? { value } : { refused: rangeOf(wanted) }
}

/** What a field with these props takes. The home refused a field whose props make no sense. */
export const wantedBy = (props: Readonly<Record<string, unknown>>): Wanted => {
  const type = valueTypes.find((name) => name === props['type']) ?? 'text'
  const bound = (name: 'min' | 'max'): number | null => {
    const given = props[name]
    if (typeof given === 'number') return given
    if (typeof given !== 'string') return null
    return type === 'size' ? parseSize(given.trim()) : parseNumber(given.trim())
  }
  return { type, required: props['required'] === true, min: bound('min'), max: bound('max') }
}
