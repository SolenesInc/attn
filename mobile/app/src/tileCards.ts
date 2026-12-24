import type { Link } from 'attn-phone-core/link'
import type { CardOf, CardShown, Fed, OpenCard } from 'attn-phone-core/moduleCards'
import { MachineData, savedIn, type ModuleSave } from 'attn-phone-core/moduleData'
import { Schema } from 'effect'
import type { AttnKeychain, AttnTileView } from './native'

/** How a card draws now. A script also takes `kept`, the data this phone keeps for it, as the native view reads it. */
export type CardView =
  | Exclude<CardShown, { status: 'script' }>
  | (Extract<CardShown, { status: 'script' }> & { readonly kept: string })

export type CardAnswer = {
  readonly id: string
  readonly outcome: 'ok' | 'refused' | 'unknown'
  readonly reason?: string
  readonly result?: unknown
  /** Where this phone saved the picture that the script draws. */
  readonly file?: string
}

const StoredData = Schema.fromJsonString(Schema.Record(Schema.String, MachineData))
const storedKey = 'module-data'

type Drawn = { readonly pairingId: string; readonly module: string; ready: boolean; open: OpenCard | null }

let named = 0

/** Names one drawing of a card in the native view, and the pairing it is of. */
export const cardInstance = (pairingId: string) => `${pairingId} ${++named}`

const pairingOf = (instance: string) => instance.slice(0, instance.lastIndexOf(' '))

/** The module cards that native views on this phone draw, and what those keep on it by pairing. */
export const tileCards = (tile: () => AttnTileView, keychain: AttnKeychain) => {
  const drawn = new Map<string, Drawn>()
  let machineData: Readonly<Record<string, MachineData>> = {}
  let saving: Promise<void> = Promise.resolve()
  let loading: Promise<void> | undefined
  let listening = false

  const save = (data: typeof machineData) => {
    machineData = data
    saving = saving
      .then(() => keychain.set(storedKey, JSON.stringify(machineData)))
      .catch((error: unknown) => console.error('attn could not save what module cards keep', error))
  }
  const onSave = ({ instance, saves }: { readonly instance: string; readonly saves: string }) => {
    const pairingId = pairingOf(instance)
    const given = JSON.parse(saves) as ReadonlyArray<ModuleSave>
    save({ ...machineData, [pairingId]: savedIn(machineData[pairingId] ?? {}, given) })
    for (const [other, card] of drawn)
      if (other !== instance && card.ready && card.pairingId === pairingId)
        tile().feed(other, JSON.stringify({ saves: given }))
  }
  const load = async () => {
    const stored = await keychain.get(storedKey)
    if (stored !== null) machineData = Schema.decodeSync(StoredData)(stored)
  }

  return {
    /** Resolves once what cards keep on this phone is read. */
    ready: () => (loading ??= load()),
    draw: (pairingId: string, instance: string, card: CardOf) => {
      if (!listening) tile().addListener('onSave', onSave)
      listening = true
      const drawing: Drawn = { pairingId, module: card.module, ready: false, open: null }
      drawn.set(instance, drawing)
      return {
        on: (link: Pick<Link, 'openCard'>, changed: (view: CardView) => void) => {
          const open = link.openCard(card, {
            shown: (shown) => {
              if (shown.status !== 'script') return changed(shown)
              const saved = machineData[pairingId]?.[card.module] ?? {}
              changed({ ...shown, kept: JSON.stringify({ module: card.module, names: shown.keeps, saved }) })
            },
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
    keepOnly: (pairingIds: ReadonlyArray<string>) => {
      const kept = Object.entries(machineData).filter(([id]) => pairingIds.includes(id))
      if (kept.length < Object.keys(machineData).length) save(Object.fromEntries(kept))
    },
  }
}
