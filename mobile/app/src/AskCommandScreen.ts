import { Keyboard, KeyboardAvoidingView } from '@effect/ui-native/kit'
import * as Mount from '@effect/ui/Mount'
import * as Native from '@effect/ui-native/Native'
import { Schema } from 'effect'
import { placeText } from './Markdown'
import { pressTarget } from './mentions'
import { AppMessage, isOwnerMessage, type OwnerModel } from './model'
import { Owner, askRowOf, hideKeyboard } from './Owner'
import { paletteOf } from './Page'
import { navigationOf } from './routes'
import { KeyBar, SendKey, SessionPlaceholder, TerminalStatus, islandMessage } from './SessionScreen'
import { TerminalIsland, TerminalWebView, askCommandTerminalId } from './terminal/Island'
import { Line, Main, QuietButton, Title, type H, type Palette } from './ui'

const AskCommandLocal = Schema.Struct({ terminalStatus: Schema.String, keyboardHeight: Schema.Finite })
type AskCommandLocal = typeof AskCommandLocal.Type

type OpenCommand = { readonly pairingId: string; readonly askId: string; readonly index: string }

const AskCommandBody = (
  h: H,
  owner: OwnerModel,
  open: OpenCommand,
  local: AskCommandLocal,
  palette: Palette,
) => {
  const index = Number(open.index)
  const home = owner.homes.find((candidate) => candidate.pairing.id === open.pairingId)
  const ask = askRowOf(owner, open.pairingId, open.askId)?.ask
  const block = ask?.commandBlocks?.find((candidate) => candidate.index === index)
  const header = h.view
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      gap: 12,
      paddingHorizontal: 12,
      paddingVertical: 8,
      borderBottomWidth: 1,
      borderBottomColor: palette.line,
    })
    .children(
      QuietButton(h, palette, '‹ Ask', AppMessage.PressedBack()),
      Main(h).children(
        Title(h, palette, palette.text, `Block ${index}`, false),
        block ? Line(h, palette.muted, placeText(block)) : null,
      ),
    )
  const placeholder = !home
    ? 'This home is no longer paired.'
    : ask?.commandBlocks === null
      ? `attn on ${home.pairing.homeName} is too old to run an ask's commands from a phone. Update it to the latest attn.`
      : home.status !== 'online'
        ? home.reason || `${home.pairing.homeName} is not connected.`
        : null
  if (!home || placeholder !== null)
    return h.view.style({ flex: 1 }).children(header, SessionPlaceholder(h, palette, placeholder ?? ''))
  const terminalId = askCommandTerminalId(open.askId, index)
  return KeyboardAvoidingView(h, {
    view: (avoiding) =>
      avoiding.root(h.view.style({ flex: 1 })).children(
        header,
        TerminalWebView(open.pairingId, terminalId)
          .key(`${open.pairingId}/${terminalId}`)
          .prop('testID', 'terminal')
          .style({ flex: 1, backgroundColor: '#1e1e1e' })
          .onMount(
            TerminalIsland({
              pairingId: open.pairingId,
              terminalId,
              scrollToBottom: null,
              askCommand: { askId: open.askId, index },
            }).pipe(Mount.map(islandMessage(home.pairing.homeName, open.pairingId))),
          ),
        TerminalStatus(h, palette, local.terminalStatus),
        KeyBar(h, palette, local.keyboardHeight, true),
        h.view.style({ height: 8 }),
      ),
  })
}

export const AskCommand = Native.component({
  name: 'AskCommand',
  props: Schema.Struct({ pairingId: Schema.String, askId: Schema.String, index: Schema.String }),
  model: AskCommandLocal,
  message: AppMessage,
  reads: { owner: Owner },
}).make({
  init: () => ({ terminalStatus: '', keyboardHeight: 0 }),
  update: ($, message) => {
    switch (message._tag) {
      case 'PressedKey':
        return $.run(SendKey.make({ key: message.key }))
      case 'PressedHideKeyboard':
        return $.run(hideKeyboard)
      case 'TappedTerminal':
        return message.named !== null
          ? $.send(
              Owner,
              AppMessage.TouchedWords({ pairingId: $.props.pairingId, held: false, ...message.named }),
            )
          : $.model.keyboardHeight > 0
            ? $.run(hideKeyboard)
            : $.model
      case 'TappedTerminalReference': {
        const go = navigationOf(pressTarget($.reads.owner, message))
        return go ? $.run(go) : $.model
      }
      case 'ChangedKeyboard':
        return $.evolve({ keyboardHeight: message.height })
      case 'ChangedTerminalStatus':
        return $.evolve({ terminalStatus: message.text })
      default: {
        const go = navigationOf(message)
        return go ? $.run(go) : isOwnerMessage(message) ? $.send(Owner, message) : $.model
      }
    }
  },
  subscriptions: () => [
    Keyboard.onChangeAtRest((keyboard) => AppMessage.ChangedKeyboard({ height: keyboard?.height ?? 0 })),
  ],
  view: (h, model) => {
    const owner = h.reads.owner
    const palette = paletteOf(owner)
    return h.view
      .style({ flex: 1, backgroundColor: palette.page })
      .children(AskCommandBody(h, owner, h.props, model, palette))
  },
})
