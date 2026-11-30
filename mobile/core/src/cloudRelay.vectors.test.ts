import { readFileSync } from 'node:fs'
import { ed25519, x25519 } from '@noble/curves/ed25519.js'
import { sha256 } from '@noble/hashes/sha2.js'
import { bytesToHex, hexToBytes } from '@noble/hashes/utils.js'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { toBase64Url } from './bytes'
import { pairWithHome, runLink, type LinkEvent } from './link'
import { relayToken, type PhoneKeys } from './phoneKeys'
import { pushTokenMessage, signPushToken } from './push'
import { FakeCloudRelay, FakeSocket, frame } from './test/fakeCloudRelay'
import * as nobleCrypto from './test/nobleCrypto'

type Signed = { message: string; signature: string }
type Vectors = {
  sign_seed: string
  sign_pub: string
  home_id: string
  push_token: string
  fcm_token: string
  relay_token: { qr_secret: string; token: string; token_hash: string }
  frames: ReadonlyArray<{ name: string; type: number; conn_id: number; payload: string; bytes: string }>
  signatures: { auth_device: Signed; push_token: Signed; fcm_push_token: Signed }
}

const vectors: Vectors = JSON.parse(
  readFileSync(
    new URL('../../../internal/cloudlink/testdata/cloud_relay_vectors.json', import.meta.url),
    'utf8',
  ),
)
const named = (name: string) => vectors.frames.find((each) => each.name === name)!
const wire = (name: string) => hexToBytes(named(name).bytes).buffer as ArrayBuffer

const signSecret = hexToBytes(vectors.sign_seed)
const keys: PhoneKeys = {
  signSecret,
  signPub: ed25519.getPublicKey(signSecret),
  noiseSecret: x25519.utils.randomSecretKey(),
  id: 'device',
  name: 'Test iPhone',
}

const home = {
  cloud: 'https://cloud.example',
  homeId: vectors.home_id,
  homeNoisePub: toBase64Url(x25519.getPublicKey(x25519.utils.randomSecretKey())),
  homeName: 'Mac',
  profileId: 'p',
}

class ScriptedSocket {
  static latest: ScriptedSocket
  binaryType = 'arraybuffer'
  onmessage?: (event: { data: ArrayBuffer | string }) => void
  onclose?: (event: { code: number }) => void
  readonly sent: Array<Uint8Array> = []
  constructor(readonly url: string) {
    ScriptedSocket.latest = this
  }
  send(data: Uint8Array | string) {
    if (typeof data !== 'string') this.sent.push(data)
  }
  close() {}
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval'] })
  vi.stubGlobal('WebSocket', ScriptedSocket)
})

afterEach(() => {
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

const deliver = async (name: string) => {
  ScriptedSocket.latest.onmessage?.({ data: wire(name) })
  await vi.advanceTimersByTimeAsync(1)
}

describe('the phone speaks the Cloud Relay contract vectors', () => {
  const events: Array<LinkEvent> = []
  let closeLink = () => {}

  beforeEach(() => {
    events.length = 0
    closeLink = runLink(nobleCrypto, home, keys, (event) => events.push(event)).close
  })

  afterEach(() => closeLink())

  it('dials the device route with its key', () => {
    expect(ScriptedSocket.latest.url).toBe(
      `wss://cloud.example/v1/homes/${vectors.home_id}/device?device_sign_pub=${vectors.sign_pub}`,
    )
  })

  it('answers the challenge with the signature the contract specifies', async () => {
    await deliver('challenge')
    expect(ScriptedSocket.latest.sent.map(bytesToHex)).toEqual([
      `010200000000${vectors.signatures.auth_device.signature}`,
    ])
  })

  it('takes its conn_id from ready, starts Noise on presence online, and sees presence offline', async () => {
    await deliver('ready_device')
    await deliver('presence_online')
    const [first] = ScriptedSocket.latest.sent
    expect(bytesToHex(first!.subarray(0, 6))).toBe('010500000007')

    await deliver('presence_offline')
    expect(events.map((event) => event._tag)).toContain('HomeOffline')
  })
})

describe('the phone signs push tokens as the Cloud Relay contract specifies', () => {
  it('signs APNs and FCM push tokens over the bytes the contract specifies', () => {
    const apns = { platform: 'apns' as const, environment: 'sandbox' as const, token: vectors.push_token }
    expect(bytesToHex(pushTokenMessage(vectors.home_id, vectors.sign_pub, apns))).toBe(
      vectors.signatures.push_token.message,
    )
    expect(bytesToHex(signPushToken(keys, vectors.home_id, apns))).toBe(
      vectors.signatures.push_token.signature,
    )

    const fcm = { platform: 'fcm' as const, token: vectors.fcm_token }
    expect(bytesToHex(pushTokenMessage(vectors.home_id, vectors.sign_pub, fcm))).toBe(
      vectors.signatures.fcm_push_token.message,
    )
    expect(bytesToHex(signPushToken(keys, vectors.home_id, fcm))).toBe(
      vectors.signatures.fcm_push_token.signature,
    )
  })
})

describe('the phone pairs with the relay token the contract specifies', () => {
  const pairing = { pairingId: 'p1', secret: hexToBytes(vectors.relay_token.qr_secret) }

  it('derives the token and its hash from the QR secret', () => {
    const token = relayToken(pairing.secret)
    expect(bytesToHex(token)).toBe(vectors.relay_token.token)
    expect(bytesToHex(sha256(token))).toBe(vectors.relay_token.token_hash)
  })

  it('sends the token after the signature only while pairing', async () => {
    const paired = pairWithHome(nobleCrypto, home, keys, pairing)
    paired.catch(() => {})
    await deliver('challenge')
    expect(ScriptedSocket.latest.sent.map(bytesToHex)).toEqual([
      `010200000000${vectors.signatures.auth_device.signature}${vectors.relay_token.token}`,
    ])
  })

  it('tells the person to show a new code when the Cloud Relay refuses it', async () => {
    const paired = pairWithHome(nobleCrypto, home, keys, pairing)
    ScriptedSocket.latest.onclose?.({ code: 4403 })
    await expect(paired).rejects.toThrow(
      'this pairing code no longer works; show a new one in Settings → Phones on Mac',
    )
  })
})

describe('the phone tests stand-in Cloud Relay speaks the Cloud Relay contract', () => {
  it.each(vectors.frames.map((each) => [each.name, each] as const))('%s', (_, vector) => {
    const bytes = new Uint8Array(frame(vector.type, vector.conn_id, hexToBytes(vector.payload)))
    expect(bytesToHex(bytes)).toBe(vector.bytes)
  })

  it('opens a device socket with challenge, then ready and presence online', async () => {
    const seen: Array<number> = []
    const socket = new FakeSocket(`wss://x/?device_sign_pub=${vectors.sign_pub}`, new FakeCloudRelay())
    socket.onmessage = ({ data }) => seen.push(new Uint8Array(data as ArrayBuffer)[1]!)
    await vi.advanceTimersByTimeAsync(0)
    socket.send(hexToBytes(named('auth').bytes))
    await vi.advanceTimersByTimeAsync(0)
    expect(seen).toEqual([named('challenge').type, named('ready_device').type, named('presence_online').type])
  })
})
