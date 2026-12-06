import { chacha20poly1305 } from '@noble/ciphers/chacha.js'
import { x25519 } from '@noble/curves/ed25519.js'
import { afterEach, assert, describe, it, vi } from '@effect/vitest'
import { toBase64Url } from 'attn-phone-core/bytes'
import { linkTarget, pairingId, type Pairing } from 'attn-phone-core/pairing'
import { FakeCloudRelay, socketsOf } from 'attn-phone-core/test/fakeCloudRelay'
import { Effect, Stream } from 'effect'
import { Phone } from './Phone'

const stubNativeModules = (keychain: Map<string, string>) =>
  vi.stubGlobal('expo', {
    modules: {
      AttnCrypto: {
        randomBytes: (count: number) => crypto.getRandomValues(new Uint8Array(count)),
        x25519PublicKey: (secret: Uint8Array) => x25519.getPublicKey(secret),
        x25519SharedSecret: (secret: Uint8Array, pub: Uint8Array) => x25519.getSharedSecret(secret, pub),
        seal: (key: Uint8Array, nonce: Uint8Array, ad: Uint8Array, plaintext: Uint8Array) =>
          chacha20poly1305(key, nonce, ad).encrypt(plaintext),
        open: (key: Uint8Array, nonce: Uint8Array, ad: Uint8Array, sealed: Uint8Array) =>
          chacha20poly1305(key, nonce, ad).decrypt(sealed),
      },
      AttnKeychain: {
        get: async (key: string) => keychain.get(key) ?? null,
        set: async (key: string, value: string) => {
          keychain.set(key, value)
        },
      },
    },
  })

describe('push keys', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it.effect(
    'the phone keeps the push key its home welcomes it with where the notification services read it, until it forgets the pairing',
    () =>
      Effect.gen(function* () {
        const cloudRelay = new FakeCloudRelay()
        cloudRelay.pushKey = { id: 'AAECAwQFBgc', key: toBase64Url(new Uint8Array(32).fill(7)) }
        vi.stubGlobal('WebSocket', socketsOf(cloudRelay))
        const keychain = new Map<string, string>()
        stubNativeModules(keychain)
        const pairing: Pairing = {
          id: pairingId('home', 'p'),
          cloud: 'https://cloud.example',
          homeId: 'home',
          homeNoisePub: toBase64Url(cloudRelay.homeNoisePub),
          homeName: 'Mac',
          profileId: 'p',
          profileName: 'personal',
          pairedAt: 0,
        }
        const pushKeys = () => JSON.parse(keychain.get('push-keys') ?? '{}')

        yield* Effect.gen(function* () {
          const phone = yield* Phone
          yield* phone.link(linkTarget(pairing)).pipe(
            Stream.filter((event) => event._tag === 'Welcomed'),
            Stream.take(1),
            Stream.runDrain,
          )
          yield* phone.savePairings([pairing])
          assert.deepStrictEqual(pushKeys(), {
            AAECAwQFBgc: { key: cloudRelay.pushKey!.key, pairing: pairing.id },
          })

          yield* phone.savePairings([])
          assert.deepStrictEqual(pushKeys(), {})
        }).pipe(Effect.provide(Phone.layer))
      }),
  )
})
