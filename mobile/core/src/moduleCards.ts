import type { HomeGatewayFileShownBy, HomeGatewayModuleChanged } from './homeGateway/generated'
import { same } from './surface/tree'

/** One item of a module's data, or of attn's. With no value it is gone, or withheld until a card wants it. */
type DataChange = {
  readonly path: ReadonlyArray<string>
  readonly value?: unknown
  readonly withheld?: boolean
}

/** What a chat card row names: a screen of a module, and what that screen is about. */
export type CardOf = { readonly module: string; readonly screen: string; readonly subject?: unknown }

/** How a card draws now: as its row's text line, by a script on this phone, or as a surface. */
export type CardShown =
  | { readonly status: 'text' }
  | {
      readonly status: 'script'
      readonly entry: string
      readonly files: Readonly<Record<string, string>>
    }
  | { readonly status: 'surface'; readonly surfaceId: string }

/** Changes to a module's data, or with reset all of it, so whoever holds it drops what the changes lack. */
export type Fed = {
  readonly module: string
  readonly reset: boolean
  readonly changes: ReadonlyArray<DataChange>
  /** Seeds of the garden changed, so a screen that reads them asks again. */
  readonly garden?: true
}

export type CardSink = {
  readonly shown: (shown: CardShown) => void
  readonly fed: (fed: Fed) => void
}

export type OpenCard = {
  /** Gives the sink all the data that its screen reads. */
  readonly feedAll: () => void
  /** Asks the home for data of the card's module that it withholds, each as the data's name and a key, while the card is open. */
  readonly want: (wants: ReadonlyArray<ReadonlyArray<string>>) => void
  readonly close: () => void
}

const attnsData = 'attn'
const cardSurfacePrefix = 'card:'

/** Names the surface that `module` keeps in its data under `data`, among the ids of session surfaces. */
export const cardSurfaceId = (module: string, data: string) => `${cardSurfacePrefix}${module}/${data}`

export const cardSurface = (id: string): { readonly module: string; readonly data: string } | null => {
  if (!id.startsWith(cardSurfacePrefix)) return null
  const slash = id.indexOf('/')
  return { module: id.slice(cardSurfacePrefix.length, slash), data: id.slice(slash + 1) }
}

/** Names a surface to its home as what shows a file. */
export const shownBySurface = (id: string): HomeGatewayFileShownBy => {
  const ofCard = cardSurface(id)
  return ofCard === null ? { surface_id: id } : { module: ofCard.module, module_data: ofCard.data }
}

type Source = NonNullable<HomeGatewayModuleChanged['source']>

type Path = ReadonlyArray<string>

/** What a phone remembers of a module as its home sent it last. Data that the home withholds is a part of its own. */
export type Remembered = { readonly source?: Source | null; readonly changes: ReadonlyArray<DataChange> }

/** Where a phone remembers modules between connections, so that their screens open without one. */
export type ModuleMemory = {
  readonly takes: (module: string) => boolean
  /** Reads one part, by the data's name and a key, or with null all but the parts. */
  readonly read: (module: string, part: Path | null) => Promise<Remembered | null>
  readonly keep: (module: string, part: Path | null, remembered: Remembered | null) => void
}

type Held = { source: Source | null; readonly data: Map<string, DataChange> }

type Card = {
  readonly of: CardOf
  readonly sink: CardSink
  readonly wants: Map<string, ReadonlyArray<string>>
  shown: CardShown
}

/** What a `card_watch` says of a module besides its name. */
type Watch = {
  readonly subjects?: ReadonlyArray<unknown>
  readonly wants?: ReadonlyArray<ReadonlyArray<string>>
}

type SurfaceNodes = Readonly<Record<string, unknown>>

type SurfaceWatcher = {
  readonly module: string
  readonly data: string
  readonly changed: (nodes: SurfaceNodes | null) => void
}

/** `now` waits for what the home has now. `memory` starts with what the phone remembers or held before. */
export type DataFrom = 'now' | 'memory'

/** Reads some of a module's data without drawing a screen of the module. */
type DataReader = {
  readonly module: string
  readonly names: ReadonlyArray<string>
  readonly from: DataFrom
  readonly changed: (data: ModuleData | null) => void
}

/** Reads what the home has now at a path of a module's data, the module left out. */
export type ReadNow = (path: ReadonlyArray<string>) => unknown

/** Checks and sends what this phone kept of a module's data. It needs the data as it is now, not as it was before a lost connection. */
type Follower = {
  readonly module: string
  wants: ReadonlyArray<ReadonlyArray<string>>
  readonly changed: (read: ReadNow | null) => void
}

export type Following = {
  readonly want: (wants: ReadonlyArray<ReadonlyArray<string>>) => void
  readonly close: () => void
}

/** What a module's data holds under each name and key. */
export type ModuleData = Readonly<Record<string, Readonly<Record<string, unknown>>>>

const asText: CardShown = { status: 'text' }

export const keyOf = (path: ReadonlyArray<string>) => JSON.stringify(path)

/** The value at `path` of data that a home sends in items, where an item may hold the value deeper. */
export const valueIn = (
  data: ReadonlyMap<string, { readonly value?: unknown }>,
  path: ReadonlyArray<string>,
): unknown => {
  for (let taken = path.length; taken > 0; taken--) {
    const item = data.get(keyOf(path.slice(0, taken)))
    if (item?.value === undefined) continue
    return path
      .slice(taken)
      .reduce<unknown>(
        (value, name) =>
          typeof value === 'object' && value !== null && Object.hasOwn(value, name)
            ? (value as Readonly<Record<string, unknown>>)[name]
            : undefined,
        item.value,
      )
  }
  return undefined
}

/**
 * The module cards that a phone shows of one home. It tells the home which modules they are of, and holds what the home
 * sends of those: a module's scripts, its data and attn's data.
 */
export const moduleCards = (send: (command: object) => void, memory?: ModuleMemory) => {
  const held = new Map<string, Held>()
  const cards = new Set<Card>()
  const surfaces = new Set<SurfaceWatcher>()
  const readers = new Set<DataReader>()
  const followers = new Set<Follower>()
  /** The modules whose data came whole since the home connected. */
  const current = new Set<string>()
  let told = new Map<string, Watch>()
  let telling = false
  /** The data that was wanted so far, each a part of its own in memory. */
  const parts = new Map<string, Path>()
  /** What changed of a module since it was last remembered: the keys of its parts, or null for all else. */
  const unsaved = new Map<string, Set<string | null>>()
  const recalling = new Set<string>()

  const has = (slice: string, id: unknown) =>
    held.get(attnsData)?.data.has(keyOf([attnsData, slice, String(id)])) ?? false
  const arrived = (subject: unknown): boolean => {
    if (!held.has(attnsData)) return false
    if (typeof subject !== 'object' || subject === null) return true
    const { ask, bot, automation, routine } = subject as Readonly<Record<string, unknown>>
    return (
      (ask === undefined || has('asks', ask) || has('asks_answered', ask)) &&
      (bot === undefined || has('bots', bot)) &&
      ((automation ?? routine) === undefined || has('automations', automation ?? routine))
    )
  }

  const shownOf = ({ module, screen, subject }: CardOf): CardShown => {
    const source = held.get(module)?.source
    const named = source?.screens.find(({ name }) => name === screen)
    if (!source || !named || !arrived(subject)) return asText
    if (named.surface !== undefined)
      return { status: 'surface', surfaceId: cardSurfaceId(module, named.surface) }
    if (named.script === undefined) return asText
    return { status: 'script', entry: named.script, files: source.files }
  }

  const show = (card: Card) => {
    const shown = shownOf(card.of)
    if (same(card.shown, shown)) return
    card.shown = shown
    card.sink.shown(shown)
  }

  const nodesOf = ({ module, data }: SurfaceWatcher): SurfaceNodes | null => {
    const from = held.get(module)
    if (!from?.source) return null
    return (from.data.get(keyOf([module, data, 'nodes']))?.value ?? {}) as SurfaceNodes
  }

  const dataOf = ({ module, names }: DataReader): ModuleData | null => {
    const from = held.get(module)
    if (!from) return null
    const data = Object.fromEntries(names.map((name) => [name, {} as Record<string, unknown>]))
    for (const { path, value } of from.data.values()) {
      const [, name, key] = path
      if (key !== undefined && path.length === 3 && value !== undefined && name !== undefined && name in data)
        data[name]![key] = value
    }
    return data
  }

  const watched = () => {
    const now = new Map<string, Watch>()
    for (const { module } of readers) now.set(module, {})
    for (const { module } of followers) now.set(module, {})
    const done = new Set<string>()
    for (const { of } of cards) {
      if (done.has(of.module)) continue
      done.add(of.module)
      const all = [...cards].filter((card) => card.of.module === of.module)
      const subjects: Array<unknown> = []
      for (const {
        of: { subject },
      } of all)
        if (subject !== undefined && !subjects.some((named) => same(named, subject))) subjects.push(subject)
      const wants = [...new Map(all.flatMap((card) => [...card.wants])).values()]
      now.set(of.module, {
        ...(subjects.length === 0 ? {} : { subjects }),
        ...(wants.length === 0 ? {} : { wants }),
      })
    }
    for (const { module, wants } of followers) {
      const watch = now.get(module)
      const all = [
        ...new Map([...(watch?.wants ?? []), ...wants].map((want) => [keyOf(want), want])).values(),
      ]
      if (all.length > 0) now.set(module, { ...watch, wants: all })
    }
    return now
  }
  const feed = (fed: Fed) => {
    for (const { of, sink } of cards) if (fed.module === attnsData || of.module === fed.module) sink.fed(fed)
  }
  const announce = ({ module, reset, changes }: Fed) => {
    for (const card of cards) if (module === attnsData || card.of.module === module) show(card)
    for (const watcher of surfaces) if (watcher.module === module) watcher.changed(nodesOf(watcher))
    for (const reader of readers) {
      const isOf = ({ path }: DataChange) => reader.names.includes(path[1]!)
      if (reader.from === 'now' && held.has(module) && !current.has(module)) continue
      if (reader.module === module && (reset || changes.some(isOf))) reader.changed(dataOf(reader))
    }
  }

  const tellOf = (fed: Fed) => {
    feed(fed)
    announce(fed)
  }

  const partKey = (path: Path) => keyOf(path.slice(0, 3))
  const remember = (module: string) => {
    const from = held.get(module)
    const changed = unsaved.get(module)
    unsaved.delete(module)
    if (memory === undefined || from === undefined || changed === undefined) return
    const whole: Array<DataChange> = []
    const apart = new Map<string, Array<DataChange>>()
    for (const change of from.data.values()) {
      const key = partKey(change.path)
      if (change.path.length <= 3 || !parts.has(key)) {
        whole.push(change)
        continue
      }
      const some = apart.get(key)
      if (some !== undefined) some.push(change)
      else {
        apart.set(key, [change])
        whole.push({ path: change.path.slice(0, 3), withheld: true })
      }
    }
    for (const [key, changes] of apart)
      if (changed.has(key)) memory.keep(module, parts.get(key)!, { changes })
    memory.keep(module, null, { source: from.source, changes: whole })
  }
  const rememberAll = () => {
    for (const module of unsaved.keys()) remember(module)
  }

  const wantedOf = (module: string) => watched().get(module)?.wants ?? []
  const withheldIn = (data: Held['data'], module: string) =>
    wantedOf(module).filter((want) => data.get(keyOf([module, ...want]))?.withheld)
  /** Puts what the phone remembers of the wanted parts in place of what the home withheld. */
  const recallParts = async (module: string, data: Held['data']) => {
    const read = await Promise.all(
      withheldIn(data, module).map(async (want) => ({ want, was: await memory!.read(module, want) })),
    )
    const changes: Array<DataChange> = []
    for (const { want, was } of read) {
      const at = keyOf([module, ...want])
      if (was === null || !data.get(at)?.withheld) continue
      data.delete(at)
      for (const change of was.changes) data.set(keyOf(change.path), change)
      changes.push(...was.changes)
    }
    return changes
  }
  const recallWanted = async (module: string) => {
    const data = held.get(module)?.data
    if (!memory?.takes(module) || data === undefined || current.has(module)) return
    if (withheldIn(data, module).length === 0) return
    const changes = await recallParts(module, data)
    if (changes.length > 0 && held.get(module)?.data === data) tellOf({ module, reset: false, changes })
  }
  /** Shows what the phone remembers of a module until its home sends what it has now. */
  const recall = async (module: string) => {
    if (!memory?.takes(module) || held.has(module) || recalling.has(module)) return
    recalling.add(module)
    const was = await memory.read(module, null)
    const data = new Map(was?.changes.map((change) => [keyOf(change.path), change]))
    await recallParts(module, data)
    if (!recalling.delete(module) || was === null || !watched().has(module)) return
    held.set(module, { source: was.source ?? null, data })
    if (!held.has(attnsData)) held.set(attnsData, { source: null, data: new Map() })
    tellOf({ module, reset: true, changes: [...data.values()] })
    void recallWanted(module)
  }

  const forgetGone = (module: string, changes: ReadonlyArray<DataChange>, data: Held['data']) => {
    const gone = changes.filter(
      ({ path, value, withheld }) => path.length === 3 && value === undefined && !withheld,
    )
    if (gone.length === 0) return
    const there = new Set([...data.values()].map(({ path }) => partKey(path)))
    for (const { path } of gone) if (!there.has(keyOf(path))) memory!.keep(module, path.slice(1), null)
  }

  const tell = () => {
    telling = false
    const now = watched()
    for (const module of told.keys()) {
      if (now.has(module)) continue
      remember(module)
      held.delete(module)
      current.delete(module)
      send({ cmd: 'card_unwatch', module })
    }
    if (now.size === 0) held.delete(attnsData)
    for (const [module, watch] of now)
      if (!same(told.get(module), watch)) send({ cmd: 'card_watch', module, ...watch })
    told = now
    for (const [module, { wants = [] }] of now) {
      for (const want of wants) parts.set(keyOf([module, ...want]), want)
      void recall(module)
      void recallWanted(module)
    }
  }
  const follow = (follower: Follower) => {
    const { module, wants, changed } = follower
    const data = held.get(module)?.data
    if (data === undefined || !current.has(module)) return
    if (wants.some((want) => data.get(keyOf([module, ...want]))?.withheld)) return
    changed((path) => valueIn(data, [module, ...path]))
  }
  /** Cards that come and go together, as when a person scrolls, are told as one change. */
  const tellSoon = () => {
    if (telling) return
    telling = true
    void Promise.resolve().then(() => telling && tell())
  }

  return {
    /** Tells a home that has just connected all that it needs to know. */
    tellAll: () => {
      told = new Map()
      tell()
    },
    /** The home is not connected, so what is held may be old. */
    lost: () => {
      rememberAll()
      current.clear()
      for (const { changed } of followers) changed(null)
    },
    changed: (event: HomeGatewayModuleChanged) => {
      const { module, reset, gone } = event
      const was = held.get(module)
      recalling.delete(module)
      if (gone) {
        held.delete(module)
        current.delete(module)
        unsaved.delete(module)
        if (memory?.takes(module)) memory.keep(module, null, null)
        for (const follower of followers) if (follower.module === module) follower.changed(null)
        announce({ module, reset: true, changes: [] })
        return
      }
      const changes = event.changes as ReadonlyArray<DataChange>
      const isRemembered = memory?.takes(module) === true
      if (isRemembered && changes.some(({ withheld }) => withheld)) remember(module)
      if (reset) current.add(module)
      const now: Held = {
        source: event.source ?? was?.source ?? null,
        data: reset || !was ? new Map() : was.data,
      }
      for (const change of changes) {
        if (change.value === undefined && !change.withheld) now.data.delete(keyOf(change.path))
        else now.data.set(keyOf(change.path), change)
      }
      held.set(module, now)
      if (isRemembered) {
        const changed = unsaved.get(module) ?? new Set()
        unsaved.set(module, changed)
        if (reset || event.source) changed.add(null)
        for (const { path } of changes) changed.add(parts.has(partKey(path)) ? partKey(path) : null)
        forgetGone(module, changes, now.data)
      }
      tellOf({ module, reset, changes })
      for (const follower of followers) if (follower.module === module) follow(follower)
    },
    gardenChanged: () => {
      for (const { sink } of cards) sink.fed({ module: attnsData, reset: false, changes: [], garden: true })
    },
    openCard: (of: CardOf, sink: CardSink): OpenCard => {
      const card: Card = { of, sink, wants: new Map(), shown: asText }
      cards.add(card)
      show(card)
      tellSoon()
      return {
        feedAll: () => {
          for (const module of [attnsData, of.module]) {
            const from = held.get(module)
            if (from) sink.fed({ module, reset: true, changes: [...from.data.values()] })
          }
        },
        want: (wants) => {
          for (const path of wants) card.wants.set(keyOf(path), path)
          if (cards.has(card)) tellSoon()
        },
        close: () => {
          if (cards.delete(card)) tellSoon()
        },
      }
    },
    /** What the surface that a module keeps in its data shows, or null while the module does not run. */
    watchSurface: (
      { module, data }: { readonly module: string; readonly data: string },
      changed: (nodes: SurfaceNodes | null) => void,
    ) => {
      const watcher: SurfaceWatcher = { module, data, changed }
      surfaces.add(watcher)
      if (held.has(module)) changed(nodesOf(watcher))
      return () => void surfaces.delete(watcher)
    },
    /** What a module keeps under `names`, or null while the module does not run. The home sends it while someone reads. */
    readData: (
      module: string,
      names: ReadonlyArray<string>,
      from: DataFrom,
      changed: (data: ModuleData | null) => void,
    ) => {
      const reader: DataReader = { module, names, from, changed }
      readers.add(reader)
      if (from === 'now' ? current.has(module) : held.has(module)) changed(dataOf(reader))
      tellSoon()
      return () => {
        if (readers.delete(reader)) tellSoon()
      }
    },
    /** Tells what the home has now each time that it changes, once all that is wanted came, and null when that may be old. */
    follow: (module: string, changed: (read: ReadNow | null) => void): Following => {
      const follower: Follower = { module, wants: [], changed }
      followers.add(follower)
      tellSoon()
      return {
        want: (wants) => {
          if (!followers.has(follower)) return
          follower.wants = wants
          tellSoon()
          follow(follower)
        },
        close: () => {
          if (followers.delete(follower)) tellSoon()
        },
      }
    },
    clear: () => {
      rememberAll()
      for (const { changed } of followers) changed(null)
      followers.clear()
      current.clear()
      readers.clear()
      cards.clear()
      surfaces.clear()
      telling = false
    },
  }
}
