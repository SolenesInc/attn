import { readFileSync } from 'node:fs'
import { chacha20poly1305 } from '@noble/ciphers/chacha.js'
import { x25519 } from '@noble/curves/ed25519.js'
import { hexToBytes } from '@noble/hashes/utils.js'
import { afterEach, assert, describe, it, vi } from '@effect/vitest'
import { toBase64Url } from 'attn-phone-core/bytes'
import { pairingId, type Pairing } from 'attn-phone-core/pairing'
import type { PushToken } from 'attn-phone-core/push'
import { FakeCloudRelay, socketsOf } from 'attn-phone-core/test/fakeCloudRelay'
import { Effect } from 'effect'
import * as TurboModuleRegistry from 'react-native/Libraries/TurboModule/TurboModuleRegistry'
import type { NativeInlineReply } from './native'
import { Phone, handleInlineReply, inlineReplyTaskKey, installInlineReplyHandler } from './Phone'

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

const makeInlineReply = (overrides: Partial<NativeInlineReply> = {}): NativeInlineReply => ({
  reply_id: 'reply-1',
  notification_id: 'home/a:a-1',
  home_id: 'home',
  profile_id: 'p',
  session_id: 's-1',
  ask_id: 'a-1',
  action_kind: 'ask_choice',
  question_key: 'q1',
  choice: 'Yes',
  call: '',
  patterns: '',
  text: '',
  title: 'Fix auth',
  ...overrides,
})

const stubInlineModules = (
  keychain: Map<string, string>,
  completed: Array<{ replyId: string; status: string; message: string }>,
  options: { useGetPairings?: boolean } = {},
) =>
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
        ...(options.useGetPairings
          ? {
              getPairings: async () => {
                const stored = keychain.get('ios-pairings')
                return stored === undefined ? [] : [stored]
              },
            }
          : {}),
      },
      AttnPush: {
        completeInlineReply: async (replyId: string, status: string, message: string) => {
          completed.push({ replyId, status, message })
        },
      },
    },
  })

describe('background inline notification replies', () => {
  afterEach(() => {
    vi.restoreAllMocks()
    vi.unstubAllGlobals()
  })

  it('sends ask_answer or ask_dismiss over a one-shot link, completes native with ok or gone, and reads iOS getPairings', async () => {
    const cloudRelay = new FakeCloudRelay()
    cloudRelay.pushKey = { id: 'AAECAwQFBgc', key: toBase64Url(new Uint8Array(32).fill(5)) }
    cloudRelay.onCommand = (socket, message) => {
      if (message.cmd === 'ask_answer' || message.cmd === 'ask_dismiss') {
        socket.toPhone({
          event: `${message.cmd}_result`,
          request_id: message.request_id,
          ask_id: message.ask_id,
          ...(message.ask_id === 'a-gone'
            ? { error: 'this ask was already answered or withdrawn', gone: true }
            : {}),
        })
      }
    }
    vi.stubGlobal('WebSocket', socketsOf(cloudRelay))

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
    const keychain = new Map<string, string>([
      ['ios-pairings', JSON.stringify([pairing])],
      [
        'device-keys',
        JSON.stringify({
          sign: toBase64Url(signSecret),
          noise: toBase64Url(x25519.utils.randomSecretKey()),
        }),
      ],
    ])
    const completed: Array<{ replyId: string; status: string; message: string }> = []
    stubInlineModules(keychain, completed, { useGetPairings: true })

    const ok = await handleInlineReply(makeInlineReply())
    assert.deepStrictEqual(ok, { status: 'ok' })
    await handleInlineReply(makeInlineReply())
    assert.deepStrictEqual(
      cloudRelay.commands.filter(({ cmd }) => cmd === 'ask_answer').map(({ request_id }) => request_id),
      ['reply-1', 'reply-1'],
      'a reply the system delivers twice goes out under one request ID',
    )
    completed.length = 1
    const gone = await handleInlineReply(makeInlineReply({ reply_id: 'reply-2', ask_id: 'a-gone' }))
    assert.deepStrictEqual(gone, {
      status: 'gone',
      message: 'this ask was already answered or withdrawn',
    })
    const dismissed = await handleInlineReply(
      makeInlineReply({ reply_id: 'reply-3', action_kind: 'ask_dismiss', question_key: '', choice: '' }),
    )
    assert.deepStrictEqual(dismissed, { status: 'ok' })
    assert.deepStrictEqual(completed, [
      { replyId: 'reply-1', status: 'ok', message: '' },
      { replyId: 'reply-2', status: 'gone', message: 'this ask was already answered or withdrawn' },
      { replyId: 'reply-3', status: 'ok', message: '' },
    ])
    assert.strictEqual(
      cloudRelay.sockets.every((socket) => socket.closed),
      true,
    )
    assert.deepStrictEqual(JSON.parse(keychain.get('push-keys') ?? '{}'), {
      AAECAwQFBgc: { key: cloudRelay.pushKey.key, pairing: pairing.id },
    })
  })

  it("answers a chat's approval notification with chat_approve: Now, Always with the shown patterns, Refuse with and without words", async () => {
    const cloudRelay = new FakeCloudRelay()
    cloudRelay.onCommand = (socket, message) => {
      if (message.cmd === 'chat_approve') {
        socket.toPhone({
          event: 'chat_approve_result',
          request_id: message.request_id,
          ...(message.call === 'call-gone' ? { error: 'call call-gone waits on no answer' } : {}),
        })
      }
    }
    vi.stubGlobal('WebSocket', socketsOf(cloudRelay))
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
    const keychain = new Map<string, string>([
      ['pairings', JSON.stringify([pairing])],
      [
        'device-keys',
        JSON.stringify({
          sign: toBase64Url(signSecret),
          noise: toBase64Url(x25519.utils.randomSecretKey()),
        }),
      ],
    ])
    const completed: Array<{ replyId: string; status: string; message: string }> = []
    stubInlineModules(keychain, completed)
    const approval = (overrides: Partial<NativeInlineReply>) =>
      makeInlineReply({
        notification_id: 'home/s:s-1',
        ask_id: '',
        question_key: '',
        action_kind: 'approval',
        call: 'call-1',
        patterns: JSON.stringify(['git push *']),
        ...overrides,
      })

    assert.deepStrictEqual(await handleInlineReply(approval({ reply_id: 'now', choice: 'now' })), {
      status: 'ok',
    })
    assert.deepStrictEqual(await handleInlineReply(approval({ reply_id: 'always', choice: 'always' })), {
      status: 'ok',
    })
    assert.deepStrictEqual(
      await handleInlineReply(
        approval({
          reply_id: 'always-tool',
          choice: 'always',
          call: 'call-edit',
          patterns: JSON.stringify(['']),
        }),
      ),
      { status: 'ok' },
    )
    assert.deepStrictEqual(
      await handleInlineReply(
        approval({ reply_id: 'refuse-words', choice: 'refuse', text: '  use make clean ' }),
      ),
      { status: 'ok' },
    )
    assert.deepStrictEqual(
      await handleInlineReply(approval({ reply_id: 'refuse', choice: 'refuse', text: '' })),
      {
        status: 'ok',
      },
    )
    assert.deepStrictEqual(
      await handleInlineReply(approval({ reply_id: 'gone', choice: 'now', call: 'call-gone' })),
      { status: 'error', message: 'call call-gone waits on no answer' },
    )
    assert.deepStrictEqual(
      cloudRelay.commands
        .filter((c) => c.cmd === 'chat_approve')
        .map(({ request_id, ...command }): Record<string, unknown> => ({
          ...command,
          sent: typeof request_id,
        })),
      [
        { cmd: 'chat_approve', session_id: 's-1', call: 'call-1', choice: 'now', sent: 'string' },
        {
          cmd: 'chat_approve',
          session_id: 's-1',
          call: 'call-1',
          choice: 'always',
          patterns: ['git push *'],
          sent: 'string',
        },
        {
          cmd: 'chat_approve',
          session_id: 's-1',
          call: 'call-edit',
          choice: 'always',
          patterns: [''],
          sent: 'string',
        },
        {
          cmd: 'chat_approve',
          session_id: 's-1',
          call: 'call-1',
          choice: 'refuse',
          words: 'use make clean',
          sent: 'string',
        },
        { cmd: 'chat_approve', session_id: 's-1', call: 'call-1', choice: 'refuse', sent: 'string' },
        { cmd: 'chat_approve', session_id: 's-1', call: 'call-gone', choice: 'now', sent: 'string' },
      ],
    )
    assert.deepStrictEqual(completed, [
      { replyId: 'now', status: 'ok', message: '' },
      { replyId: 'always', status: 'ok', message: '' },
      { replyId: 'always-tool', status: 'ok', message: '' },
      { replyId: 'refuse-words', status: 'ok', message: '' },
      { replyId: 'refuse', status: 'ok', message: '' },
      { replyId: 'gone', status: 'error', message: 'call call-gone waits on no answer' },
    ])
  })

  it('refuses an Always that carries no patterns and an approval with no call without opening a socket', async () => {
    const cloudRelay = new FakeCloudRelay()
    vi.stubGlobal('WebSocket', socketsOf(cloudRelay))
    const completed: Array<{ replyId: string; status: string; message: string }> = []
    stubInlineModules(new Map(), completed)
    const approval = (overrides: Partial<NativeInlineReply>) =>
      makeInlineReply({ action_kind: 'approval', ask_id: '', question_key: '', call: 'call-1', ...overrides })

    assert.deepStrictEqual(await handleInlineReply(approval({ choice: 'always', patterns: '' })), {
      status: 'error',
      message: 'the notification offers no lasting choice',
    })
    assert.deepStrictEqual(await handleInlineReply(approval({ choice: 'now', call: '' })), {
      status: 'error',
      message: 'the notification is missing the call',
    })
    assert.strictEqual(cloudRelay.sockets.length, 0)
  })

  it('rejects empty text, unknown pairings, and missing keys without creating keys or opening a socket', async () => {
    const cloudRelay = new FakeCloudRelay()
    vi.stubGlobal('WebSocket', socketsOf(cloudRelay))
    const keychain = new Map<string, string>()
    const completed: Array<{ replyId: string; status: string; message: string }> = []
    stubInlineModules(keychain, completed)

    const empty = await handleInlineReply(
      makeInlineReply({ reply_id: 'r-empty', action_kind: 'waiting_text', text: '   ' }),
    )
    assert.strictEqual(empty.status, 'error')

    const unpaired = await handleInlineReply(
      makeInlineReply({ reply_id: 'r-unpaired', action_kind: 'waiting_text', text: 'hi' }),
    )
    assert.strictEqual(unpaired.status, 'error')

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
    keychain.set('pairings', JSON.stringify([pairing]))
    const noKeys = await handleInlineReply(
      makeInlineReply({ reply_id: 'r-nokeys', action_kind: 'waiting_text', text: 'hi' }),
    )
    assert.strictEqual(noKeys.status, 'error')
    assert.strictEqual(keychain.has('device-keys'), false)
    assert.strictEqual(cloudRelay.sockets.length, 0)
    assert.deepStrictEqual(
      completed.map((entry) => [entry.replyId, entry.status]),
      [
        ['r-empty', 'error'],
        ['r-unpaired', 'error'],
        ['r-nokeys', 'error'],
      ],
    )
  })

  it('wires pending replies, live onInlineReply events, and Android HeadlessJs AppRegistry tasks', async () => {
    const seen: Array<string> = []
    const finished: Array<number> = []
    let registeredAppRegistry:
      { startHeadlessTask: (taskId: number, taskKey: string, data: unknown) => void } | undefined
    let liveListener: ((event: NativeInlineReply) => void) | undefined
    let removed = false

    vi.stubGlobal('RN$registerCallableModule', (name: string, factory: () => object) => {
      if (name === 'AppRegistry') {
        registeredAppRegistry = factory() as typeof registeredAppRegistry
      }
    })
    vi.spyOn(TurboModuleRegistry, 'get').mockImplementation(((name: string) =>
      name === 'HeadlessJsTaskSupport'
        ? { notifyTaskFinished: (taskId: number) => finished.push(taskId) }
        : null) as typeof TurboModuleRegistry.get)
    vi.stubGlobal('expo', {
      modules: {
        AttnPush: {
          takePendingInlineReplies: () => [makeInlineReply({ reply_id: 'queued-1' })],
          addListener: (event: string, listener: (payload: NativeInlineReply) => void) => {
            if (event === 'onInlineReply') liveListener = listener
            return {
              remove: () => {
                removed = true
              },
            }
          },
        },
      },
    })

    const dispose = installInlineReplyHandler(async (reply) => {
      seen.push(reply.reply_id)
      return { status: 'ok' }
    })
    liveListener?.(makeInlineReply({ reply_id: 'live-1' }))
    registeredAppRegistry?.startHeadlessTask(41, 'OtherTask', {})
    registeredAppRegistry?.startHeadlessTask(
      42,
      inlineReplyTaskKey,
      makeInlineReply({ reply_id: 'headless-1' }),
    )
    await Promise.resolve()
    await Promise.resolve()

    assert.deepStrictEqual(seen, ['queued-1', 'live-1', 'headless-1'])
    assert.deepStrictEqual(finished, [41, 42])
    dispose()
    assert.strictEqual(removed, true)
  })
})
