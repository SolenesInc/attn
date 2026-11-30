import { ed25519 } from '@noble/curves/ed25519.js'
import { hkdf } from '@noble/hashes/hkdf.js'
import { sha256 } from '@noble/hashes/sha2.js'
import { toBase32 } from './bytes'

export type PhoneKeySecrets = {
  readonly signSecret: Uint8Array
  readonly noiseSecret: Uint8Array
}

export type PhoneKeys = {
  readonly signSecret: Uint8Array
  readonly signPub: Uint8Array
  readonly noiseSecret: Uint8Array
  readonly id: string
  readonly name: string
}

export const randomPhoneKeySecrets = (): PhoneKeySecrets => ({
  signSecret: ed25519.utils.randomSecretKey(),
  noiseSecret: globalThis.crypto.getRandomValues(new Uint8Array(32)),
})

export const phoneKeysFromSecrets = (
  signSecret: Uint8Array,
  noiseSecret: Uint8Array,
  name: string,
): PhoneKeys => {
  const signPub = ed25519.getPublicKey(signSecret)
  return {
    signSecret,
    signPub,
    noiseSecret,
    id: toBase32(sha256(signPub).subarray(0, 16)),
    name,
  }
}

export const signChallenge = (keys: PhoneKeys, homeId: string, nonce: Uint8Array): Uint8Array => {
  const prefix = new TextEncoder().encode(`attn-cloud/v1 auth device\n${homeId}\n`)
  const message = new Uint8Array(prefix.length + nonce.length)
  message.set(prefix)
  message.set(nonce, prefix.length)
  return ed25519.sign(message, keys.signSecret)
}

export const relayToken = (qrSecret: Uint8Array): Uint8Array =>
  hkdf(sha256, qrSecret, undefined, new TextEncoder().encode('attn-cloud/v1 relay token'), 32)
