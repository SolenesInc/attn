import { Preferences } from '@capacitor/preferences'
import { Schema } from 'effect'
import { Pairing } from 'attn-phone-core/pairing'

const storageKey = 'pairings'
const StoredPairings = Schema.Array(Pairing)

export const loadPairings = async (): Promise<ReadonlyArray<Pairing>> => {
  const { value } = await Preferences.get({ key: storageKey })
  return value ? Schema.decodeUnknownSync(StoredPairings)(JSON.parse(value)) : []
}

export const savePairings = (pairings: ReadonlyArray<Pairing>): Promise<void> =>
  Preferences.set({ key: storageKey, value: JSON.stringify(pairings) })
