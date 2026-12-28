import './globals'
import { fromBase64Url } from 'attn-phone-core/bytes'
import type { NoiseCrypto } from 'attn-phone-core/noise'
import { phoneKeysFromSecrets } from 'attn-phone-core/phoneKeys'
import { openSharing, type RecentUse, type SharePairing, type Sharing } from 'attn-phone-core/share'

type Started = {
  readonly pairings: ReadonlyArray<SharePairing>
  readonly deviceKeys: string
  readonly recent: ReadonlyArray<RecentUse>
}

type Sent = {
  readonly agentId: string
  readonly text: string
  readonly files: ReadonlyArray<{ readonly name: string; readonly size: number }>
}

const noiseCrypto: NoiseCrypto = {
  x25519PublicKey: async (privateKey) => native.x25519PublicKey(privateKey),
  x25519SharedSecret: async (privateKey, publicKey) => native.x25519SharedSecret(privateKey, publicKey),
  seal: async (key, nonce, ad, plaintext) => native.seal(key, nonce, ad, plaintext),
  open: async (key, nonce, ad, sealed) => native.open(key, nonce, ad, sealed),
}

let sharing: Sharing | undefined

Object.assign(globalThis, {
  start: (json: string) => {
    const { pairings, deviceKeys, recent } = JSON.parse(json) as Started
    const { sign, noise } = JSON.parse(deviceKeys) as { readonly sign: string; readonly noise: string }
    const keys = phoneKeysFromSecrets(fromBase64Url(sign), fromBase64Url(noise), 'iPhone')
    sharing = openSharing(noiseCrypto, pairings, keys, recent, (view) => native.showed(JSON.stringify(view)))
  },
  send: (json: string) => {
    const { agentId, text, files } = JSON.parse(json) as Sent
    const shared = {
      agentId,
      text,
      files: files.map(({ name, size }, file) => ({
        name,
        size,
        readBase64: (offset: number, length: number) => native.readFile(file, offset, length),
      })),
    }
    void sharing?.send(shared, native.progressed).then((outcome) => native.ended(JSON.stringify(outcome)))
  },
  close: () => void (sharing?.close() ?? Promise.resolve()).then(native.closed),
})
