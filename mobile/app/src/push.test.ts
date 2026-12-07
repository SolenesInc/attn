import { readFileSync } from 'node:fs'
import { hexToBytes } from '@noble/hashes/utils.js'
import { afterEach, assert, describe, it, vi } from '@effect/vitest'
import { toBase64Url } from 'attn-phone-core/bytes'
import type { PushToken } from 'attn-phone-core/push'
import { Effect } from 'effect'
import { Phone } from './Phone'

type Signed = { message: string; signature: string }
type Vectors = {
  sign_seed: string
  sign_pub: string
  home_id: string
  push_token: string
  fcm_token: string
  signatures: { push_token: Signed; fcm_push_token: Signed }
}

const vectors: Vectors = JSON.parse(
  readFileSync(
    new URL('../../../internal/cloudlink/testdata/cloud_relay_vectors.json', import.meta.url),
    'utf8',
  ),
)

const signSecret = hexToBytes(vectors.sign_seed)

const services: Array<{
  service: string
  token: PushToken
  signed: Signed
  body: Record<string, string>
}> = [
  {
    service: 'apns',
    token: { platform: 'apns', environment: 'sandbox', token: vectors.push_token },
    signed: vectors.signatures.push_token,
    body: { platform: 'apns', environment: 'sandbox', token: vectors.push_token },
  },
  {
    service: 'fcm',
    token: { platform: 'fcm', token: vectors.fcm_token },
    signed: vectors.signatures.fcm_push_token,
    body: { platform: 'fcm', token: vectors.fcm_token },
  },
]

describe('the phone registers its push token as the Cloud Relay contract specifies', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  describe.each(services)('$service', ({ token, signed, body }) => {
    it.effect('posts the signed body to the push-token route', () =>
      Effect.gen(function* () {
        const deviceKeys = JSON.stringify({
          sign: toBase64Url(signSecret),
          noise: toBase64Url(new Uint8Array(32).fill(1)),
        })
        vi.stubGlobal('expo', {
          modules: {
            AttnCrypto: {},
            AttnKeychain: {
              get: async (key: string) => (key === 'device-keys' ? deviceKeys : null),
              set: async () => {},
            },
          },
        })
        const posted: Array<{ url: string; init: RequestInit }> = []
        vi.stubGlobal('fetch', async (url: string, init: RequestInit) => {
          posted.push({ url, init })
          return new Response('{}', { status: 200 })
        })

        yield* Effect.gen(function* () {
          const phone = yield* Phone
          yield* phone.registerPush({ cloud: 'https://cloud.example', homeId: vectors.home_id }, token)
        }).pipe(Effect.provide(Phone.layer))

        assert.strictEqual(posted.length, 1)
        const [{ url, init }] = posted as [(typeof posted)[number]]
        assert.strictEqual(url, `https://cloud.example/v1/homes/${vectors.home_id}/push-token`)
        assert.strictEqual(init.method, 'POST')
        assert.deepStrictEqual(init.headers, { 'content-type': 'application/json' })
        assert.deepStrictEqual(JSON.parse(String(init.body)), {
          device_sign_pub: vectors.sign_pub,
          ...body,
          sig: toBase64Url(hexToBytes(signed.signature)),
        })
      }),
    )
  })

  it.effect('forwards reconcilePush to AttnPush.reconcile and no-ops when absent', () =>
    Effect.gen(function* () {
      const calls: Array<{ homeId: string; profileId: string; activeIds: ReadonlyArray<string> }> = []
      vi.stubGlobal('expo', {
        modules: {
          AttnCrypto: {},
          AttnKeychain: { get: async () => null, set: async () => {} },
          AttnPush: {
            reconcile: async (homeId: string, profileId: string, activeIds: ReadonlyArray<string>) => {
              calls.push({ homeId, profileId, activeIds })
            },
          },
        },
      })
      yield* Effect.gen(function* () {
        const phone = yield* Phone
        yield* phone.reconcilePush('mac', 'p-1', ['s:1', 'a:a-1'])
      }).pipe(Effect.provide(Phone.layer))
      assert.deepStrictEqual(calls, [{ homeId: 'mac', profileId: 'p-1', activeIds: ['s:1', 'a:a-1'] }])

      vi.stubGlobal('expo', {
        modules: {
          AttnCrypto: {},
          AttnKeychain: { get: async () => null, set: async () => {} },
        },
      })
      yield* Effect.gen(function* () {
        const phone = yield* Phone
        yield* phone.reconcilePush('mac', 'p-1', [])
      }).pipe(Effect.provide(Phone.layer))
    }),
  )
})
