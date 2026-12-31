import type { Link } from 'attn-phone-core/link'
import type { KeptWrites, WriteOutcome } from 'attn-phone-core/keptWrites'
import {
  keyOf,
  valueIn,
  type CardOf,
  type CardShown,
  type Fed,
  type OpenCard,
} from 'attn-phone-core/moduleCards'
import type { AttnTileView } from './native'

export type CardAnswer = {
  readonly id: string
  readonly outcome: 'ok' | 'refused' | 'unknown'
  readonly reason?: string
  readonly result?: unknown
  /** Where this phone saved the picture that the script draws. */
  readonly file?: string
}

/** What a press outside a card has its screen do, for the `action` that the screen's script exports. */
export type CardAction = { readonly press: string; readonly action: string }

type Drawn = {
  readonly pairingId: string
  readonly module: string
  /** Keeps what the person changes on the screen, or null when the phone keeps none of it. */
  readonly kept: KeptWrites | null
  /** The data of the module that the home sent for the screen, without what the phone keeps. */
  readonly seen: Map<string, { readonly value?: unknown }>
  /** Set once the person left the screen, which may still save something. */
  leaving: (() => void) | null
  ready: boolean
  open: OpenCard | null
  readonly wants: Array<ReadonlyArray<string>>
}

let named = 0

/** A screen that the person left is let go once it saved nothing more for this long. */
const leavesAfterMs = 1000

/** Names one drawing of a card in the native view. */
export const cardInstance = (pairingId: string) => `${pairingId} ${++named}`

/** The module cards that native views on this phone draw. */
export const tileCards = (
  tile: () => Omit<AttnTileView, 'addListener'>,
  keeperOf: (pairingId: string, module: string) => KeptWrites | null,
  save: (
    pairingId: string,
    write: { readonly module: string; readonly path: ReadonlyArray<string>; readonly value?: unknown },
  ) => Promise<WriteOutcome>,
  later = (run: () => void, ms: number) => {
    const timer = setTimeout(run, ms)
    return () => clearTimeout(timer)
  },
) => {
  const drawn = new Map<string, Drawn>()
  const acted = new Set<string>()

  const forget = (instance: string) => {
    drawn.delete(instance)
    tile().forget(instance)
  }
  const leave = (instance: string, drawing: Drawn) => {
    drawing.leaving?.()
    drawing.leaving = later(() => forget(instance), leavesAfterMs)
  }
  const answer = (instance: string, how: CardAnswer) => {
    if (drawn.has(instance)) tile().answer(instance, JSON.stringify(how))
  }
  /** Keeps what a screen saves, or says that the phone cannot. */
  const keep = (instance: string, path: ReadonlyArray<string>, value: unknown): boolean => {
    const drawing = drawn.get(instance)
    if (!drawing?.kept?.takes(path, value)) return false
    try {
      drawing.kept.write(path, value, valueIn(drawing.seen, [drawing.module, ...path]))
      return true
    } catch (error) {
      console.error('attn could not keep a change on this phone', error)
      return false
    }
  }

  return {
    keep,
    isOpen: (instance: string) => drawn.get(instance)?.leaving === null,
    /** Shows every screen of a module what became of a change that the phone kept. */
    show: (pairingId: string, fed: Fed) => {
      for (const [instance, drawing] of drawn)
        if (drawing.pairingId === pairingId && drawing.module === fed.module && drawing.ready)
          tile().feed(instance, JSON.stringify(fed))
    },
    /** Keeps what a hidden screen saves, or has the home save it. */
    hiddenWrites: (instance: string, writes: string) => {
      const drawing = drawn.get(instance)
      if (drawing === undefined) return
      if (drawing.leaving !== null) leave(instance, drawing)
      for (const { id, ...write } of JSON.parse(writes) as ReadonlyArray<{
        readonly id: string
        readonly path: ReadonlyArray<string>
        readonly value?: unknown
      }>)
        if (keep(instance, write.path, write.value)) answer(instance, { id, outcome: 'ok' })
        else
          void save(drawing.pairingId, { module: drawing.module, ...write }).then(
            (how) => answer(instance, { id, ...how }),
            () => answer(instance, { id, outcome: 'unknown' }),
          )
    },
    draw: (pairingId: string, instance: string, card: CardOf, changes: boolean) => {
      const { module } = card
      const drawing: Drawn = {
        pairingId,
        module,
        kept: changes ? keeperOf(pairingId, module) : null,
        seen: new Map(),
        leaving: null,
        ready: false,
        open: null,
        wants: [],
      }
      drawn.set(instance, drawing)
      const { kept, seen } = drawing
      const see = ({ reset, changes: news, ...fed }: Fed) => {
        if (fed.module !== module) return
        if (reset) seen.clear()
        for (const change of news)
          if (change.value === undefined) seen.delete(keyOf(change.path))
          else seen.set(keyOf(change.path), change)
      }
      return {
        on: (link: Pick<Link, 'openCard'>, changed: (view: CardShown) => void) => {
          const open = link.openCard(card, {
            shown: changed,
            fed: (fed: Fed) => {
              if (kept !== null) see(fed)
              if (drawing.ready) tile().feed(instance, JSON.stringify(kept === null ? fed : kept.over(fed)))
            },
          })
          if (drawing.wants.length > 0) open.want(drawing.wants)
          drawing.open = open
          return () => {
            drawing.open = null
            open.close()
          }
        },
        done: () => leave(instance, drawing),
      }
    },
    feed: (instance: string) => {
      const drawing = drawn.get(instance)
      if (drawing === undefined) return
      drawing.ready = true
      drawing.open?.feedAll()
    },
    /** Asks the home for what the screen reads and the home withholds, again on each new connection. */
    want: (instance: string, wants: ReadonlyArray<ReadonlyArray<string>>) => {
      const drawing = drawn.get(instance)
      drawing?.wants.push(...wants)
      drawing?.open?.want(wants)
    },
    /** Has a screen do what the person pressed, only once for each press, however often the screen is drawn anew. */
    act: (instance: string, { press, action }: CardAction) => {
      if (!drawn.has(instance) || acted.has(press)) return
      acted.add(press)
      tile().act(instance, action)
    },
    answer,
  }
}
