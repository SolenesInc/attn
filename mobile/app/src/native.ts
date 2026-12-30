import type { NoiseCrypto } from 'attn-phone-core/noise'
import * as TurboModuleRegistry from 'react-native/Libraries/TurboModule/TurboModuleRegistry'

type AttnCrypto = {
  readonly randomBytes: (count: number) => Uint8Array
  readonly x25519PublicKey: (privateKey: Uint8Array) => Uint8Array
  readonly x25519SharedSecret: (privateKey: Uint8Array, publicKey: Uint8Array) => Uint8Array
  readonly seal: (key: Uint8Array, nonce: Uint8Array, ad: Uint8Array, plaintext: Uint8Array) => Uint8Array
  readonly open: (key: Uint8Array, nonce: Uint8Array, ad: Uint8Array, sealed: Uint8Array) => Uint8Array
}

export type AttnKeychain = {
  readonly get: (key: string) => Promise<string | null>
  readonly set: (key: string, value: string) => Promise<void>
  readonly getPairings?: () => Promise<ReadonlyArray<string>>
  readonly setPairings?: (value: string) => Promise<void>
}

type ExpoClipboard = {
  readonly setStringAsync: (
    text: string,
    options: { readonly inputFormat?: 'plainText' | 'html' },
  ) => Promise<boolean>
}

type AttnScanner = {
  readonly scan: () => Promise<string | null | undefined>
}

type NativeSubscription = { readonly remove: () => void }

export type PushTarget =
  { readonly platform: 'fcm' } | { readonly platform: 'apns'; readonly environment: 'sandbox' | 'production' }

export type NativeTap = Readonly<Record<'home_id' | 'profile_id' | 'session_id' | 'ask_id' | 'call', string>>

export type NativeInlineReplyStatus = 'ok' | 'gone' | 'error'

export type NativeInlineReply = Readonly<
  Record<
    | 'reply_id'
    | 'notification_id'
    | 'home_id'
    | 'profile_id'
    | 'session_id'
    | 'ask_id'
    | 'action_kind'
    | 'question_key'
    | 'choice'
    | 'call'
    | 'patterns'
    | 'text'
    | 'title',
    string
  >
>

type AttnPush = {
  readonly target: () => Promise<PushTarget>
  readonly requestPermission: () => Promise<{ readonly granted: boolean }>
  readonly token: () => Promise<string>
  readonly launchTap: () => NativeTap | null
  readonly takePendingInlineReplies?: () => ReadonlyArray<NativeInlineReply>
  readonly completeInlineReply?: (
    replyId: string,
    status: NativeInlineReplyStatus,
    message: string,
  ) => Promise<void>
  readonly reconcile?: (homeId: string, profileId: string, activeIds: ReadonlyArray<string>) => Promise<void>
  readonly addListener: {
    (event: 'onToken', listener: (event: { readonly token: string }) => void): NativeSubscription
    (event: 'onTap', listener: (event: NativeTap) => void): NativeSubscription
    (event: 'onInlineReply', listener: (event: NativeInlineReply) => void): NativeSubscription
  }
}

class CodedError extends Error {
  constructor(
    readonly code: string,
    message: string,
  ) {
    super(message)
  }
}

type ExpoGlobal = {
  expo?: { modules?: Record<string, unknown>; __expo_app_identifier__?: string }
  ExpoModulesCore_CodedError?: typeof CodedError
}

const installedModule = <M>(name: string): M | undefined => {
  const global = globalThis as ExpoGlobal
  global.ExpoModulesCore_CodedError ??= CodedError
  if (global.expo === undefined) {
    TurboModuleRegistry.get<{ installModules: () => void }>('ExpoModulesCore')?.installModules()
    TurboModuleRegistry.get<{ getConstants: () => unknown }>('NativeUnimoduleProxy')?.getConstants()
  }
  return global.expo?.modules?.[name] as M | undefined
}

const expoModule = <M>(name: string): M => {
  const found = installedModule<M>(name)
  if (found === undefined) throw new Error(`this build of attn has no native module ${name}`)
  return found
}

export type AttnTileView = {
  readonly forget: (instance: string) => void
  readonly timing: (reps: number) => Promise<string>
  readonly feed: (instance: string, fed: string) => void
  /** Tells the screen how a command or write it asked for ended. */
  readonly answer: (instance: string, answer: string) => void
  /** Has the screen's script do something once it runs and has its data. */
  readonly act: (instance: string, action: string) => void
  readonly moduleTiming: (instance: string) => Promise<string | null>
  /** Hears what a hidden screen saves, whose React view may be gone. */
  readonly addListener: (
    event: 'hiddenWrites',
    listener: (event: { readonly instance: string; readonly writes: string }) => void,
  ) => NativeSubscription
}

export type PickMode = 'chat' | 'ask'

export type PickedFile = {
  readonly path: string
  readonly uri: string
  readonly name: string
  readonly size: number
  readonly mediaType: string
  readonly isImage: boolean
  readonly width?: number
  readonly height?: number
}

export type AttnFiles = {
  /** The size of a saved file, or -1. */
  readonly held: (path: string) => number
  readonly append: (path: string, bytes: Uint8Array) => void
  readonly rename: (path: string, to: string) => void
  readonly remove: (path: string) => void
  readonly uri: (path: string) => string
  readonly openedAt: (folder: string, at: number) => void
  readonly read: (path: string, atMost: number) => Promise<Uint8Array>
  /** Writes a draft whole, or removes it. Drafts stay until then, where the system does not clean up. */
  readonly keepDraft: (path: string, draft: string | null) => void
  readonly drafts: () => ReadonlyArray<string>
  /** Removes the files and drafts of every pairing but these, and each file last opened before a time. */
  readonly prune: (pairings: ReadonlyArray<string>, openedBefore: number) => Promise<void>
  /** Each answers false when this phone has nothing that shows the file. */
  readonly play: (path: string, mediaType: string) => Promise<boolean>
  readonly open: (path: string, mediaType: string) => Promise<boolean>
  readonly share: (path: string, mediaType: string) => Promise<void>
  readonly pickPhotos: (options: {
    readonly max?: number
    readonly mode: PickMode
  }) => Promise<ReadonlyArray<PickedFile>>
  readonly takePhoto: (options: { readonly mode: PickMode }) => Promise<PickedFile | null>
  readonly pickFiles: (options: {
    readonly max?: number
    readonly mode: PickMode
  }) => Promise<ReadonlyArray<PickedFile>>
  readonly pastePhoto: (options: { readonly mode: PickMode }) => Promise<PickedFile | null>
  readonly readUploadChunk: (path: string, offset: number, length: number) => Promise<string>
  readonly removeUpload: (path: string) => void
}

export const crypto = (): AttnCrypto => expoModule('AttnCrypto')
export const keychain = (): AttnKeychain => expoModule('AttnKeychain')
export const scanner = (): AttnScanner => expoModule('AttnScanner')
export const push = (): AttnPush | undefined => installedModule('AttnPush')
export const files = (): AttnFiles => expoModule('AttnFiles')
export const clipboard = (): ExpoClipboard => expoModule('ExpoClipboard')
export const tileView = (): AttnTileView => expoModule('AttnTileView')

export const viewName = (module: string) => {
  expoModule(module)
  const app = (globalThis as ExpoGlobal).expo?.__expo_app_identifier__
  return app ? `ViewManagerAdapter_${module}_${app}` : `ViewManagerAdapter_${module}`
}

export const noiseCrypto = (native: AttnCrypto): NoiseCrypto => ({
  x25519PublicKey: async (privateKey) => native.x25519PublicKey(privateKey),
  x25519SharedSecret: async (privateKey, publicKey) => native.x25519SharedSecret(privateKey, publicKey),
  seal: async (key, nonce, ad, plaintext) => native.seal(key, nonce, ad, plaintext),
  open: async (key, nonce, ad, sealed) => native.open(key, nonce, ad, sealed),
})

const hex = (bytes: Uint8Array) => Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('')

export const installWebCrypto = (native: AttnCrypto) => {
  const getRandomValues = <T extends ArrayBufferView | null>(array: T): T => {
    if (array !== null) {
      new Uint8Array(array.buffer, array.byteOffset, array.byteLength).set(
        native.randomBytes(array.byteLength),
      )
    }
    return array
  }
  const randomUUID = () => {
    const bytes = native.randomBytes(16)
    bytes[6] = (bytes[6]! & 0x0f) | 0x40
    bytes[8] = (bytes[8]! & 0x3f) | 0x80
    const text = hex(bytes)
    return `${text.slice(0, 8)}-${text.slice(8, 12)}-${text.slice(12, 16)}-${text.slice(16, 20)}-${text.slice(20)}` as const
  }
  const global = globalThis as { crypto?: object }
  global.crypto = { ...global.crypto, getRandomValues, randomUUID }
}

export const installArrayToSorted = () => {
  if (typeof Array.prototype.toSorted === 'function') return
  Object.defineProperty(Array.prototype, 'toSorted', {
    value<T>(this: ReadonlyArray<T>, compare?: (a: T, b: T) => number) {
      return this.slice().sort(compare)
    },
    writable: true,
    configurable: true,
  })
}
