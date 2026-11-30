import * as Mount from '@effect/ui/Mount'
import * as Native from '@effect/ui-native/Native'
import type { NativeNode } from '@effect/ui-native/NativeHost'
import type { OpenTerminal, TerminalSink } from 'attn-phone-core/link'
import type { TerminalKey } from 'attn-phone-core/terminal/keys'
import { Effect, Queue, Schema, Stream } from 'effect'
import { Phone } from '../Phone'
import { bytesToBase64, type FromPage, type ToPage } from './bridge'
import { allowWebViewLoad, deliverWebViewMessage, listenToWebView } from '../webViewMessages'
import { terminalPage } from './page.generated'

const Size = { cols: Schema.Finite, rows: Schema.Finite }

const FromPage: Schema.Codec<FromPage> = Schema.Union([
  Schema.Struct({ t: Schema.Literal('open'), ...Size }),
  Schema.Struct({ t: Schema.Literal('resize'), ...Size }),
  Schema.Struct({ t: Schema.Literal('input'), data: Schema.String }),
  Schema.Struct({ t: Schema.Literal('grant'), bytes: Schema.Finite }),
  Schema.Struct({ t: Schema.Literal('status'), text: Schema.String }),
  Schema.Struct({ t: Schema.Literal('tap') }),
])

const decodeFromPage = Schema.decodeUnknownOption(Schema.fromJsonString(FromPage))

const webView = Native.defineView(() => new Native.Element<any, never, {}, 'webview'>('webview'), {
  viewName: 'RNCWebView',
  defaults: {
    messagingEnabled: true,
    javaScriptEnabled: true,
    scrollEnabled: false,
    bounces: false,
    overScrollMode: 'never',
    textInteractionEnabled: false,
    keyboardDisplayRequiresUserAction: true,
    hideKeyboardAccessoryView: true,
    newSource: { html: terminalPage },
  },
  events: {
    topMessage: (node, payload: { data?: string }) =>
      deliverWebViewMessage(node.props['messagingModuleName'], payload?.data),
    topShouldStartLoadWithRequest: (_, payload: { lockIdentifier?: unknown }) => allowWebViewLoad(payload),
  },
})

export const islandName = (pairingId: string, terminalId: string) =>
  `attn-terminal:${pairingId}/${terminalId}`

export const TerminalWebView = (pairingId: string, terminalId: string) =>
  webView.prop('messagingModuleName', islandName(pairingId, terminalId))

export type IslandEvent =
  | { readonly _tag: 'Status'; readonly text: string }
  | { readonly _tag: 'Tapped' }
  | { readonly _tag: 'NotSent' }

let pressing: ((key: TerminalKey) => void) | null = null

export const pressKey = (key: TerminalKey) => pressing?.(key)

export const TerminalIsland = Mount.makeStream(
  'TerminalIsland',
  {
    args: {
      pairingId: Schema.String,
      terminalId: Schema.String,
      scrollToBottom: Schema.NullOr(Schema.String),
    },
  },
  (node: NativeNode, { pairingId, terminalId, scrollToBottom }) =>
    Stream.callback<IslandEvent, never, Native.Host | Phone>((queue) =>
      Effect.gen(function* () {
        const host = yield* Native.Host
        const phone = yield* Phone
        const name = islandName(pairingId, terminalId)
        const post = (message: ToPage) => host.command(node, 'postMessage', [JSON.stringify(message)])
        const emit = (event: IslandEvent) => Queue.offerUnsafe(queue, event)
        let open: OpenTerminal | null = null
        const sink: TerminalSink = {
          screen: (screen, ansi) => post({ t: 'screen', screen: { ...screen, ansi: bytesToBase64(ansi) } }),
          output: (data) => post({ t: 'output', data: bytesToBase64(data) }),
          resized: (cols, rows) => post({ t: 'resized', cols, rows }),
          ended: () => post({ t: 'ended' }),
          failed: (message) => post({ t: 'failed', message }),
        }
        const fromPage = (data: string) => {
          const message = decodeFromPage(data)
          if (message._tag === 'None') return
          const { value } = message
          switch (value.t) {
            case 'open':
              open?.close()
              open = phone.attachTerminal(pairingId, terminalId, { cols: value.cols, rows: value.rows }, sink)
              post({ t: 'scrollToBottom', input: scrollToBottom })
              return
            case 'resize':
              return open?.resize({ cols: value.cols, rows: value.rows })
            case 'input':
              if (!(open?.input(value.data) ?? false)) emit({ _tag: 'NotSent' })
              return
            case 'grant':
              return open?.grant(value.bytes)
            case 'status':
              return emit({ _tag: 'Status', text: value.text })
            case 'tap':
              return emit({ _tag: 'Tapped' })
          }
        }
        const press = (key: TerminalKey) => post({ t: 'key', key })
        yield* Effect.acquireRelease(
          Effect.sync(() => {
            pressing = press
            return listenToWebView(name, fromPage)
          }),
          (stopListening) =>
            Effect.sync(() => {
              stopListening()
              if (pressing === press) pressing = null
              open?.close()
            }),
        )
        return yield* Effect.never
      }),
    ),
)
