import { Keyboard, KeyboardAvoidingView, Pressable } from '@effect/ui-native/kit'
import * as Command from '@effect/ui/Command'
import * as Mount from '@effect/ui/Mount'
import * as Native from '@effect/ui-native/Native'
import { homePushBellApi, homeTerminalApi } from 'attn-phone-core/link'
import { activePushBell, sessionOf, type Home } from 'attn-phone-core/queue'
import { fileUnderTap } from 'attn-phone-core/sessionFiles'
import { terminalKeys, type TerminalKey } from 'attn-phone-core/terminal/keys'
import { Effect, Schema } from 'effect'
import { SettleButton, UnderHeader } from './AgentTrack'
import { BellLocal, BellPanel, bellAfter, bellButtonText, bellSaid, closedBell } from './Bell'
import { ChatScreen } from './chat/ChatScreen'
import { AppMessage, TappedSession, isOwnerMessage, type OpenSession, type OwnerModel } from './model'
import { mentionKey, pressTarget } from './mentions'
import { SessionTitle } from './Reference'
import { composerKey } from './chatDrafts'
import { Owner, emptyComposer, hideKeyboard, notConnected } from './Owner'
import { paletteOf } from './Page'
import { launchFailed, launchText } from './QueueScreen'
import { stateLabel } from './stateLabel'
import { ChainMark, showsChain } from './AgentTree'
import { mounted, navigationOf } from './routes'
import { FilesRead, ListSessionFiles, filesReadAfter, sessionFilesOf } from './sessionFiles'
import { TerminalIsland, TerminalWebView, pressKey, type IslandEvent } from './terminal/Island'
import {
  Alert,
  BarButton,
  Line,
  Main,
  PrimaryButton,
  QuietButton,
  Title,
  chatDark,
  chatLight,
  where,
  type H,
  type Palette,
} from './ui'

export class SendKey extends Command.Service<SendKey>()('attn/SendKey', {
  args: { key: Schema.Literals(terminalKeys) },
}) {
  static readonly layer = this.toLayer(
    Effect.succeed(({ key }: { readonly key: TerminalKey }) => Effect.sync(() => pressKey(key))),
  )
}

const SessionLocal = Schema.Struct({
  terminalStatus: Schema.String,
  keyboardHeight: Schema.Finite,
  filesRead: FilesRead,
  missed: Schema.Boolean,
  ...BellLocal.fields,
})
type SessionLocal = typeof SessionLocal.Type

export const unlistedSessionText = (owner: OwnerModel, home: Home | undefined): string => {
  if (!home) return owner.loaded ? 'This session is gone.' : 'Connecting…'
  if (home.listed) return 'This session is gone.'
  return home.status === 'connecting' || home.status === 'online'
    ? `Connecting to ${home.pairing.homeName}…`
    : home.reason
}

const keyLabels: Record<TerminalKey, string> = {
  Esc: 'Esc',
  Up: '↑',
  Down: '↓',
  Enter: '⏎',
  '1': '1',
  '2': '2',
  '3': '3',
  Tab: 'Tab',
  CtrlC: '^C',
  ShiftTab: '⇧Tab',
}

export const islandMessage =
  (homeName: string, pairingId: string) =>
  (event: IslandEvent): AppMessage => {
    switch (event._tag) {
      case 'Status':
        return AppMessage.ChangedTerminalStatus({ text: event.text })
      case 'Tapped':
        return AppMessage.TappedTerminal({ near: event.near, named: event.named })
      case 'Referenced': {
        const { target, at } = event
        return event.held
          ? AppMessage.HeldReference({ pairingId, target, at })
          : AppMessage.TappedTerminalReference({ pairingId, target })
      }
      case 'PressedLink':
        return AppMessage.PressedLink({ url: event.url })
      case 'NotSent':
        return AppMessage.ChangedTerminalStatus({ text: notConnected(homeName) })
    }
  }

export const KeyBar = (h: H, palette: Palette, keyboardHeight: number, keysOn: boolean) =>
  h.view
    .style({ flexDirection: 'row', gap: 4, paddingHorizontal: 6, paddingTop: 6 })
    .children(
      keyboardHeight > 0
        ? BarButton(h, palette, 'hide', 'Hide', AppMessage.PressedHideKeyboard(), false)
        : null,
      ...terminalKeys.map((key) =>
        BarButton(h, palette, 'key', keyLabels[key], AppMessage.PressedKey({ key }), !keysOn),
      ),
    )

export const TerminalStatus = (h: H, palette: Palette, text: string) =>
  text
    ? h.text
        .prop('testID', 'terminal-status')
        .style({ fontSize: 13, color: palette.muted, paddingHorizontal: 12, paddingTop: 6 })
        .children(text)
    : null

export const SessionPlaceholder = (h: H, palette: Palette, text: string) =>
  h.view
    .style({ flex: 1, justifyContent: 'center', padding: 24 })
    .children(h.text.style({ fontSize: 15, color: palette.muted, textAlign: 'center' }).children(text))

/** What the home knows of a session that it does not list, and the way to open a closed one again. */
const Unlisted = (h: H, palette: Palette, owner: OwnerModel, home: Home | undefined, open: OpenSession) => {
  const known = owner.lookedUp[mentionKey(open.pairingId, open.sessionId)]
  if (!home?.listed || home.queueOrder === null || known?.found !== 'closed')
    return SessionPlaceholder(h, palette, unlistedSessionText(owner, home))
  const ending = owner.ending[composerKey(open)]
  const sending = ending?.status === 'sending'
  return h.view
    .style({ flex: 1, justifyContent: 'center', padding: 24, gap: 16 })
    .children(
      h.text
        .style({ fontSize: 15, color: palette.muted, textAlign: 'center' })
        .children('This agent is closed.'),
      PrimaryButton(
        h,
        palette,
        sending ? 'Resuming…' : 'Resume',
        AppMessage.PressedResumeAgent(open),
        sending || home.status !== 'online',
      ),
      ending?.status === 'failed' ? Alert(h, palette, ending.message) : null,
    )
}

const SessionBody = (h: H, owner: OwnerModel, open: OpenSession, local: SessionLocal, palette: Palette) => {
  const home = owner.homes.find((candidate) => candidate.pairing.id === open.pairingId)
  const session = sessionOf(home, open.sessionId)
  const worksForBot = home?.forBots.some(({ id }) => id === open.sessionId) === true
  const back = QuietButton(h, palette, worksForBot ? '‹ Back' : '‹ Queue', AppMessage.PressedBack())
  const live = home?.status === 'online' && session?.offline === false
  const connecting = home?.status === 'connecting' && session?.offline === false
  const header = (
    title: ReturnType<typeof Main> | null,
    ...trailing: ReadonlyArray<ReturnType<typeof QuietButton | typeof SettleButton>>
  ) =>
    h.view
      .style({
        flexDirection: 'row',
        alignItems: 'center',
        gap: 12,
        paddingHorizontal: 12,
        paddingVertical: 8,
        borderBottomWidth: 1,
        borderBottomColor: palette.line,
      })
      .children(back, title, ...trailing)
  if (!home || !session) {
    return h.view.style({ flex: 1 }).children(header(null), Unlisted(h, palette, owner, home, open))
  }
  const composer = owner.composers[composerKey(open)] ?? emptyComposer
  const supportsBell = home.api >= homePushBellApi
  const bell = activePushBell(session.pushBell, owner.now)
  const bellButton = supportsBell
    ? QuietButton(h, palette, bellButtonText(bell), AppMessage.PressedToggleBellMenu())
        .prop('testID', 'session-bell-button')
        .prop('accessibilityLabel', bellSaid(bell))
    : null
  const tooOld = home.api > 0 && home.api < homeTerminalApi
  const showsTerminal = !tooOld && session.terminalId !== null
  const terminal = tooOld
    ? SessionPlaceholder(
        h,
        palette,
        `attn on ${home.pairing.homeName} is too old to open terminals from a phone. Update it to the latest attn.`,
      )
    : session.terminalId === null
      ? SessionPlaceholder(
          h,
          palette,
          session.launch ? launchText(session.launch) : 'This session has no terminal.',
        )
      : TerminalWebView(open.pairingId, session.terminalId)
          .key(`${open.pairingId}/${session.terminalId}`)
          .prop('testID', 'terminal')
          .style({ flex: 1, backgroundColor: '#1e1e1e' })
          .onMount(
            TerminalIsland({
              pairingId: open.pairingId,
              terminalId: session.terminalId,
              scrollToBottom: session.scrollToBottom,
              askCommand: null,
            }).pipe(Mount.map(islandMessage(home.pairing.homeName, open.pairingId))),
          )
  const underTitle = (text: string) => {
    const line = Line(h, palette.muted, text).prop('numberOfLines', 1)
    return showsChain(home, session)
      ? h.view
          .style({ flexDirection: 'row', alignItems: 'center', gap: 6 })
          .children(
            ChainMark(h, owner.dark ? chatDark : chatLight, home, session, live),
            line.style({ flexShrink: 1 }),
          )
      : line
  }
  return KeyboardAvoidingView(h, {
    view: (avoiding) =>
      avoiding.root(h.view.style({ flex: 1 })).children(
        header(
          Main(h).children(
            SessionTitle(
              h,
              session,
              Title(
                h,
                palette,
                palette.text,
                session.crewMemberName ?? (session.title || session.id),
                session.chief,
              ),
            ),
            underTitle(
              `${live ? (launchFailed(session) ? 'failed' : stateLabel[session.state]) : connecting ? 'connecting…' : 'offline'} · ${where(home.pairing, session.host)}`,
            ),
          ),
          QuietButton(h, palette, 'Files', AppMessage.PressedSessionFiles(open)),
          bellButton,
          SettleButton(h, home, session),
        ),
        UnderHeader(h, { key: 'under-header', props: open }),
        supportsBell && local.bellOpen ? BellPanel(h, palette, open, home, bell, local, owner) : null,
        terminal,
        live || connecting
          ? null
          : h.text
              .prop('testID', 'home-offline')
              .style({ fontSize: 13, color: palette.error, paddingHorizontal: 12, paddingTop: 6 })
              .children(
                `${home.reason || `${home.pairing.homeName} is not connected`}. Keys and Send work again when it is back.`,
              ),
        TerminalStatus(h, palette, local.terminalStatus),
        KeyBar(h, palette, local.keyboardHeight, live && showsTerminal),
        composer.note
          ? h.text
              .prop('accessibilityRole', 'alert')
              .style({ fontSize: 13, color: palette.error, paddingHorizontal: 12, paddingTop: 6 })
              .children(composer.note)
          : null,
        h.view
          .key('reply')
          .style({ flexDirection: 'row', alignItems: 'flex-end', gap: 8, padding: 8 })
          .children(
            h.input
              .value(composer.text)
              .placeholder('Reply to the agent…')
              .prop('multiline', true)
              .prop('accessibilityLabel', 'Reply to the agent')
              .prop('placeholderTextColor', palette.muted)
              .style({
                flex: 1,
                maxHeight: 120,
                borderWidth: 1,
                borderColor: palette.line,
                borderRadius: 12,
                paddingHorizontal: 12,
                paddingVertical: 8,
                fontSize: 15,
                color: palette.text,
                backgroundColor: palette.surface,
              })
              .on('input', ({ value }) => AppMessage.ChangedComposer({ ...open, value })),
            Pressable(h, {
              onPress: AppMessage.SubmittedComposer(open),
              props: {
                disabled: composer.sending || !(live && showsTerminal),
                pressedStyle: { opacity: 0.7 },
              },
            })
              .prop('accessibilityRole', 'button')
              .prop('accessibilityLabel', composer.sending ? 'Sending…' : 'Send')
              .prop('accessibilityState', { disabled: composer.sending || !(live && showsTerminal) })
              .style({
                backgroundColor: palette.accent,
                opacity: composer.sending || !(live && showsTerminal) ? 0.5 : 1,
                borderRadius: 12,
                paddingVertical: 10,
                paddingHorizontal: 16,
              })
              .children(
                h.text
                  .style({ color: 'white', fontSize: 15, fontWeight: '600' })
                  .children(composer.sending ? 'Sending…' : 'Send'),
              ),
          ),
      ),
  })
}

/** Whether the home can say what became of a session that its list lacks. */
const isMissed = (home: Home | undefined, sessionId: string) =>
  home?.status === 'online' &&
  home.listed &&
  home.queueOrder !== null &&
  sessionOf(home, sessionId) === undefined

export const Session = Native.component({
  name: 'Session',
  props: TappedSession,
  model: SessionLocal,
  message: AppMessage,
  reads: { owner: { owner: Owner, onChange: () => AppMessage.ChangedOwner() } },
}).make({
  init: ($) =>
    $.set({ terminalStatus: '', keyboardHeight: 0, filesRead: 'no', missed: false, ...closedBell }).run(
      mounted,
    ),
  update: ($, message) => {
    const { pairingId, sessionId } = $.props
    switch (message._tag) {
      case 'Mounted':
      case 'ChangedOwner': {
        const home = $.reads.owner.homes.find(({ pairing }) => pairing.id === pairingId)
        const missed = isMissed(home, sessionId)
        if (missed)
          return $.model.missed
            ? $.model
            : $.evolve({ missed }).send(Owner, AppMessage.MissedSession({ pairingId, sessionId }))
        const { read, asks } = filesReadAfter($.reads.owner, $.props, $.model.filesRead)
        if (read === $.model.filesRead && !$.model.missed) return $.model
        const next = $.evolve({ filesRead: read, missed })
        return asks ? next.run(ListSessionFiles.make({ pairingId, sessionId })) : next
      }
      case 'PressedKey':
        return $.run(SendKey.make({ key: message.key }))
      case 'PressedHideKeyboard':
        return $.run(hideKeyboard)
      case 'TappedTerminal': {
        const listed = sessionFilesOf($.reads.owner, $.props)
        const target = listed ? fileUnderTap(listed, message.near) : null
        const go =
          target === null ? null : navigationOf(AppMessage.PressedFile({ pairingId, sessionId, target }))
        if (go) return $.run(go)
        if (message.named !== null)
          return $.send(Owner, AppMessage.TouchedWords({ pairingId, held: false, ...message.named }))
        return $.model.keyboardHeight > 0 ? $.run(hideKeyboard) : $.model
      }
      case 'TappedTerminalReference': {
        const go = navigationOf(pressTarget($.reads.owner, message))
        return go ? $.run(go) : $.model
      }
      case 'ChangedKeyboard':
        return $.evolve({ keyboardHeight: message.height })
      case 'ChangedTerminalStatus':
        return $.evolve({ terminalStatus: message.text })
      default: {
        const bell = bellAfter($.model, message)
        if (bell) return $.evolve(bell)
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
    const session = sessionOf(
      owner.homes.find((home) => home.pairing.id === h.props.pairingId),
      h.props.sessionId,
    )
    return h.view
      .style({ flex: 1, backgroundColor: palette.page })
      .children(
        session?.kind === 'chat'
          ? ChatScreen(h, { props: h.props })
          : SessionBody(h, owner, h.props, model, palette),
      )
  },
})
