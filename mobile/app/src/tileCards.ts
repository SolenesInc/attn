import type { Link } from 'attn-phone-core/link'
import type { CardOf, CardShown, Fed, OpenCard } from 'attn-phone-core/moduleCards'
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
  ready: boolean
  open: OpenCard | null
  readonly wants: Array<ReadonlyArray<string>>
}

let named = 0

/** Names one drawing of a card in the native view. */
export const cardInstance = (pairingId: string) => `${pairingId} ${++named}`

/** The module cards that native views on this phone draw. */
export const tileCards = (tile: () => AttnTileView) => {
  const drawn = new Map<string, Drawn>()
  const acted = new Set<string>()

  return {
    draw: (instance: string, card: CardOf) => {
      const drawing: Drawn = { ready: false, open: null, wants: [] }
      drawn.set(instance, drawing)
      return {
        on: (link: Pick<Link, 'openCard'>, changed: (view: CardShown) => void) => {
          const open = link.openCard(card, {
            shown: changed,
            fed: (fed: Fed) => {
              if (drawing.ready) tile().feed(instance, JSON.stringify(fed))
            },
          })
          if (drawing.wants.length > 0) open.want(drawing.wants)
          drawing.open = open
          return () => {
            drawing.open = null
            open.close()
          }
        },
        done: () => {
          drawn.delete(instance)
          tile().forget(instance)
        },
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
    answer: (instance: string, answer: CardAnswer) => {
      if (drawn.has(instance)) tile().answer(instance, JSON.stringify(answer))
    },
  }
}
