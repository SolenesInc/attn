import type { TerminalScreen } from 'attn-phone-core/homeGateway/generated'
import type { Target } from 'attn-phone-core/mentions'
import type { Tapped } from 'attn-phone-core/sessionFiles'
import type { TerminalKey } from 'attn-phone-core/terminal/keys'

export type ToPage =
  | { readonly t: 'screen'; readonly screen: TerminalScreen }
  | { readonly t: 'output'; readonly data: string }
  | { readonly t: 'resized'; readonly cols: number; readonly rows: number }
  | { readonly t: 'ended' }
  | { readonly t: 'failed'; readonly message: string }
  | { readonly t: 'key'; readonly key: TerminalKey }
  | { readonly t: 'scrollToBottom'; readonly input: string | null }

/** The text that a finger touched, in points of the page. */
export type TouchedAt = { readonly x: number; readonly top: number; readonly bottom: number }

export type FromPage =
  | { readonly t: 'open'; readonly cols: number; readonly rows: number }
  | { readonly t: 'resize'; readonly cols: number; readonly rows: number }
  | { readonly t: 'input'; readonly data: string }
  | { readonly t: 'grant'; readonly bytes: number }
  | { readonly t: 'status'; readonly text: string }
  | {
      readonly t: 'tap'
      readonly near: Tapped
      /** The words under the tap that may name a seed or a session, the one that wins first. */
      readonly named: { readonly words: ReadonlyArray<string>; readonly at: TouchedAt } | null
    }
  | {
      readonly t: 'reference'
      readonly target: Target
      readonly held: boolean
      readonly at: TouchedAt
    }
  | { readonly t: 'link'; readonly url: string }

const chunk = 0x2000

export const bytesToBase64 = (bytes: Uint8Array): string => {
  let binary = ''
  for (let at = 0; at < bytes.length; at += chunk) {
    binary += String.fromCharCode(...bytes.subarray(at, at + chunk))
  }
  return btoa(binary)
}

export const base64ToBytes = (text: string): Uint8Array => {
  const binary = atob(text)
  const bytes = new Uint8Array(binary.length)
  for (let at = 0; at < binary.length; at++) bytes[at] = binary.charCodeAt(at)
  return bytes
}
