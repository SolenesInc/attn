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

type Drawn = { ready: boolean; open: OpenCard | null }

let named = 0

/** Names one drawing of a card in the native view. */
export const cardInstance = (pairingId: string) => `${pairingId} ${++named}`

/** The module cards that native views on this phone draw. */
export const tileCards = (tile: () => AttnTileView) => {
  const drawn = new Map<string, Drawn>()

  return {
    draw: (instance: string, card: CardOf) => {
      const drawing: Drawn = { ready: false, open: null }
      drawn.set(instance, drawing)
      return {
        on: (link: Pick<Link, 'openCard'>, changed: (view: CardShown) => void) => {
          const open = link.openCard(card, {
            shown: changed,
            fed: (fed: Fed) => {
              if (drawing.ready) tile().feed(instance, JSON.stringify(fed))
            },
          })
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
    answer: (instance: string, answer: CardAnswer) => {
      if (drawn.has(instance)) tile().answer(instance, JSON.stringify(answer))
    },
  }
}
