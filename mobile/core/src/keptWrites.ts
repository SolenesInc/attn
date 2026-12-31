import { keyOf, type Fed, type ReadNow } from './moduleCards'
import { same } from './surface/tree'

type Path = ReadonlyArray<string>

/** A change to a module's data that this phone keeps until the home has it. Without a value it removes what is there. */
export type KeptWrite = {
  readonly path: Path
  readonly value?: unknown
  /** What the home had when the person first changed it, or nothing. */
  readonly base?: unknown
  /** Earlier values that the home may have, because its answer to them was lost. */
  readonly tried?: ReadonlyArray<{ readonly value?: unknown }>
  /** Why the home does not have it and will not, until the person has read so. */
  readonly lost?: Lost
}

/** The item is gone from under it, someone else changed it meanwhile, or the home refused it. */
export type Lost = { readonly why: 'gone' | 'changed' | 'refused'; readonly reason?: string }

export type WriteOutcome = {
  readonly outcome: 'ok' | 'refused' | 'unknown'
  readonly reason?: string
}

/** Which data of a module a phone keeps, in the order to send it, and what must be there before a write makes sense. */
export type Keeps = {
  readonly names: ReadonlyArray<string>
  /** Whether a write goes to the home at once instead, and the screen hears only then that it is saved. */
  readonly atOnce: (path: Path, value: unknown) => boolean
  readonly needs: (path: Path) => ReadonlyArray<Path>
  /** The data that a home withholds until it is wanted, which holds `path`. */
  readonly wants: (path: Path) => Path | null
}

type Entry = {
  write: KeptWrite
  /** Whether the home may have changed since, or may already have this. */
  unsure: boolean
  sending: boolean
}

const firstRetryMs = 1000
const maxRetryMs = 15_000
const mostAtOnce = 32

const startsWith = (path: Path, start: Path) =>
  start.length <= path.length && start.every((name, at) => path[at] === name)

/**
 * The writes to one module of one home that this phone keeps until the home has them. A write is kept before the
 * screen hears that it is saved, so neither leaving the screen, closing the app nor a lost connection loses it.
 */
export const keptWrites = (to: {
  readonly module: string
  readonly keeps: Keeps
  readonly kept: ReadonlyArray<KeptWrite>
  /** Keeps a write on the phone, or with null forgets it. It throws when the phone cannot. */
  readonly keep: (path: Path, write: KeptWrite | null) => void
  readonly send: (write: { readonly path: Path; readonly value?: unknown }) => Promise<WriteOutcome>
  /** Shows the screens of the module what the home has instead of a write. */
  readonly show: (fed: Fed) => void
  /** Tells the person of writes that the home will not have, and resolves once they have read it. */
  readonly tell: (lost: ReadonlyArray<KeptWrite>) => Promise<void>
  /** Which withheld data to watch, or null once nothing is kept. */
  readonly watch: (wants: ReadonlyArray<Path> | null) => void
}) => {
  const { keeps, module } = to
  const entries = new Map<string, Entry>()
  const waiting = new Map(keeps.names.map((name) => [name, new Map<string, Entry>()]))
  const wants = new Map<string, { readonly path: Path; writes: number }>()
  let sending = 0
  let losses: Array<KeptWrite> = []
  let telling = false
  let read: ReadNow | null = null
  let retry: ReturnType<typeof setTimeout> | undefined
  let retryMs = firstRetryMs
  let watched: ReadonlyArray<Path> | null = null
  let closed = false

  const forget = (path: Path) => {
    try {
      to.keep(path, null)
    } catch (error) {
      console.error('attn could not forget a change that its home has', error)
    }
  }

  const tellLosses = () => {
    if (telling || losses.length === 0) return
    telling = true
    const told = losses
    losses = []
    const done = () => {
      telling = false
      if (closed) return
      for (const { path } of told) if (!entries.has(keyOf(path))) forget(path)
      tellLosses()
    }
    void to.tell(told).then(done, done)
  }

  const add = (key: string, entry: Entry) => {
    const { path } = entry.write
    entries.set(key, entry)
    waiting.get(path[0]!)?.set(key, entry)
    const want = keeps.wants(path)
    if (want === null) return
    const wanted = wants.get(keyOf(want))
    if (wanted === undefined) wants.set(keyOf(want), { path: want, writes: 1 })
    else wanted.writes++
  }
  const drop = (key: string, { write: { path } }: Entry) => {
    entries.delete(key)
    waiting.get(path[0]!)?.delete(key)
    const want = keeps.wants(path)
    const wanted = want === null ? undefined : wants.get(keyOf(want))
    if (wanted !== undefined && --wanted.writes === 0) wants.delete(keyOf(wanted.path))
  }

  const watch = () => {
    const now = entries.size === 0 ? null : [...wants.values()].map(({ path }) => path)
    if (same(watched, now)) return
    watched = now
    to.watch(now)
  }

  const fed = (path: Path, value: unknown): Fed => ({
    module,
    reset: false,
    changes: [{ path: [module, ...path], ...(value === undefined ? {} : { value }) }],
  })

  const settle = (key: string, entry: Entry) => {
    drop(key, entry)
    const { path, value } = entry.write
    const now = read?.(path)
    if (read !== null && !same(now, value)) to.show(fed(path, now))
  }

  const lose = (key: string, entry: Entry, lost: Lost) => {
    const write = { ...entry.write, lost }
    settle(key, entry)
    try {
      to.keep(write.path, write)
    } catch (error) {
      console.error('attn could not keep a change that was not saved', error)
    }
    losses.push(write)
  }

  const unsettled = (path: Path) => entries.get(keyOf(path))

  /** Whether a write can go now. It may settle the write instead. */
  const isReady = (key: string, entry: Entry, now: ReadNow): boolean => {
    const { path, value, base, tried = [] } = entry.write
    for (const need of keeps.needs(path)) {
      const before = unsettled(need)
      if (before !== undefined) {
        if (before.write.value !== undefined) return false
        settle(key, entry)
        forget(path)
        return false
      }
      if (value !== undefined && now(need) === undefined) {
        lose(key, entry, { why: 'gone' })
        return false
      }
    }
    if (!entry.unsure) return true
    const has = now(path)
    if (same(has, value)) {
      settle(key, entry)
      forget(path)
      return false
    }
    if (same(has, base) || tried.some((one) => same(has, one.value))) return true
    lose(key, entry, { why: 'changed' })
    return false
  }

  const go = (key: string, entry: Entry) => {
    const sent = entry.write
    entry.sending = true
    entry.unsure = false
    sending++
    waiting.get(sent.path[0]!)?.delete(key)
    const { path, value } = sent
    const answered = ({ outcome, reason }: WriteOutcome) => {
      entry.sending = false
      sending--
      if (closed || entries.get(key) !== entry) return
      waiting.get(path[0]!)?.set(key, entry)
      if (outcome === 'unknown') {
        entry.unsure = true
        retry ??= setTimeout(() => {
          retry = undefined
          retryMs = Math.min(retryMs * 2, maxRetryMs)
          pump()
        }, retryMs)
        return
      }
      retryMs = firstRetryMs
      if (entry.write !== sent) {
        if (outcome === 'ok') {
          const { tried: _, ...write } = entry.write
          entry.write = { ...write, base: value }
          keepAgain(entry.write)
        }
      } else if (outcome === 'ok') {
        settle(key, entry)
        forget(path)
      } else lose(key, entry, { why: 'refused', ...(reason === undefined ? {} : { reason }) })
      pump()
    }
    void to
      .send({ path, ...(value === undefined ? {} : { value }) })
      .then(answered, () => answered({ outcome: 'unknown' }))
  }

  const keepAgain = (write: KeptWrite) => {
    try {
      to.keep(write.path, write)
    } catch (error) {
      console.error('attn could not keep a change again', error)
    }
  }

  const pump = () => {
    if (closed) return
    if (read !== null) {
      for (const some of waiting.values())
        for (const [key, entry] of some) {
          if (sending >= mostAtOnce) break
          if (retry !== undefined && entry.unsure) continue
          if (isReady(key, entry, read)) go(key, entry)
        }
    }
    watch()
    tellLosses()
  }

  for (const write of to.kept) {
    if (write.lost === undefined) add(keyOf(write.path), { write, unsure: true, sending: false })
    else losses.push(write)
  }

  return {
    takes: (path: Path, value: unknown) => keeps.names.includes(path[0]!) && !keeps.atOnce(path, value),
    /** Keeps a write of the person's over `seen`, what the screen had there from the home. It throws when the phone cannot keep it. */
    write: (path: Path, value: unknown, seen: unknown) => {
      const key = keyOf(path)
      const before = entries.get(key)
      const was = before?.write
      const base = was === undefined ? seen : was.base
      const tried =
        before !== undefined && (before.sending || before.unsure)
          ? [
              ...(before.write.tried ?? []),
              before.write.value === undefined ? {} : { value: before.write.value },
            ]
          : []
      const write: KeptWrite = {
        path,
        ...(value === undefined ? {} : { value }),
        ...(base === undefined ? {} : { base }),
        ...(tried.length === 0 ? {} : { tried }),
      }
      to.keep(path, write)
      if (before === undefined) add(key, { write, unsure: read === null, sending: false })
      else before.write = write
      to.show(fed(path, value))
      pump()
    },
    /** What the home has now, or null while that may be old. */
    now: (next: ReadNow | null) => {
      if (read === null && next !== null) {
        clearTimeout(retry)
        retry = undefined
      }
      read = next
      if (next === null) for (const entry of entries.values()) entry.unsure = true
      pump()
    },
    /** What a screen is to show for what the home sends: the kept writes stay over it. */
    over: (from: Fed): Fed => {
      if (from.module !== module || entries.size === 0) return from
      const paths = from.changes.map(({ path }) => path.slice(1))
      const changes = from.changes.filter((_, at) => !entries.has(keyOf(paths[at]!)))
      const above = paths.filter((path) => path.length < 3)
      const covered =
        from.reset || above.length > 0
          ? [...entries.values()].filter(
              ({ write }) =>
                from.reset ||
                above.some((path) => path.length < write.path.length && startsWith(write.path, path)),
            )
          : []
      const kept = covered.map(({ write: { path, value } }) => ({
        path: [module, ...path],
        ...(value === undefined ? {} : { value }),
      }))
      return { ...from, changes: [...changes, ...kept] }
    },
    start: pump,
    close: () => {
      closed = true
      to.watch(null)
      clearTimeout(retry)
    },
  }
}

export type KeptWrites = ReturnType<typeof keptWrites>
