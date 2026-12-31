import {
  entryIn,
  firstEntry,
  isRecord,
  isShown,
  lastEntry,
  rowsIn,
  type ChatRow,
  type Page,
  type WireRow,
} from './rows'
import type { ChatState } from './rows.generated'

type Window = {
  readonly conversation: string
  readonly rows: ReadonlyArray<WireRow>
  readonly before: number | undefined
  readonly state: ChatState
}

export type Range = { readonly from: number; readonly to: number }

// Entries before the window: `older` holds the rows after `start`, none of them can change through `settled`, and
// no row stands for the entries in `missing`. The counter `story` moves when nothing held before still counts.
export type Timeline = {
  readonly story: number
  readonly window: Window
  readonly older: ReadonlyArray<ChatRow>
  readonly start: number | undefined
  readonly settled: number
  readonly missing: Range | undefined
}

const isState = (value: unknown): value is ChatState => isRecord(value) && typeof value['status'] === 'string'

const windowIn = (value: unknown): Window => {
  if (!isRecord(value)) throw new Error('a chat’s timeline is malformed')
  const { conversation, state } = value
  if (typeof conversation !== 'string' || !isState(state)) throw new Error('a chat’s timeline is malformed')
  return { conversation, rows: rowsIn(value['rows']), before: entryIn(value['before']), state }
}

const unusable = (op: unknown) =>
  new Error(`a change does not fit the chat it changes: ${JSON.stringify(op)}`)

const isIndex = (value: unknown, through: number): value is number =>
  typeof value === 'number' && Number.isInteger(value) && value >= 0 && value <= through

const applyOp = (root: unknown, op: unknown): unknown => {
  if (!Array.isArray(op) || !Array.isArray(op[1])) throw unusable(op)
  const [kind, path, ...args] = op
  const splice = (held: unknown): unknown => {
    const [at, count, items] = args
    if (!Array.isArray(held) || !Array.isArray(items) || !isIndex(at, held.length)) throw unusable(op)
    if (!isIndex(count, held.length - at)) throw unusable(op)
    return [...held.slice(0, at), ...items, ...held.slice(at + count)]
  }
  const replace = (held: unknown): unknown => {
    switch (kind) {
      case 's':
        if (args.length === 0) throw unusable(op)
        return args[0]
      case 'a':
        if (typeof held !== 'string' || typeof args[0] !== 'string') throw unusable(op)
        return held + args[0]
      case 'p':
        return splice(held)
      default:
        throw unusable(op)
    }
  }
  const within = (held: unknown, depth: number): unknown => {
    if (depth === path.length) return replace(held)
    const key: unknown = path[depth]
    const last = depth === path.length - 1
    if (Array.isArray(held)) {
      if (!isIndex(key, held.length - 1)) throw unusable(op)
      const next = [...held]
      next[key] = within(held[key], depth + 1)
      return next
    }
    if (!isRecord(held) || typeof key !== 'string') throw unusable(op)
    if (last && kind === 'd') {
      const { [key]: _, ...rest } = held
      return rest
    }
    return { ...held, [key]: within(held[key], depth + 1) }
  }
  return within(root, 0)
}

const beforeOpenRun = (state: ChatState): number => (state.stopTarget?.entry ?? Infinity) - 1

// A row without an entry stands where the row after it does.
const placed = (rows: ReadonlyArray<ChatRow>): ReadonlyArray<readonly [ChatRow, number]> => {
  let next = Infinity
  return rows
    .map((row) => row)
    .reverse()
    .map((row) => [row, (next = lastEntry(row) ?? next)] as const)
    .reverse()
}

const starting = (window: Window, story: number): Timeline => ({
  story,
  window,
  older: [],
  start: window.before,
  settled: window.before ?? 0,
  missing: undefined,
})

const joined = (one: Range | undefined, other: Range | undefined): Range | undefined =>
  one && other ? { from: Math.min(one.from, other.from), to: Math.max(one.to, other.to) } : (one ?? other)

const movedOn = (held: Timeline, window: Window, watchedAllAlong: boolean): Timeline => {
  const was = held.window.before ?? 0
  const before = window.before ?? 0
  if (window.conversation !== held.window.conversation || before < was)
    return starting(window, held.story + 1)
  if (before === was) return { ...held, window }
  const rows = placed(held.window.rows.filter(isShown))
  const leaving = rows.filter(([, entry]) => entry <= before).map(([row]) => row)
  const cut = rows
    .filter(([, entry]) => entry > before)
    .map(([row]) => firstEntry(row))
    .find((entry) => entry !== undefined && entry <= before)
  const seen = rows.reduce((newest, [row]) => Math.max(newest, lastEntry(row) ?? 0), was)
  const unseenFrom = watchedAllAlong ? (cut ?? seen + 1) : was + 1
  const final = watchedAllAlong ? Math.min(seen, beforeOpenRun(held.window.state)) : was
  return {
    story: held.story,
    window,
    older: [...held.older, ...leaving],
    start: held.start,
    settled: held.settled < was ? held.settled : Math.max(held.start ?? 0, Math.min(before, final)),
    missing: joined(held.missing, unseenFrom <= before ? { from: unseenFrom, to: before } : undefined),
  }
}

export const applyLoad = (held: Timeline | undefined, load: unknown): Timeline => {
  if (!Array.isArray(load)) throw new Error('a chat’s load is malformed')
  let next = held
  for (const item of load) {
    if (!isRecord(item)) throw new Error('a chat’s load is malformed')
    if (item['_tag'] === 'timeline') {
      const window = windowIn(item['timeline'])
      next = next ? movedOn(next, window, false) : starting(window, 0)
    } else if (item['_tag'] === 'change') {
      if (!next || !Array.isArray(item['ops'])) throw new Error('a change came before the chat it changes')
      next = movedOn(next, windowIn(item['ops'].reduce(applyOp, next.window)), true)
    }
  }
  if (!next) throw new Error('a chat’s first load holds no timeline')
  return next
}

export type Repair = Range & { readonly settles: number | undefined }

// The rows to read again: the entries no row stands for, and those that left the window while their run could still
// change them, once it no longer can.
export const repairOf = ({ window, settled, missing }: Timeline): Repair | undefined => {
  const final = Math.min(window.before ?? 0, beforeOpenRun(window.state))
  if (settled >= final) return missing && { ...missing, settles: undefined }
  const range = joined(missing, { from: settled + 1, to: final })
  return range && { ...range, settles: final }
}

export const repaired = (held: Timeline, { from, to, settles }: Repair, page: Page): Timeline => {
  const rows = placed(held.older)
  const { missing } = held
  return {
    ...held,
    older: [
      ...rows.filter(([, entry]) => entry < from).map(([row]) => row),
      ...page.rows,
      ...rows.filter(([, entry]) => entry > to).map(([row]) => row),
    ],
    settled: settles ?? held.settled,
    missing:
      missing && missing.to > to ? { from: Math.max(missing.from, to + 1), to: missing.to } : undefined,
  }
}

export const extendedBack = (held: Timeline, asked: Timeline, page: Page): Timeline => ({
  ...held,
  older: [...page.rows, ...held.older],
  start: page.before,
  settled: Math.max(page.before ?? 0, Math.min(held.settled, beforeOpenRun(asked.window.state))),
})

const shownCache = new WeakMap<Timeline, ReadonlyArray<ChatRow>>()

export const shownRows = (timeline: Timeline): ReadonlyArray<ChatRow> => {
  const known = shownCache.get(timeline)
  if (known) return known
  const rows = [...timeline.older, ...timeline.window.rows.filter(isShown)]
  shownCache.set(timeline, rows)
  return rows
}
