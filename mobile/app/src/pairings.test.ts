import { afterEach, assert, describe, it, vi } from '@effect/vitest'
import type { Pairing } from 'attn-phone-core/pairing'
import { Effect } from 'effect'
import { Phone } from './Phone'

const pairing = (homeId: string, profileName: string): Pairing => ({
  id: `${homeId}/default`,
  cloud: 'https://cloud.example',
  homeId,
  homeNoisePub: `${homeId}-noise`,
  homeName: homeId,
  profileId: 'default',
  profileName,
  pairedAt: 1,
})

const iPhoneStorage = (stored: { defaults?: ReadonlyArray<Pairing>; keychain?: ReadonlyArray<Pairing> }) => {
  const storage = {
    defaults: stored.defaults === undefined ? null : JSON.stringify(stored.defaults),
    keychain: stored.keychain === undefined ? null : JSON.stringify(stored.keychain),
    shareSheet: null as string | null,
    afterSettling: null as string | null,
  }
  vi.stubGlobal('expo', {
    modules: {
      AttnCrypto: {},
      AttnKeychain: {
        get: async (key: string) =>
          key === 'pairings' ? storage.keychain : key === 'after-settling' ? storage.afterSettling : null,
        set: async (key: string, value: string) => {
          if (key === 'share-pairings') storage.shareSheet = value
          if (key === 'after-settling') storage.afterSettling = value
        },
        getPairings: async () => [storage.defaults, storage.keychain].filter((list) => list !== null),
        setPairings: async (value: string) => {
          storage.defaults = value
          storage.keychain = null
        },
      },
    },
  })
  return storage
}

const withPhone = <A, E>(use: (phone: Phone['Service']) => Effect.Effect<A, E>) =>
  Effect.gen(function* () {
    return yield* use(yield* Phone)
  }).pipe(Effect.provide(Phone.layer))

describe('an iPhone keeps its pairings across every TestFlight build installed over another', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it.effect(
    'keeps the homes an early build paired and the homes the Capacitor build paired after a rollback',
    () =>
      Effect.gen(function* () {
        const storage = iPhoneStorage({
          keychain: [pairing('a', 'Default'), pairing('c', 'Old name')],
          defaults: [pairing('b', 'Default'), pairing('c', 'New name')],
        })
        const expected = [pairing('b', 'Default'), pairing('c', 'New name'), pairing('a', 'Default')]

        assert.deepStrictEqual(yield* withPhone((phone) => phone.loadPairings), expected)
        assert.deepStrictEqual(JSON.parse(storage.defaults ?? 'null'), expected)
        assert.strictEqual(storage.keychain, null)
      }),
  )

  it.effect('keeps a home forgotten after the upgrade forgotten', () =>
    Effect.gen(function* () {
      iPhoneStorage({ keychain: [pairing('a', 'Default')], defaults: [pairing('b', 'Default')] })

      const pairings = yield* withPhone((phone) =>
        Effect.gen(function* () {
          yield* phone.loadPairings
          yield* phone.savePairings([pairing('b', 'Default')])
          return yield* phone.loadPairings
        }),
      )

      assert.deepStrictEqual(pairings, [pairing('b', 'Default')])
    }),
  )

  it.effect('tells the share sheet, which cannot read them itself, the homes it is paired with now', () =>
    Effect.gen(function* () {
      const storage = iPhoneStorage({ defaults: [pairing('a', 'Default'), pairing('b', 'Default')] })
      yield* withPhone((phone) =>
        Effect.gen(function* () {
          const pairings = yield* phone.loadPairings
          assert.deepStrictEqual(JSON.parse(storage.shareSheet ?? 'null'), pairings)
          yield* phone.savePairings([pairing('b', 'Default')])
        }),
      )
      assert.deepStrictEqual(JSON.parse(storage.shareSheet ?? 'null'), [pairing('b', 'Default')])
    }),
  )
})

describe('the phone remembers where to go after an agent is settled', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it.effect(
    'opens the next agent until the user chooses the queue, which the next start of the app reads',
    () =>
      Effect.gen(function* () {
        iPhoneStorage({})
        assert.strictEqual(yield* withPhone((phone) => phone.keptAfterSettling), 'next')
        yield* withPhone((phone) => phone.keepAfterSettling('queue'))
        assert.strictEqual(yield* withPhone((phone) => phone.keptAfterSettling), 'queue')
      }),
  )
})
