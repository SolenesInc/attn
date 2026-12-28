import type { HomeGatewayFileShownBy, HomeGatewayModuleChanged } from './homeGateway/generated'
import { same } from './surface/tree'

/** One item of a module's data, or of attn's, or with no value one that is gone. */
type DataChange = { readonly path: ReadonlyArray<string>; readonly value?: unknown }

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

type Held = { source: Source | null; readonly data: Map<string, DataChange> }

type Card = { readonly of: CardOf; readonly sink: CardSink; shown: CardShown }

type SurfaceNodes = Readonly<Record<string, unknown>>

type SurfaceWatcher = {
  readonly module: string
  readonly data: string
  readonly changed: (nodes: SurfaceNodes | null) => void
}

const asText: CardShown = { status: 'text' }

const keyOf = (path: ReadonlyArray<string>) => JSON.stringify(path)

/**
 * The module cards that a phone shows of one home. It tells the home which modules they are of, and holds what the home
 * sends of those: a module's scripts, its data and attn's data.
 */
export const moduleCards = (send: (command: object) => void) => {
  const held = new Map<string, Held>()
  const cards = new Set<Card>()
  const surfaces = new Set<SurfaceWatcher>()
  let told = new Map<string, ReadonlyArray<unknown>>()
  let telling = false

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

  const wanted = () => {
    const subjects = new Map<string, Array<unknown>>()
    for (const { of } of cards) {
      const named = subjects.get(of.module) ?? []
      subjects.set(of.module, named)
      if (of.subject !== undefined && !named.some((subject) => same(subject, of.subject)))
        named.push(of.subject)
    }
    return subjects
  }
  const tell = () => {
    telling = false
    const now = wanted()
    for (const module of told.keys()) {
      if (now.has(module)) continue
      held.delete(module)
      send({ cmd: 'card_unwatch', module })
    }
    if (now.size === 0) held.delete(attnsData)
    for (const [module, subjects] of now)
      if (!told.has(module) || !same(told.get(module), subjects))
        send({ cmd: 'card_watch', module, ...(subjects.length === 0 ? {} : { subjects }) })
    told = now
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
    changed: (event: HomeGatewayModuleChanged) => {
      const { module, reset, gone } = event
      const was = held.get(module)
      if (gone) held.delete(module)
      else {
        const now: Held = {
          source: event.source ?? was?.source ?? null,
          data: reset || !was ? new Map() : was.data,
        }
        const changes = event.changes as ReadonlyArray<DataChange>
        for (const change of changes) {
          if (change.value === undefined) now.data.delete(keyOf(change.path))
          else now.data.set(keyOf(change.path), change)
        }
        held.set(module, now)
        for (const { of, sink } of cards)
          if (module === attnsData || of.module === module) sink.fed({ module, reset, changes })
      }
      for (const card of cards) if (module === attnsData || card.of.module === module) show(card)
      for (const watcher of surfaces) if (watcher.module === module) watcher.changed(nodesOf(watcher))
    },
    gardenChanged: () => {
      for (const { sink } of cards) sink.fed({ module: attnsData, reset: false, changes: [], garden: true })
    },
    openCard: (of: CardOf, sink: CardSink): OpenCard => {
      const card: Card = { of, sink, shown: asText }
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
    clear: () => {
      cards.clear()
      surfaces.clear()
      telling = false
    },
  }
}
