import { Keyboard, KeyboardAvoidingView, Pressable } from '@effect/ui-native/kit'
import * as Command from '@effect/ui/Command'
import * as Mount from '@effect/ui/Mount'
import * as Native from '@effect/ui-native/Native'
import { homePushBellApi, homeTerminalApi } from 'attn-phone-core/link'
import {
  KnownPushBellScope,
  activePushBell,
  type Home,
  type KnownPushBellScope as Scope,
  type KnownPushLevel,
  type PushLevel,
  type SessionPushBell,
} from 'attn-phone-core/queue'
import { terminalKeys, type TerminalKey } from 'attn-phone-core/terminal/keys'
import { Effect, Schema } from 'effect'
import { AppMessage, isOwnerMessage, type OpenSession, type OwnerModel } from './model'
import { Owner, composerKey, emptyComposer, hideKeyboard, notConnected } from './Owner'
import { paletteOf } from './Page'
import { launchFailed, launchText, stateLabel } from './QueueScreen'
import { navigationOf } from './routes'
import { TerminalIsland, TerminalWebView, pressKey, type IslandEvent } from './terminal/Island'
import { Line, Main, QuietButton, Title, where, type H, type Palette } from './ui'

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
  bellOpen: Schema.Boolean,
  bellScope: KnownPushBellScope,
  bellDurationMs: Schema.NullOr(Schema.Finite),
})
type SessionLocal = typeof SessionLocal.Type

const bellLevelLabels: Record<PushLevel, string> = {
  all: 'All',
  attention: 'Attention',
  none: 'Muted',
  unknown: 'Custom',
}

const bellButtonText = (bell: SessionPushBell | null): string =>
  bell ? (bell.level === 'attention' ? 'Attn' : bellLevelLabels[bell.level]) : 'Bell'

const bellRemaining = (until: number, now: number): string => {
  if (now <= 0) return ''
  const minutes = Math.max(1, Math.ceil((until - now) / 60_000))
  if (minutes < 60) return `${minutes}m left`
  const hours = Math.floor(minutes / 60)
  const rem = minutes % 60
  return rem === 0 ? `${hours}h left` : `${hours}h ${rem}m left`
}

const bellDurations: ReadonlyArray<{ readonly label: string; readonly ms: number | null }> = [
  { label: '15m', ms: 15 * 60_000 },
  { label: '1h', ms: 60 * 60_000 },
  { label: '4h', ms: 4 * 60 * 60_000 },
  { label: 'Forever', ms: null },
]

const bellLevels: ReadonlyArray<{ readonly value: KnownPushLevel; readonly label: string }> = [
  { value: 'all', label: 'All' },
  { value: 'attention', label: 'Attention' },
  { value: 'none', label: 'Muted' },
]

const bellScopes: ReadonlyArray<{ readonly value: Scope; readonly label: string }> = [
  { value: 'phone', label: 'This phone' },
  { value: 'session', label: 'All phones' },
]

const ChoiceChip = (
  h: H,
  palette: Palette,
  label: string,
  selected: boolean,
  onPress: AppMessage,
  disabled = false,
) =>
  Pressable(h, { onPress, props: { disabled, pressedStyle: { opacity: 0.7 } } })
    .key(label)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .prop('accessibilityState', { selected, disabled })
    .style({
      paddingHorizontal: 10,
      paddingVertical: 6,
      borderRadius: 8,
      borderWidth: 1,
      borderColor: selected ? palette.accent : palette.line,
      backgroundColor: selected ? palette.accent : palette.page,
      opacity: disabled ? 0.5 : 1,
    })
    .children(
      h.text
        .style({ fontSize: 13, fontWeight: '600', color: selected ? 'white' : palette.text })
        .children(label),
    )

const BellPanel = (
  h: H,
  palette: Palette,
  open: OpenSession,
  home: Home,
  bell: SessionPushBell | null,
  local: SessionLocal,
  owner: OwnerModel,
) => {
  const key = composerKey(open)
  const request = owner.pushBellRequests[key]
  const busy = request?.status === 'sending' || home.status !== 'online'
  const status = bell
    ? [
        bellLevelLabels[bell.level],
        bell.scope === 'phone' ? 'This phone' : bell.scope === 'session' ? 'All phones' : '',
        bell.until !== null ? bellRemaining(bell.until, owner.now) : '',
      ]
        .filter(Boolean)
        .join(' · ')
    : `Default (${bellLevelLabels[home.pushPrefs.defaultLevel]})`
  const clearScope: Scope =
    bell?.scope === 'session' ? 'session' : bell?.scope === 'phone' ? 'phone' : local.bellScope
  return h.view
    .prop('testID', 'session-bell-panel')
    .style({
      gap: 8,
      paddingHorizontal: 12,
      paddingVertical: 10,
      backgroundColor: palette.surface,
      borderBottomWidth: 1,
      borderBottomColor: palette.line,
    })
    .children(
      h.view
        .style({ flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: 8 })
        .children(
          Line(h, palette.muted, `Notifications: ${status}`),
          bell
            ? QuietButton(
                h,
                palette,
                'Reset to default',
                AppMessage.PressedClearPushBell({ ...open, scope: clearScope }),
                busy,
              )
            : null,
        ),
      h.view
        .style({ flexDirection: 'row', gap: 6, flexWrap: 'wrap' })
        .children(
          ...bellScopes.map((option) =>
            ChoiceChip(
              h,
              palette,
              option.label,
              local.bellScope === option.value,
              AppMessage.PressedBellScope({ scope: option.value }),
              busy,
            ),
          ),
        ),
      h.view
        .style({ flexDirection: 'row', gap: 6, flexWrap: 'wrap' })
        .children(
          ...bellDurations.map((option) =>
            ChoiceChip(
              h,
              palette,
              option.label,
              local.bellDurationMs === option.ms,
              AppMessage.PressedBellDuration({ durationMs: option.ms }),
              busy,
            ),
          ),
        ),
      h.view.style({ flexDirection: 'row', gap: 6, flexWrap: 'wrap' }).children(
        ...bellLevels.map((option) =>
          ChoiceChip(
            h,
            palette,
            option.label,
            bell !== null && bell.level === option.value && bell.scope === local.bellScope,
            AppMessage.PressedSetPushBell({
              ...open,
              level: option.value,
              scope: local.bellScope,
              durationMs: local.bellDurationMs,
            }),
            busy,
          ),
        ),
      ),
      request?.status === 'failed'
        ? h.text
            .prop('accessibilityRole', 'alert')
            .style({ fontSize: 13, color: palette.error })
            .children(request.message)
        : null,
    )
}

const unlistedSessionText = (owner: OwnerModel, home: Home | undefined): string => {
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

const islandMessage =
  (homeName: string) =>
  (event: IslandEvent): AppMessage => {
    switch (event._tag) {
      case 'Status':
        return AppMessage.ChangedTerminalStatus({ text: event.text })
      case 'Tapped':
        return AppMessage.TappedTerminal()
      case 'NotSent':
        return AppMessage.ChangedTerminalStatus({ text: notConnected(homeName) })
    }
  }

const barLooks = {
  key: { box: { flex: 1, minWidth: 0 }, text: { fontFamily: 'monospace' } },
  hide: { box: { flexGrow: 0, flexShrink: 0, paddingHorizontal: 10 }, text: { fontWeight: '600' } },
} as const

const BarButton = (
  h: H,
  palette: Palette,
  look: keyof typeof barLooks,
  label: string,
  onPress: AppMessage,
  disabled: boolean,
) =>
  Pressable(h, { onPress, props: { disabled, pressedStyle: { backgroundColor: palette.line } } })
    .key(label)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .prop('accessibilityState', { disabled })
    .style({
      ...barLooks[look].box,
      paddingVertical: 10,
      alignItems: 'center',
      borderRadius: 8,
      backgroundColor: palette.surface,
      opacity: disabled ? 0.4 : 1,
    })
    .children(
      h.text
        .prop('numberOfLines', 1)
        .prop('adjustsFontSizeToFit', true)
        .style({ ...barLooks[look].text, fontSize: 14, color: palette.text })
        .children(label),
    )

const SessionPlaceholder = (h: H, palette: Palette, text: string) =>
  h.view
    .style({ flex: 1, justifyContent: 'center', padding: 24 })
    .children(h.text.style({ fontSize: 15, color: palette.muted, textAlign: 'center' }).children(text))

const SessionBody = (h: H, owner: OwnerModel, open: OpenSession, local: SessionLocal, palette: Palette) => {
  const home = owner.homes.find((candidate) => candidate.pairing.id === open.pairingId)
  const session = home?.sessions.find((candidate) => candidate.id === open.sessionId)
  const back = QuietButton(h, palette, '‹ Queue', AppMessage.PressedBack())
  const live = home?.status === 'online' && session?.offline === false
  const connecting = home?.status === 'connecting' && session?.offline === false
  const header = (
    title: ReturnType<typeof Main> | null,
    trailing: ReturnType<typeof QuietButton> | null = null,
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
      .children(back, title, trailing)
  if (!home || !session) {
    return h.view
      .style({ flex: 1 })
      .children(header(null), SessionPlaceholder(h, palette, unlistedSessionText(owner, home)))
  }
  const composer = owner.composers[composerKey(open)] ?? emptyComposer
  const supportsBell = home.api >= homePushBellApi
  const bell = activePushBell(session.pushBell, owner.now)
  const bellButton = supportsBell
    ? QuietButton(h, palette, bellButtonText(bell), AppMessage.PressedToggleBellMenu())
        .prop('testID', 'session-bell-button')
        .prop(
          'accessibilityLabel',
          bell ? `Notifications: ${bellLevelLabels[bell.level]}` : 'Notifications: Default',
        )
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
            }).pipe(Mount.map(islandMessage(home.pairing.homeName))),
          )
  return KeyboardAvoidingView(h, {
    view: (avoiding) =>
      avoiding.root(h.view.style({ flex: 1 })).children(
        header(
          Main(h).children(
            Title(
              h,
              palette,
              palette.text,
              session.crewMemberName ?? (session.title || session.id),
              session.chief,
            ),
            Line(
              h,
              palette.muted,
              `${live ? (launchFailed(session) ? 'failed' : stateLabel[session.state]) : connecting ? 'connecting…' : 'offline'} · ${where(home.pairing, session.host)}`,
            ),
          ),
          bellButton,
        ),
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
        local.terminalStatus
          ? h.text
              .prop('testID', 'terminal-status')
              .style({ fontSize: 13, color: palette.muted, paddingHorizontal: 12, paddingTop: 6 })
              .children(local.terminalStatus)
          : null,
        h.view
          .style({ flexDirection: 'row', gap: 4, paddingHorizontal: 6, paddingTop: 6 })
          .children(
            local.keyboardHeight > 0
              ? BarButton(h, palette, 'hide', 'Hide', AppMessage.PressedHideKeyboard(), false)
              : null,
            ...terminalKeys.map((key) =>
              BarButton(
                h,
                palette,
                'key',
                keyLabels[key],
                AppMessage.PressedKey({ key }),
                !(live && showsTerminal),
              ),
            ),
          ),
        composer.note
          ? h.text
              .prop('accessibilityRole', 'alert')
              .style({ fontSize: 13, color: palette.error, paddingHorizontal: 12, paddingTop: 6 })
              .children(composer.note)
          : null,
        h.view.style({ flexDirection: 'row', alignItems: 'flex-end', gap: 8, padding: 8 }).children(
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
            props: { disabled: composer.sending || !(live && showsTerminal), pressedStyle: { opacity: 0.7 } },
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

export const Session = Native.component({
  name: 'Session',
  props: Schema.Struct({ pairingId: Schema.String, sessionId: Schema.String }),
  model: SessionLocal,
  message: AppMessage,
  reads: { owner: Owner },
}).make({
  init: () => ({
    terminalStatus: '',
    keyboardHeight: 0,
    bellOpen: false,
    bellScope: 'phone' as const,
    bellDurationMs: null,
  }),
  update: ($, message) => {
    switch (message._tag) {
      case 'PressedKey':
        return $.run(SendKey.make({ key: message.key }))
      case 'PressedHideKeyboard':
        return $.run(hideKeyboard)
      case 'TappedTerminal':
        return $.model.keyboardHeight > 0 ? $.run(hideKeyboard) : $.model
      case 'ChangedKeyboard':
        return $.evolve({ keyboardHeight: message.height })
      case 'ChangedTerminalStatus':
        return $.evolve({ terminalStatus: message.text })
      case 'PressedToggleBellMenu':
        return $.evolve({ bellOpen: !$.model.bellOpen })
      case 'PressedBellScope':
        return $.evolve({ bellScope: message.scope })
      case 'PressedBellDuration':
        return $.evolve({ bellDurationMs: message.durationMs })
      default: {
        const go = navigationOf(message)
        return go ? $.run(go) : isOwnerMessage(message) ? $.send(Owner, message) : $.model
      }
    }
  },
  subscriptions: () => [
    Keyboard.onChange((keyboard) => AppMessage.ChangedKeyboard({ height: keyboard?.height ?? 0 })),
  ],
  view: (h, model) => {
    const owner = h.reads.owner
    const palette = paletteOf(owner)
    return h.view
      .style({ flex: 1, backgroundColor: palette.page })
      .children(SessionBody(h, owner, h.props, model, palette))
  },
})
