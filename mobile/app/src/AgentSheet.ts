import { BackHandler, Pressable } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import { agentChain, hasOwnRow, nameOf, type TreeAgent } from 'attn-phone-core/agentTree'
import { sessionOf, type Home } from 'attn-phone-core/queue'
import { Schema } from 'effect'
import { standOf, stepOf, TreeAgentRow } from './AgentTree'
import { composerKey } from './chatDrafts'
import { AppMessage, isOwnerMessage, type AgentSheetShown, type OpenSession, type OwnerModel } from './model'
import { Owner, foldingHomes } from './Owner'
import { navigationOf } from './routes'
import { Alert, chatDark, chatLight, readable, where, type ChatPalette, type H } from './ui'

const pressedStyle = { opacity: 0.65 }

const Button = (
  h: H,
  palette: ChatPalette,
  label: string,
  onPress: AppMessage,
  look: 'plain' | 'danger' = 'plain',
  disabled = false,
) =>
  Pressable(h, { onPress, props: { disabled, pressedStyle } })
    .key(label)
    .prop('accessible', true)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .prop('accessibilityState', { disabled })
    .style({
      flex: 1,
      minHeight: 48,
      borderRadius: 12,
      paddingHorizontal: 12,
      paddingVertical: 6,
      alignItems: 'center',
      justifyContent: 'center',
      opacity: disabled ? 0.5 : 1,
      backgroundColor: look === 'danger' ? palette.error : palette.sunken,
    })
    .children(
      h.text
        .style({
          fontSize: 16,
          fontWeight: '600',
          textAlign: 'center',
          color: look === 'danger' ? palette.page : palette.text,
        })
        .children(label),
    )

const Buttons = (h: H, ...buttons: ReadonlyArray<ReturnType<typeof Button> | null>) =>
  h.view
    .key('buttons')
    .style({ flexDirection: 'row', gap: 8, marginTop: 12, paddingHorizontal: 14 })
    .children(...buttons)

const Heading = (h: H, palette: ChatPalette, text: string) =>
  h.text
    .key('heading')
    .prop('accessibilityRole', 'header')
    .style({
      fontSize: 17,
      fontWeight: '700',
      color: palette.text,
      paddingHorizontal: 18,
      paddingBottom: 8,
    })
    .children(text)

/** Keeps the buttons under it on the screen when the words are taller than the sheet. */
const Words = (h: H, ...children: ReadonlyArray<Native.NoTextInput<AppMessage, never> | null>) =>
  h.scroll
    .key('words')
    .prop('testID', 'agent-sheet-words')
    .style({ flexGrow: 0, flexShrink: 1 })
    .children(...children)

const pressOf = (home: Home, shown: TreeAgent) =>
  AppMessage.PressedSession({
    pairingId: home.pairing.id,
    sessionId: shown.kind === 'closed' ? shown.agent.id : shown.row.session.id,
  })

const Chain = (h: H, palette: ChatPalette, owner: OwnerModel, home: Home, open: OpenSession) => {
  const session = sessionOf(home, open.sessionId)
  const rows = agentChain(home, open.sessionId) ?? []
  const step = stepOf(rows)
  return [
    Heading(h, palette, 'Agent chain'),
    h.scroll
      .key('rows')
      .prop('testID', 'agent-chain-rows')
      .style({ flexGrow: 0, flexShrink: 1 })
      .children(
        ...rows.map((row, index) => {
          const press = pressOf(home, row.shown)
          const isHere = press.sessionId === open.sessionId
          const stand = standOf(rows, index, step)
          return TreeAgentRow(h, palette, owner, row, stand, isHere, isHere ? undefined : press)
        }),
      ),
    Buttons(
      h,
      Button(h, palette, 'Done', AppMessage.ClosedAgentSheet()),
      session !== undefined && !hasOwnRow(session)
        ? Button(
            h,
            palette,
            'Close agent',
            AppMessage.PressedCloseAgent(open),
            'plain',
            home.status !== 'online',
          )
        : null,
    ),
  ]
}

const Closing = (h: H, palette: ChatPalette, owner: OwnerModel, home: Home, open: OpenSession) => {
  const session = sessionOf(home, open.sessionId)
  const ending = owner.ending[composerKey(open)]
  const sending = ending?.status === 'sending'
  return [
    Words(
      h,
      Heading(h, palette, `Close ${session === undefined ? 'this agent' : nameOf(session)}?`),
      h.text
        .key('says')
        .style({ fontSize: 15, lineHeight: 21, color: palette.muted, paddingHorizontal: 18 })
        .children('Only this agent closes, and you can resume it later. Any agents it started stay open.'),
      ending?.status === 'failed'
        ? h.view
            .key('failed')
            .style({ paddingHorizontal: 18, paddingTop: 8 })
            .children(Alert(h, palette, ending.message))
        : null,
    ),
    Buttons(
      h,
      Button(h, palette, 'Keep open', AppMessage.PressedAgentChain(open)),
      Button(
        h,
        palette,
        sending ? 'Closing…' : 'Close',
        AppMessage.PressedConfirmCloseAgent(open),
        'danger',
        sending || home.status !== 'online',
      ),
    ),
  ]
}

const Folds = (h: H, palette: ChatPalette, owner: OwnerModel) => [
  Words(
    h,
    Heading(h, palette, 'Which queue?'),
    ...foldingHomes(owner).map((home, index) => {
      const { queueFolds, pairing } = home
      const act = queueFolds ? 'Expand' : 'Fold'
      const disabled = home.status !== 'online'
      return Pressable(h, {
        onPress: AppMessage.PressedFold({ pairingId: pairing.id, fold: !queueFolds }),
        props: { disabled, pressedStyle },
      })
        .key(pairing.id)
        .prop('testID', 'fold-choice')
        .prop('accessible', true)
        .prop('accessibilityRole', 'button')
        .prop('accessibilityLabel', `${act} the queue for ${where(pairing)}`)
        .prop('accessibilityState', { disabled })
        .style({
          flexDirection: 'row',
          alignItems: 'center',
          gap: 12,
          minHeight: 56,
          paddingHorizontal: 18,
          paddingVertical: 8,
          opacity: disabled ? 0.5 : 1,
          ...(index === 0 ? {} : { borderTopWidth: 1, borderTopColor: palette.line }),
        })
        .children(
          h.view
            .style({ flex: 1, minWidth: 0 })
            .children(
              h.text.style({ fontSize: 16, color: palette.text }).children(where(pairing)),
              h.text
                .style({ fontSize: 13, color: palette.muted })
                .children(queueFolds ? 'Folded' : 'Expanded'),
            ),
          h.text.style({ fontSize: 16, fontWeight: '600', color: palette.accent }).children(act),
        )
    }),
  ),
  Buttons(h, Button(h, palette, 'Cancel', AppMessage.ClosedAgentSheet())),
]

const inside = (h: H, palette: ChatPalette, owner: OwnerModel, sheet: AgentSheetShown) => {
  if (sheet.shows === 'fold') return Folds(h, palette, owner)
  const home = owner.homes.find(({ pairing }) => pairing.id === sheet.pairingId)
  if (home === undefined) return []
  const open = { pairingId: sheet.pairingId, sessionId: sheet.sessionId }
  return sheet.shows === 'chain'
    ? Chain(h, palette, owner, home, open)
    : Closing(h, palette, owner, home, open)
}

/** The sheet over every screen with the chain of an agent, the question before one closes, or the queues to fold. */
export const AgentSheet = Native.component({
  name: 'AgentSheet',
  model: Schema.Null,
  message: AppMessage,
  reads: { owner: Owner },
}).make({
  init: () => null,
  update: ($, message) => {
    const go = navigationOf(message)
    return go
      ? $.send(Owner, AppMessage.ClosedAgentSheet()).run(go)
      : isOwnerMessage(message)
        ? $.send(Owner, message)
        : $.model
  },
  subscriptions: () => [BackHandler.onPress(AppMessage.ClosedAgentSheet())],
  view: (h) => {
    const { owner } = h.reads
    const palette = owner.dark ? chatDark : chatLight
    const over = { position: 'absolute', left: 0, right: 0, top: 0, bottom: 0 } as const
    return h.view
      .key('agent-overlay')
      .style({ ...over, justifyContent: 'flex-end' })
      .children(
        Pressable(h, { onPress: AppMessage.ClosedAgentSheet() })
          .key('backdrop')
          .prop('testID', 'agent-sheet-backdrop')
          .prop('accessibilityElementsHidden', true)
          .prop('importantForAccessibility', 'no')
          .style({ ...over, backgroundColor: palette.shade }),
        h.view
          .key('sheet')
          .prop('testID', 'agent-sheet')
          .prop('accessibilityViewIsModal', true)
          .style({
            ...readable,
            maxHeight: '85%',
            backgroundColor: palette.surface,
            borderTopLeftRadius: 20,
            borderTopRightRadius: 20,
            paddingTop: 16,
            paddingBottom: 16,
          })
          .children(...(owner.agentSheet === null ? [] : inside(h, palette, owner, owner.agentSheet))),
      )
  },
})
