import { readFileSync } from 'node:fs'
import { hexToBytes, bytesToHex } from '@noble/hashes/utils.js'
import { describe, expect, it } from 'vitest'
import { HandshakeKind, startHandshake, type InitiatorConfig } from './noise'
import * as nobleCrypto from './test/nobleCrypto'

type Vector = {
  name: string
  kind: number
  home_static_public: string
  device_static_private: string
  device_ephemeral_private: string
  device_mlkem_seed?: string
  device_sign_pub: string
  qr_secret?: string
  first_payload: string
  device_first_frame: string
  home_reply: string
  device_to_home_plaintext: string
  device_to_home: string
  home_to_device_plaintext: string
  home_to_device: string
}

const phoneKinds: ReadonlyArray<number> = Object.values(HandshakeKind)
const vectors: Array<Vector> = JSON.parse(
  readFileSync(new URL('../../../internal/cloudlink/testdata/noise_vectors.json', import.meta.url), 'utf8'),
).filter((vector: Vector) => phoneKinds.includes(vector.kind))
const text = new TextEncoder()

const configOf = (vector: Vector): InitiatorConfig => ({
  kind: vector.kind === HandshakeKind.pair ? HandshakeKind.pair : HandshakeKind.paired,
  staticPrivate: hexToBytes(vector.device_static_private),
  homeStaticPublic: hexToBytes(vector.home_static_public),
  phoneSignPub: hexToBytes(vector.device_sign_pub),
  ...(vector.qr_secret ? { qrSecret: hexToBytes(vector.qr_secret) } : {}),
  ephemeralPrivate: hexToBytes(vector.device_ephemeral_private),
  mlkemSeed: hexToBytes(vector.device_mlkem_seed!),
})

const claimOf = (vector: Vector): Record<string, string> => {
  const { mlkem_ek: _, ...claim } = JSON.parse(vector.first_payload)
  return claim
}

describe('the Noise initiator speaks the home responder vectors', () => {
  it('covers both kinds a phone sends', () => {
    expect(vectors.map((vector) => vector.kind).toSorted()).toEqual([...phoneKinds].toSorted())
  })

  it.each(vectors.map((vector) => [vector.name, vector] as const))('%s', async (_, vector) => {
    const { firstFrame, finish } = await startHandshake(nobleCrypto, configOf(vector), claimOf(vector))
    expect(bytesToHex(firstFrame)).toBe(vector.device_first_frame)

    const transport = await finish(hexToBytes(vector.home_reply))
    expect(bytesToHex(await transport.send.encrypt(text.encode(vector.device_to_home_plaintext)))).toBe(
      vector.device_to_home,
    )
    expect(new TextDecoder().decode(await transport.recv.decrypt(hexToBytes(vector.home_to_device)))).toBe(
      vector.home_to_device_plaintext,
    )
  })

  it('refuses a home reply forged without the pairing secret', async () => {
    const vector = vectors.find((each) => each.kind === HandshakeKind.pair)!
    const { finish } = await startHandshake(
      nobleCrypto,
      { ...configOf(vector), qrSecret: new Uint8Array(32).fill(7) },
      claimOf(vector),
    )
    await expect(finish(hexToBytes(vector.home_reply))).rejects.toThrow(/invalid tag/)
  })

  it.each(vectors.map((vector) => [vector.name, vector] as const))(
    'refuses a reply whose ML-KEM ciphertext was tampered with: %s',
    async (_, vector) => {
      const { finish } = await startHandshake(nobleCrypto, configOf(vector), claimOf(vector))
      const reply = hexToBytes(vector.home_reply)
      reply[100]! ^= 1
      await expect(finish(reply)).rejects.toThrow(/invalid tag/)
    },
  )
})
