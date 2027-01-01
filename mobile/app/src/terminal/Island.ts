import * as Mount from '@effect/ui/Mount'
import * as Native from '@effect/ui-native/Native'
import type { NativeNode } from '@effect/ui-native/NativeHost'
import type { OpenTerminal, TerminalRequest, TerminalSink } from 'attn-phone-core/link'
import type { Target } from 'attn-phone-core/mentions'
import type { Tapped } from 'attn-phone-core/sessionFiles'
import type { TerminalKey } from 'attn-phone-core/terminal/keys'
import { Effect, FiberSet, Queue, Schema, Stream } from 'effect'
import { Anchor, CopyTarget, TappedRows } from '../model'
import { OnScreen } from '../onScreen'
import { replyFailure } from '../Owner'
import { Phone } from '../Phone'
import { bytesToBase64, type FromPage, type ToPage } from './bridge'
import { allowWebViewLoad, deliverWebViewMessage, listenToWebView } from '../webViewMessages'
import { terminalPage } from './page.generated'

const Size = { cols: Schema.Finite, rows: Schema.Finite }

const TappedNames = Schema.NullOr(Schema.Struct({ words: Schema.Array(Schema.String), at: Anchor }))

const FromPage: Schema.Codec<FromPage> = Schema.Union([
  Schema.Struct({ t: Schema.Literal('open'), ...Size }),
  Schema.Struct({ t: Schema.Literal('resize'), ...Size }),
  Schema.Struct({ t: Schema.Literal('input'), data: Schema.String }),
  Schema.Struct({ t: Schema.Literal('grant'), bytes: Schema.Finite }),
  Schema.Struct({ t: Schema.Literal('status'), text: Schema.String }),
  Schema.Struct({ t: Schema.Literal('tap'), near: TappedRows, named: TappedNames }),
  Schema.Struct({ t: Schema.Literal('reference'), target: CopyTarget, held: Schema.Boolean, at: Anchor }),
  Schema.Struct({ t: Schema.Literal('link'), url: Schema.String }),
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
    textZoom: 100,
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

export const askCommandTerminalId = (askId: string, index: number) => `ask-command:${askId}:${index}`

export const TerminalWebView = (pairingId: string, terminalId: string) =>
  webView.prop('messagingModuleName', islandName(pairingId, terminalId))

export type IslandEvent =
  | { readonly _tag: 'Status'; readonly text: string }
  | { readonly _tag: 'Tapped'; readonly near: Tapped; readonly named: typeof TappedNames.Type }
  | {
      readonly _tag: 'Referenced'
      readonly target: Target
      readonly held: boolean
      readonly at: Anchor
    }
  | { readonly _tag: 'PressedLink'; readonly url: string }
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
      askCommand: Schema.NullOr(Schema.Struct({ askId: Schema.String, index: Schema.Finite })),
    },
  },
  (node: NativeNode, { pairingId, terminalId, scrollToBottom, askCommand }) =>
    Stream.callback<IslandEvent, never, Native.Host | Phone>((queue) =>
      Effect.gen(function* () {
        const host = yield* Native.Host
        const phone = yield* Phone
        const onScreen = yield* OnScreen
        const opens = yield* FiberSet.make()
        const runFork = yield* FiberSet.runtime(opens)<never>()
        const name = islandName(pairingId, terminalId)
        const post = (message: ToPage) => host.command(node, 'postMessage', [JSON.stringify(message)])
        const inWindow = ({ x, top, bottom }: Anchor): Anchor => {
          const page = onScreen(node) ?? { x: 0, y: 0 }
          return { x: page.x + x, top: page.y + top, bottom: page.y + bottom }
        }
        const emit = (event: IslandEvent) => Queue.offerUnsafe(queue, event)
        let open: OpenTerminal | null = null
        let size: TerminalRequest = { cols: 0, rows: 0 }
        let attachedId: string | null = askCommand === null ? terminalId : null
        let opening = false
        const sink: TerminalSink = {
          screen: (screen, ansi) => post({ t: 'screen', screen: { ...screen, ansi: bytesToBase64(ansi) } }),
          output: (data) => post({ t: 'output', data: bytesToBase64(data) }),
          resized: (cols, rows) => post({ t: 'resized', cols, rows }),
          ended: () => post({ t: 'ended' }),
          failed: (message) => post({ t: 'failed', message }),
        }
        const attach = (id: string) => {
          open?.close()
          open = phone.attachTerminal(pairingId, id, size, sink)
          post({ t: 'scrollToBottom', input: scrollToBottom })
        }
        const openAskCommand = (command: { readonly askId: string; readonly index: number }) => {
          opening = true
          const failed = (message: string) => {
            opening = false
            sink.failed(message)
          }
          runFork(
            phone
              .request(pairingId, {
                cmd: 'ask_command_open',
                ask_id: command.askId,
                index: command.index,
                ...size,
              })
              .pipe(
                Effect.match({
                  onSuccess: (reply) => {
                    if (reply.event !== 'ask_command_open_result') return failed(replyFailure(reply.event))
                    if (reply.error) return failed(reply.error)
                    if (!reply.terminal_id) return failed('the home opened no terminal for this command')
                    opening = false
                    attachedId = reply.terminal_id
                    attach(reply.terminal_id)
                  },
                  onFailure: ({ message }) => failed(message),
                }),
              ),
          )
        }
        const fromPage = (data: string) => {
          const message = decodeFromPage(data)
          if (message._tag === 'None') return
          const { value } = message
          switch (value.t) {
            case 'open':
              size = { cols: value.cols, rows: value.rows }
              if (attachedId !== null) return attach(attachedId)
              if (askCommand !== null && !opening) openAskCommand(askCommand)
              return
            case 'resize':
              size = { cols: value.cols, rows: value.rows }
              return open?.resize(size)
            case 'input':
              if (!(open?.input(value.data) ?? false)) emit({ _tag: 'NotSent' })
              return
            case 'grant':
              return open?.grant(value.bytes)
            case 'status':
              return emit({ _tag: 'Status', text: value.text })
            case 'tap':
              return emit({
                _tag: 'Tapped',
                near: value.near,
                named: value.named && { ...value.named, at: inWindow(value.named.at) },
              })
            case 'reference':
              return emit({
                _tag: 'Referenced',
                target: value.target,
                held: value.held,
                at: inWindow(value.at),
              })
            case 'link':
              return emit({ _tag: 'PressedLink', url: value.url })
          }
        }
        const press = (key: TerminalKey) => post({ t: 'key', key })
        yield* Effect.acquireRelease(
          Effect.sync(() => {
            pressing = press
            return listenToWebView(name, fromPage)
          }),
          (stopListening) =>
            FiberSet.clear(opens).pipe(
              Effect.andThen(
                Effect.sync(() => {
                  stopListening()
                  if (pressing === press) pressing = null
                  open?.close()
                }),
              ),
            ),
        )
        return yield* Effect.never
      }),
    ),
)
