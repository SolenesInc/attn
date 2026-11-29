import { Capacitor, registerPlugin } from '@capacitor/core'
import { ed25519 } from '@noble/curves/ed25519.js'
import { fromBase64Url, toBase64Url } from 'attn-phone-core/bytes'
import { phoneKeysFromSecrets, type PhoneKeys } from 'attn-phone-core/phoneKeys'

type KeychainPlugin = {
  get(options: { key: string }): Promise<{ value?: string }>
  set(options: { key: string; value: string }): Promise<void>
}

const Keychain = registerPlugin<KeychainPlugin>('Keychain', {
  web: () => ({
    get: async ({ key }: { key: string }) => {
      const value = localStorage.getItem(`attn-keychain:${key}`)
      return value === null ? {} : { value }
    },
    set: async ({ key, value }: { key: string; value: string }) => {
      localStorage.setItem(`attn-keychain:${key}`, value)
    },
  }),
})

const keychainKey = 'device-keys'

const fromSecrets = (signSecret: Uint8Array, noiseSecret: Uint8Array): PhoneKeys =>
  phoneKeysFromSecrets(signSecret, noiseSecret, Capacitor.getPlatform() === 'ios' ? 'iPhone' : 'Browser')

let loading: Promise<PhoneKeys> | undefined

export const phoneKeys = (): Promise<PhoneKeys> =>
  (loading ??= loadOrCreate().catch((error: unknown) => {
    loading = undefined
    throw error
  }))

const loadOrCreate = async (): Promise<PhoneKeys> => {
  const stored = await Keychain.get({ key: keychainKey })
  if (stored.value) {
    const { sign, noise } = JSON.parse(stored.value) as { sign: string; noise: string }
    return fromSecrets(fromBase64Url(sign), fromBase64Url(noise))
  }
  const signSecret = ed25519.utils.randomSecretKey()
  const noiseSecret = crypto.getRandomValues(new Uint8Array(32))
  await Keychain.set({
    key: keychainKey,
    value: JSON.stringify({ sign: toBase64Url(signSecret), noise: toBase64Url(noiseSecret) }),
  })
  return fromSecrets(signSecret, noiseSecret)
}
