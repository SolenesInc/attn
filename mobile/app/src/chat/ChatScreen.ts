import { Dimensions, KeyboardAvoidingView, Modal, Pressable, VirtualList } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Command from '@effect/ui/Command'
import * as Subscription from '@effect/ui/Subscription'
import { ScrollTarget, ScrollTo } from '@effect/ui/Virtualizer'
import { ChatRefused, type ChatView } from 'attn-phone-core/chat/chat'
import { chosenAt, foldedAt, pointAt, stands, type Point } from 'attn-phone-core/chat/goBack'
import {
  canContinue,
  chatItems,
  composerAction,
  returnedBy,
  wayTo,
  type ChatItem,
} from 'attn-phone-core/chat/items'
import { answerOf, answersWithRules, patternWords } from 'attn-phone-core/chat/rules'
import type { ChatAssistantRow, ChatReasoningRow, ChatState } from 'attn-phone-core/chat/rows.generated'
import { counted, tokensShort } from 'attn-phone-core/chat/words'
import { withBroughtNames } from 'attn-phone-core/files'
import { homeGoBackApi, homePushBellApi, homeSummaryApi } from 'attn-phone-core/link'
import { writtenIds, type MentionedIds } from 'attn-phone-core/mentions'
import type { ChatRow } from 'attn-phone-core/chat/rows'
import { activePushBell, type Home, type QueueSession } from 'attn-phone-core/queue'
import { Effect, Schema, Stream } from 'effect'
import { CopyText } from '../AskScreen'
import { BellLocal, BellPanel, bellAfter, bellSaid, closedBell } from '../Bell'
import { mentionedIn, mentionsShown, wordsShown } from '../mentions'
import {
  AppMessage,
  FollowedChatView,
  HeldRule,
  PermissionChoice,
  TappedSession,
  Zoom,
  isOwnerMessage,
  type ChatDraft,
  type OwnerModel,
} from '../model'
import { composerKey, emptyChatDraft, fieldWords } from '../chatDrafts'
import { Owner, hideKeyboard, replyFailure, saysSomething } from '../Owner'
import { ZoomView, carries, zoomAfter, zoomWidths } from '../Page'
import { Phone, PhoneError, type HomeCommand } from '../Phone'
import { launchText } from '../QueueScreen'
import { navigationOf } from '../routes'
import { Title, chatDark, chatLight, type ChatPalette, type H } from '../ui'
import { days } from './Clocks'
import { Composer, StopDialog, draftNote, showCaret, showStart } from './Composer'
import { Icon, Spinner, StateMark, chatWhere, type ChatIcon } from './Marks'
import {
  Permission,
  PermissionPanel,
  PermissionReview,
  answers,
  askedCall,
  fieldFits,
  isWriting,
  noPermission,
  permissionFollowing,
  permissionTapped,
  showing,
  withMeasure,
} from './Permission'
import {
  PictureState,
  SaidWithChips,
  failedToLoad,
  galleryOf,
  loadPictures,
  picturesAfter,
  type PictureStates,
} from './Pictures'
import { ItemView, Retry, fullKey, leastHeight, type Revoke, type Shown } from './Rows'

const ChatAsk = Schema.Union([
  Schema.Struct({ ask: Schema.Literals(['readOlder', 'readWaiting', 'reopen']) }),
  Schema.Struct({ ask: Schema.Literals(['unfold', 'fold']), rowIds: Schema.Array(Schema.String) }),
])

export class TellChat extends Command.Service<TellChat>()('attn/TellChat', {
  args: { pairingId: Schema.String, sessionId: Schema.String, told: ChatAsk },
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, sessionId, told }) =>
        phone.followedChat(pairingId, sessionId).pipe(
          Effect.map((chat) => {
            if ('rowIds' in told) told.rowIds.forEach((id) => chat[told.ask](id))
            else chat[told.ask]()
          }),
          Effect.ignore,
        )
    }),
  )
}

export class ContinueChat extends Command.Service<ContinueChat>()('attn/ContinueChat', {
  args: { pairingId: Schema.String, sessionId: Schema.String },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, sessionId }) =>
        phone.followedChat(pairingId, sessionId).pipe(
          Effect.flatMap((chat) =>
            Effect.tryPromise({
              try: () => chat.continue(),
              catch: (error) =>
                new PhoneError({ message: error instanceof Error ? error.message : String(error) }),
            }),
          ),
          Effect.match({
            onSuccess: () => AppMessage.SucceededContinueChat(),
            onFailure: ({ message }) => AppMessage.FailedContinueChat({ message }),
          }),
        )
    }),
  )
}

export class BringBackTurns extends Command.Service<BringBackTurns>()('attn/BringBackTurns', {
  args: {
    pairingId: Schema.String,
    sessionId: Schema.String,
    requestId: Schema.String,
    goBack: Schema.Finite,
  },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, sessionId, requestId, goBack }) =>
        phone.followedChat(pairingId, sessionId).pipe(
          Effect.mapError(({ message }) => ({ refused: true, why: message })),
          Effect.flatMap((chat) =>
            Effect.tryPromise({
              try: () => chat.bringBack(goBack, requestId),
              catch: (error) => ({
                refused: error instanceof ChatRefused,
                why: error instanceof Error ? error.message : String(error),
              }),
            }),
          ),
          Effect.match({
            onSuccess: () => AppMessage.SucceededBringBack(),
            onFailure: ({ refused, why }) =>
              AppMessage.FailedBringBack({
                requestId,
                refused,
                message: refused
                  ? `Couldn’t bring the turns back: ${why}`
                  : `Bring back may not have arrived: ${why}`,
              }),
          }),
        )
    }),
  )
}

const StopTarget = Schema.Struct({ conversation: Schema.String, entry: Schema.Finite })
type StopTarget = typeof StopTarget.Type

const sameTarget = (one: StopTarget, other: ChatState['stopTarget']): boolean =>
  one.conversation === other?.conversation && one.entry === other.entry

export class StopChat extends Command.Service<StopChat>()('attn/StopChat', {
  args: {
    pairingId: Schema.String,
    sessionId: Schema.String,
    requestId: Schema.String,
    target: StopTarget,
  },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, sessionId, requestId, target }) =>
        phone.followedChat(pairingId, sessionId).pipe(
          Effect.mapError(({ message }) => ({ refused: false, why: message })),
          Effect.flatMap((chat) =>
            Effect.tryPromise({
              try: () => chat.stop(target, requestId),
              catch: (error) => ({
                refused: error instanceof ChatRefused,
                why: error instanceof Error ? error.message : String(error),
              }),
            }),
          ),
          Effect.match({
            onSuccess: () => AppMessage.SucceededStopChat(),
            onFailure: ({ refused, why }) =>
              AppMessage.FailedStopChat({
                requestId,
                refused,
                message: refused ? why : `Your stop may not have arrived: ${why}`,
              }),
          }),
        )
    }),
  )
}

export class AnswerCall extends Command.Service<AnswerCall>()('attn/AnswerCall', {
  args: {
    pairingId: Schema.String,
    sessionId: Schema.String,
    call: Schema.String,
    choice: PermissionChoice,
    patterns: Schema.Array(Schema.String),
    words: Schema.String,
  },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, sessionId, call, choice, patterns, words }) =>
        phone.followedChat(pairingId, sessionId).pipe(
          Effect.flatMap((chat) =>
            Effect.tryPromise({
              try: () =>
                chat.answer(call, {
                  choice,
                  ...(patterns.length === 0 ? {} : { patterns }),
                  ...(words === '' ? {} : { words }),
                }),
              catch: (error) => {
                const why = error instanceof Error ? error.message : String(error)
                return new PhoneError({
                  message: error instanceof ChatRefused ? why : `Your answer may not have arrived: ${why}`,
                })
              },
            }),
          ),
          Effect.match({
            onSuccess: () => AppMessage.SucceededAnswerCall({ call }),
            onFailure: ({ message }) => AppMessage.FailedAnswerCall({ call, message }),
          }),
        )
    }),
  )
}

const askChat = (phone: typeof Phone.Service, pairingId: string, command: HomeCommand) =>
  phone.request(pairingId, command).pipe(
    Effect.flatMap((reply) => {
      if (reply.event !== 'chat_result')
        return Effect.fail(new PhoneError({ message: replyFailure(reply.event) }))
      return reply.error ? Effect.fail(new PhoneError({ message: reply.error })) : Effect.succeed(reply)
    }),
  )

export class ReadRules extends Command.Service<ReadRules>()('attn/ReadRules', {
  args: { pairingId: Schema.String, answers: Schema.Array(Schema.String) },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, answers }) =>
        askChat(phone, pairingId, { cmd: 'approval_rules' }).pipe(
          Effect.match({
            onSuccess: ({ rules = [] }) =>
              AppMessage.SucceededReadRules({
                answers,
                rules: rules.map((rule) => ({
                  id: rule.id,
                  answer: answerOf(rule),
                  pattern: patternWords(rule),
                  tool: rule.tool,
                  scope: rule.scope,
                  madeIn: rule.made_in,
                  madeAt: new Date(rule.made_at).getTime(),
                })),
              }),
            onFailure: ({ message }) => AppMessage.FailedReadRules({ message }),
          }),
        )
    }),
  )
}

export class RevokeRule extends Command.Service<RevokeRule>()('attn/RevokeRule', {
  args: { pairingId: Schema.String, answer: Schema.String, ruleIds: Schema.Array(Schema.String) },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, answer, ruleIds }) =>
        Effect.forEach(ruleIds, (id) => askChat(phone, pairingId, { cmd: 'approval_rule_revoke', id })).pipe(
          Effect.match({
            onSuccess: () => AppMessage.SucceededRevokeRule({ answer }),
            onFailure: ({ message }) => AppMessage.FailedRevokeRule({ answer, message }),
          }),
        )
    }),
  )
}

const WaitBeforeCopyMarkEnds = Command.make('attn/WaitBeforeCopyMarkEnds', { args: {}, mode: 'switch' }, () =>
  Effect.as(Effect.sleep('1500 millis'), AppMessage.CompletedCopyMark()),
)
const WaitBeforeCopyToastEnds = Command.make(
  'attn/WaitBeforeCopyToastEnds',
  { args: {}, mode: 'switch' },
  () => Effect.as(Effect.sleep('2600 millis'), AppMessage.CompletedCopyToast()),
)

// Android takes a second tap within 300 ms as part of the first one.
const WaitBeforeAnswers = Command.make('attn/WaitBeforeAnswers', { args: {}, mode: 'switch' }, () =>
  Effect.as(Effect.sleep('400 millis'), AppMessage.CompletedPermissionPause()),
)

export const RevokeState = Schema.Union([
  Schema.Struct({ status: Schema.Literal('sending') }),
  Schema.Struct({ status: Schema.Literal('failed'), message: Schema.String }),
])

const ChatLocal = Schema.Struct({
  ...BellLocal.fields,
  view: Schema.NullOr(FollowedChatView),
  now: Schema.Finite,
  opened: Schema.ReadonlySet(Schema.String),
  long: Schema.ReadonlySet(Schema.String),
  following: Schema.Boolean,
  atEnd: Schema.Boolean,
  reachedEnd: Schema.Boolean,
  scrollTo: ScrollTo,
  copying: Schema.NullOr(Schema.String),
  copied: Schema.NullOr(Schema.String),
  pictures: Schema.Record(Schema.String, PictureState),
  zoom: Schema.NullOr(Zoom),
  zoomWidth: Schema.NullOr(Schema.Finite),
  toast: Schema.NullOr(Schema.String),
  asked: Schema.ReadonlySet(Schema.String),
  held: Schema.Record(Schema.String, Schema.Array(HeldRule)),
  revokes: Schema.Record(Schema.String, RevokeState),
  continuing: Schema.Boolean,
  bringing: Schema.Boolean,
  stop: Schema.NullOr(Schema.Struct({ target: StopTarget, status: Schema.Literals(['confirming', 'sent']) })),
  note: Schema.String,
  inboxOpen: Schema.Boolean,
  permission: Permission,
  seeking: Schema.NullOr(Schema.String),
  tapped: Schema.NullOr(Schema.String),
})
type ChatLocal = typeof ChatLocal.Type

type Fold = { readonly point: Point | null; readonly sent: boolean }

const unfolded: Fold = { point: null, sent: false }

const foldOf = ({ chosen, goingBack }: ChatDraft): Fold =>
  chosen === null
    ? { point: goingBack?.point ?? null, sent: goingBack !== null }
    : { point: chosen.point, sent: false }

type Laid = {
  readonly opened: ReadonlySet<string>
  readonly fold: Fold
  readonly items: ReadonlyArray<ChatItem>
  readonly keys: ReadonlyArray<string>
  readonly sizes: ReadonlyArray<number>
}

const laidViews = new WeakMap<ChatView, Laid>()

const laidOut = (view: ChatView, opened: ReadonlySet<string>, fold: Fold): Laid => {
  const known = laidViews.get(view)
  if (known?.opened === opened && known.fold.point === fold.point && known.fold.sent === fold.sent)
    return known
  const { rows, leaving } = foldedAt(view.rows, fold.point, fold.sent)
  const items = chatItems({ ...view, rows, ...(leaving === undefined ? {} : { leaving }) }, opened)
  const laid = { opened, fold, items, keys: items.map(({ key }) => key), sizes: items.map(leastHeight) }
  laidViews.set(view, laid)
  return laid
}

const itemsOf = (view: ChatView, opened: ReadonlySet<string>) => laidOut(view, opened, unfolded).items

const unread = (view: ChatView, opened: ReadonlySet<string>): ReadonlyArray<string> =>
  itemsOf(view, opened).flatMap((item) =>
    item.kind === 'reading' && !view.unfolded.has(item.rowId) ? [item.rowId] : [],
  )

const foldedBy = (view: ChatView, opened: ReadonlySet<string>, key: string): ReadonlyArray<string> => {
  const item = itemsOf(view, opened).find((candidate) => candidate.key === key)
  if (item?.kind === 'group') return item.works.map(({ id }) => id)
  return view.unfolded.has(key) ? [key] : []
}

const without = (opened: ReadonlySet<string>, keys: Iterable<string>): ReadonlySet<string> => {
  const left = new Set(opened)
  for (const key of keys) left.delete(key)
  return left.size === opened.size ? opened : left
}

const toEnd = ({ scrollTo }: ChatLocal) => ({
  following: true,
  reachedEnd: false,
  scrollTo: { target: ScrollTarget.End(), id: Number(scrollTo.id) + 1 },
})

const noItem = ScrollTarget.Key({ key: 'no item' })

const staying = ({ scrollTo }: ChatLocal): ScrollTo => ({ target: noItem, id: Number(scrollTo.id) + 1 })

// 7 to 12 items fill a 402 by 874 pt phone, so an older page is asked for about a screen before the first item.
const readsOlderWithin = 10
// The distance the approved page calls the end.
const nearEnd = 28

const Header = (
  h: H,
  palette: ChatPalette,
  owner: OwnerModel,
  home: Home,
  session: QueueSession,
  state: ChatState | undefined,
  live: boolean,
) => {
  const bell = activePushBell(session.pushBell, owner.now)
  const button = (icon: ChatIcon, size: number, color: string, label: string, onPress: AppMessage) =>
    Pressable(h, { onPress, props: { pressedStyle: { opacity: 0.6 } } })
      .prop('accessibilityRole', 'button')
      .prop('accessibilityLabel', label)
      .style({ width: 44, height: 44, alignItems: 'center', justifyContent: 'center' })
      .children(Icon(h, icon, size, color))
  return h.view
    .prop('testID', 'chat-header')
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      minHeight: 56,
      paddingHorizontal: 4,
      borderBottomWidth: 1,
      borderBottomColor: palette.line,
    })
    .children(
      button('back', 24, palette.accent, 'Back', AppMessage.PressedBack()),
      h.view.style({ flex: 1, minWidth: 0, paddingVertical: 7, paddingLeft: 2, paddingRight: 4 }).children(
        h.view
          .style({ flexDirection: 'row', alignItems: 'center', gap: 8 })
          .children(
            StateMark(h, palette, 'header', session.state, live),
            Title(
              h,
              palette,
              palette.text,
              session.crewMemberName ?? (session.title || session.id),
              session.chief,
            ).style({ fontSize: 17, lineHeight: 22 }),
          ),
        h.view.style({ flexDirection: 'row', alignItems: 'center', gap: 10 }).children(
          h.text
            .prop('numberOfLines', 1)
            .style({ flex: 1, fontSize: 12, lineHeight: 17, color: palette.muted })
            .children(chatWhere(home.pairing, session, owner.homes.length)),
          Meter(h, palette, state),
        ),
      ),
      home.api >= homePushBellApi
        ? button(
            bell?.level === 'none' ? 'bellOff' : 'bell',
            21,
            palette.text,
            bellSaid(bell),
            AppMessage.PressedToggleBellMenu(),
          ).prop('testID', 'session-bell-button')
        : null,
    )
}

const Meter = (h: H, palette: ChatPalette, state: ChatState | undefined) => {
  if (!state?.context || !state.contextWindow) return null
  const share = (tokens: number) => `${Math.min(100, (tokens / state.contextWindow!) * 100)}%` as const
  const said = `${tokensShort(state.context)} / ${tokensShort(state.contextWindow)}`
  return h.view
    .prop('testID', 'chat-meter')
    .prop('accessible', true)
    .prop(
      'accessibilityLabel',
      `Context ${tokensShort(state.context)} of ${tokensShort(state.contextWindow)}`,
    )
    .style({ flexDirection: 'row', alignItems: 'center', gap: 6 })
    .children(
      h.view
        .style({ width: 34, height: 4, borderRadius: 2, backgroundColor: palette.line, overflow: 'hidden' })
        .children(
          h.view.style({
            position: 'absolute',
            left: 0,
            top: 0,
            bottom: 0,
            width: share(state.context),
            backgroundColor: palette.muted,
          }),
          state.compactThreshold
            ? h.view.style({
                position: 'absolute',
                left: share(state.compactThreshold),
                top: 0,
                bottom: 0,
                width: 1,
                backgroundColor: palette.text,
              })
            : null,
        ),
      h.text
        .style({ fontSize: 12, lineHeight: 17, color: palette.muted, fontVariant: ['tabular-nums'] })
        .children(said),
    )
}

const Middle = (h: H, palette: ChatPalette, text: string, spins: boolean) =>
  h.view
    .style({ flex: 1, alignItems: 'center', justifyContent: 'center', padding: 24, gap: 12 })
    .children(
      spins ? Spinner(h, palette, 20) : null,
      h.text.style({ fontSize: 15, color: palette.muted, textAlign: 'center' }).children(text),
    )

const liftOf = (dark: boolean) =>
  ({
    shadowColor: '#000000',
    shadowOpacity: dark ? 0.45 : 0.14,
    shadowRadius: 6,
    shadowOffset: { width: 0, height: 3 },
    elevation: 4,
  }) as const

const Floats = (
  h: H,
  palette: ChatPalette,
  lift: ReturnType<typeof liftOf>,
  options: { readonly queued: number; readonly continues: boolean; readonly atEnd: boolean },
) => {
  const pill = (label: string, onPress: AppMessage, ...icon: ReadonlyArray<ReturnType<typeof Icon>>) =>
    Pressable(h, { onPress, props: { pressedStyle: { opacity: 0.7 } } })
      .prop('accessibilityRole', 'button')
      .prop('accessibilityLabel', label)
      .style({
        flexDirection: 'row',
        alignItems: 'center',
        justifyContent: 'center',
        gap: 8,
        height: 44,
        minWidth: 44,
        borderRadius: 22,
        borderWidth: 1,
        borderColor: palette.line,
        backgroundColor: palette.surface,
        ...lift,
      })
      .children(...icon)
  const words = (text: string) =>
    h.text
      .style({ fontSize: 14, fontWeight: '600', color: palette.text, fontVariant: ['tabular-nums'] })
      .children(text)
  return h.view
    .prop('pointerEvents', 'box-none')
    .style({
      position: 'absolute',
      left: 0,
      right: 0,
      bottom: 10,
      flexDirection: 'row',
      justifyContent: 'center',
      gap: 12,
    })
    .children(
      options.queued > 0
        ? pill(
            `Open queue, ${counted(options.queued, 'message', 'messages')}`,
            AppMessage.PressedChatInbox(),
            Icon(h, 'queue', 19, palette.text),
          )
            .style({ paddingHorizontal: 16 })
            .children(words(`${options.queued} queued`))
        : null,
      options.continues
        ? pill('Continue', AppMessage.PressedContinueChat(), Icon(h, 'play', 16, palette.text))
            .style({ paddingHorizontal: 16 })
            .children(words('Continue'))
        : null,
      options.atEnd
        ? null
        : pill('Scroll to end', AppMessage.PressedChatEnd(), Icon(h, 'down', 20, palette.text)),
    )
}

const Older = (h: H, palette: ChatPalette, { older }: ChatView) =>
  !older.reading && older.failed === undefined
    ? null
    : h.view
        .prop('testID', 'chat-older')
        .prop('pointerEvents', 'box-none')
        .style({ position: 'absolute', top: 8, left: 16, right: 16, alignItems: 'center' })
        .children(
          h.view
            .style({
              flexDirection: 'row',
              alignItems: 'center',
              gap: 12,
              paddingHorizontal: 12,
              paddingVertical: 8,
              borderRadius: 12,
              borderWidth: 1,
              borderColor: older.failed === undefined ? palette.line : palette.approvalFill,
              backgroundColor: palette.surface,
            })
            .children(
              older.failed === undefined ? Spinner(h, palette, 12) : null,
              h.text
                .style({
                  flexShrink: 1,
                  fontSize: 13,
                  color: older.failed === undefined ? palette.muted : palette.approval,
                })
                .children(
                  older.failed === undefined
                    ? 'Reading earlier messages…'
                    : `Couldn’t read more messages: ${older.failed}`,
                ),
              older.failed === undefined ? null : Retry(h, palette, AppMessage.PressedReadOlder()),
            ),
        )

const Banner = (h: H, palette: ChatPalette, home: Home, session: QueueSession, view: ChatView | null) => {
  const { pairing, status, reason } = home
  const box = (text: string, color: string, border: string, reopens: boolean) =>
    h.view
      .key('banner')
      .prop('testID', 'chat-offline')
      .prop('accessibilityRole', 'alert')
      .style({
        flexDirection: 'row',
        alignItems: 'center',
        gap: 12,
        marginHorizontal: 12,
        marginBottom: 6,
        borderWidth: 1,
        borderColor: border,
        borderRadius: 12,
        paddingHorizontal: 12,
        paddingVertical: 8,
      })
      .children(
        h.text.style({ flex: 1, fontSize: 13, color }).children(text),
        reopens ? Retry(h, palette, AppMessage.PressedReopenChat()) : null,
      )
  const notLive = (why: string, reopens = false) =>
    box(`Not live: ${why}`, palette.approval, palette.approvalFill, reopens)
  if (status === 'connecting')
    return box(`Connecting to ${pairing.homeName}…`, palette.muted, palette.line, false)
  if (status !== 'online') return notLive(reason || `${pairing.homeName} is not connected`)
  if (session.offline || view?.status._tag === 'Away')
    return notLive(`${session.host ?? 'the machine it runs on'} can’t be reached`)
  switch (view?.status._tag) {
    case 'Offline':
      return notLive(view.status.reason)
    case 'Ended':
    case 'Failed':
      return notLive(view.status.reason, true)
    default:
      return null
  }
}

const Inbox = (h: H, palette: ChatPalette, inbox: NonNullable<ChatState['inbox']>) =>
  Modal(h, {
    onRequestClose: AppMessage.PressedCloseChatInbox(),
    animationType: 'fade',
    transparent: true,
  }).children(
    h.view.style({ flex: 1, justifyContent: 'flex-end' }).children(
      Pressable(h, { onPress: AppMessage.PressedCloseChatInbox() })
        .prop('accessibilityElementsHidden', true)
        .prop('importantForAccessibility', 'no')
        .style({
          position: 'absolute',
          left: 0,
          right: 0,
          top: 0,
          bottom: 0,
          backgroundColor: palette.shade,
        }),
      h.view
        .prop('testID', 'chat-inbox')
        .prop('accessibilityViewIsModal', true)
        .style({
          maxHeight: '75%',
          backgroundColor: palette.surface,
          borderTopLeftRadius: 20,
          borderTopRightRadius: 20,
        })
        .children(
          h.view
            .style({
              flexDirection: 'row',
              alignItems: 'center',
              paddingTop: 4,
              paddingRight: 4,
              paddingLeft: 18,
            })
            .children(
              h.text
                .prop('accessibilityRole', 'header')
                .style({ flex: 1, fontSize: 17, fontWeight: '600', color: palette.text })
                .children(`${inbox.length} queued`),
              Pressable(h, {
                onPress: AppMessage.PressedCloseChatInbox(),
                props: { pressedStyle: { opacity: 0.6 } },
              })
                .prop('accessibilityRole', 'button')
                .prop('accessibilityLabel', 'Close')
                .style({ width: 44, height: 44, alignItems: 'center', justifyContent: 'center' })
                .children(Icon(h, 'close', 20, palette.text)),
            ),
          h.scroll
            .style({ flexGrow: 0 })
            .prop('contentContainerStyle', { paddingHorizontal: 18, paddingBottom: 22 })
            .children(
              ...inbox.map(({ author, text, pictures }, index) =>
                h.view
                  .key(String(index))
                  .style({
                    flexDirection: 'row',
                    gap: 12,
                    paddingVertical: 12,
                    borderTopWidth: 1,
                    borderTopColor: palette.line,
                  })
                  .children(
                    h.text
                      .style({
                        fontSize: 15,
                        lineHeight: 21,
                        fontWeight: '500',
                        color: palette.muted,
                        fontVariant: ['tabular-nums'],
                      })
                      .children(String(index + 1)),
                    h.view.style({ flex: 1 }).children(
                      author?.id === 'attn'
                        ? h.text.style({ fontSize: 13, color: palette.muted }).children(author.name)
                        : null,
                      text === ''
                        ? null
                        : SaidWithChips(
                            h,
                            h.text.style({ fontSize: 15, lineHeight: 21, color: palette.text }),
                            withBroughtNames(text),
                            {
                              chip: palette.sunken,
                              ids: (pictures ?? []).map(({ id }) => id),
                              opens: false,
                            },
                          ),
                      pictures?.length
                        ? h.text
                            .style({ fontSize: 13, lineHeight: 21, color: palette.muted })
                            .children(counted(pictures.length, 'picture', 'pictures'))
                        : null,
                    ),
                  ),
              ),
            ),
        ),
    ),
  )

const Toast = (h: H, palette: ChatPalette, text: string) =>
  h.view
    .prop('pointerEvents', 'none')
    .style({ position: 'absolute', top: 66, left: 0, right: 0, alignItems: 'center' })
    .children(
      h.text
        .prop('accessibilityLiveRegion', 'polite')
        .style({
          maxWidth: '88%',
          overflow: 'hidden',
          borderRadius: 12,
          paddingHorizontal: 14,
          paddingVertical: 8,
          fontSize: 14,
          color: palette.page,
          backgroundColor: palette.text,
        })
        .children(text),
    )

// Every item passes its own size, so none is laid out at this one.
const rowSize = 60

const idsOfRow = new WeakMap<ChatRow, MentionedIds>()

const idsInRow = (row: ChatAssistantRow | ChatReasoningRow): MentionedIds => {
  const known = idsOfRow.get(row)
  if (known) return known
  const ids = writtenIds(row.text, row.streaming === true)
  idsOfRow.set(row, ids)
  return ids
}

const idsInRows = ({ rows, unfolded }: ChatView): MentionedIds => {
  const seeds = new Set<string>()
  const sessions = new Set<string>()
  const slugs = new Set<string>()
  for (const shown of [rows, ...Array.from(unfolded.values(), (work) => work.rows)])
    for (const row of shown) {
      if (row._tag !== 'assistant' && row._tag !== 'reasoning') continue
      const ids = idsInRow(row)
      for (const id of ids.seeds) seeds.add(id)
      for (const id of ids.sessions) sessions.add(id)
      for (const slug of ids.slugs) slugs.add(slug)
    }
  return { seeds: [...seeds], sessions: [...sessions], slugs: [...slugs] }
}

const Feed = (
  h: H,
  shown: Shown,
  local: ChatLocal,
  view: ChatView,
  fold: Fold,
  pills: boolean,
  carrying: boolean,
) => {
  const { items, keys, sizes } = laidOut(view, local.opened, fold)
  return VirtualList(h, {
    props: {
      keys,
      sizes,
      itemSize: rowSize,
      followEnd: local.following,
      scrollTo: local.scrollTo,
    },
    onEmit: {
      Scrolled: ({ first, atEnd, scrolling, length, offset, height }) =>
        AppMessage.ScrolledChat({
          first,
          atEnd: atEnd || (scrolling && length - offset - height <= nearEnd),
          scrolling,
        }),
    },
    view: (list) =>
      list
        .list(
          h.scroll
            .prop('testID', 'chat-feed')
            .prop('keyboardShouldPersistTaps', 'handled')
            .prop('scrollEnabled', !carrying)
            .prop('contentContainerStyle', {
              paddingHorizontal: 16,
              paddingTop: 12,
              paddingBottom: pills ? 66 : 14,
            })
            .style({ flex: 1 }),
        )
        .children(
          ...list.items.map((index) => {
            const item = items[index]!
            return list.item({
              element: h.view
                .key(item.key)
                .children(ItemView(h, shown, item, items[index + 1], items[index - 1])),
              index,
            })
          }),
        ),
  })
}

const Body = (
  h: H,
  shown: Shown,
  local: ChatLocal,
  session: QueueSession,
  fold: Fold,
  pills: boolean,
  carrying: boolean,
) => {
  const { palette } = shown
  const { view } = local
  if (view?.status._tag === 'Unserved') return Middle(h, palette, view.status.reason, false)
  if (view?.state === undefined) {
    if (session.launch) return Middle(h, palette, launchText(session.launch), session.launch.error === null)
    return view === null || view.status._tag === 'Opening'
      ? Middle(h, palette, 'Opening the chat…', true)
      : h.view.style({ flex: 1 })
  }
  return laidOut(view, local.opened, fold).items.length === 0 && !view.older.more
    ? Middle(h, palette, 'No messages yet.', false)
    : Feed(h, shown, local, view, fold, pills, carrying)
}

export const ChatScreen = Native.component({
  name: 'ChatScreen',
  props: TappedSession,
  model: ChatLocal,
  message: AppMessage,
  reads: {
    owner: {
      owner: Owner,
      report: ({ view }, { pairingId }) => ({
        markdowns: [],
        diagrams: [],
        mentioned: view === null ? [] : mentionedIn(pairingId, idsInRows(view)),
        ages: false,
      }),
    },
  },
  restore: false,
}).make({
  init: ({ props }) => ({
    ...closedBell,
    view: null,
    now: 0,
    opened: new Set<string>(),
    long: new Set<string>(),
    following: true,
    atEnd: true,
    reachedEnd: false,
    scrollTo: { target: ScrollTarget.End(), id: 0 },
    copying: null,
    copied: null,
    pictures: {},
    zoom: null,
    zoomWidth: null,
    toast: null,
    asked: new Set<string>(),
    held: {},
    revokes: {},
    continuing: false,
    bringing: false,
    stop: null,
    note: '',
    inboxOpen: false,
    permission: noPermission,
    seeking: null,
    tapped: props.call ?? null,
  }),
  update: ($, message) => {
    const { model } = $
    const { pairingId, sessionId } = $.props
    const props = { pairingId, sessionId }
    const tell = (told: typeof ChatAsk.Type) => TellChat.make({ ...props, told })
    const readRules = (answers: ReadonlyArray<string>) =>
      answers.length === 0 ? [] : [ReadRules.make({ pairingId: props.pairingId, answers })]
    const readFolds = (view: ChatView | null, opened: ReadonlySet<string>) => {
      const rowIds = view === null ? [] : unread(view, opened)
      return rowIds.length === 0 ? [] : [tell({ ask: 'unfold', rowIds })]
    }
    const calls = model.view?.waiting.calls ?? []
    const faced = (permission: Permission) => {
      const { face } = permission
      const before = model.permission.face
      if (face === before || !('call' in face)) return { permission, run: [] }
      const opens = face.call !== askedCall(model.permission) || face.shows === 'review'
      return {
        permission: { ...permission, takesAnswers: false },
        run: [
          WaitBeforeAnswers.make(),
          ...(opens ? [tell({ ask: 'readWaiting' })] : []),
          ...(face.shows === 'review' ? [hideKeyboard] : []),
        ],
      }
    }
    const soughtIn = (view: ChatView | null, opened: ReadonlySet<string>, seeking: string | null) => {
      const call = view?.waiting.calls.find(({ id }) => id === seeking)
      if (!view || !call) return { found: { opened, seeking: null }, run: [] }
      const way = wayTo(view, opened, call)
      switch (way.at) {
        case 'shown':
          return {
            found: {
              opened: way.opened,
              seeking: null,
              following: false,
              scrollTo: {
                target: ScrollTarget.Key({ key: call.id }),
                align: 'center' as const,
                id: Number(model.scrollTo.id) + 1,
              },
            },
            run: [],
          }
        case 'reading':
          return { found: { opened: way.opened, seeking }, run: readFolds(view, way.opened) }
        case 'earlier': {
          const reads = !view.older.reading && view.older.failed === undefined
          return { found: { opened: way.opened, seeking }, run: reads ? [tell({ ask: 'readOlder' })] : [] }
        }
        case 'nowhere':
          return { found: { opened: way.opened, seeking: null }, run: [] }
      }
    }
    switch (message._tag) {
      case 'FollowedChat': {
        const { view } = message
        const { view: before } = model
        const forgotten = [...(before?.unfolded.keys() ?? [])].filter((id) => !view.unfolded.has(id))
        const opened = without(model.opened, forgotten)
        const grew = view.rows.at(-1) !== before?.rows.at(-1)
        const follows = !model.following && model.atEnd && grew
        const cameLive = view.status._tag === 'Live' && before?.status._tag !== 'Live'
        const asked = cameLive ? new Set<string>() : model.asked
        const unasked = answersWithRules(view).filter((answer) => !asked.has(answer))
        const stopOver = model.stop !== null && !sameTarget(model.stop.target, view.state?.stopTarget)
        const { tapped } = model
        const landed = tapped === null ? undefined : permissionTapped(model.permission, view, tapped)
        const unsettled = tapped !== null && landed === undefined
        const { permission: followed, toast: answered } =
          landed ??
          (unsettled ? { permission: model.permission } : permissionFollowing(model.permission, view))
        const seeking = landed === undefined ? model.seeking : tapped
        const toast = stopOver && model.stop?.status === 'confirming' ? 'That turn already ended' : answered
        const draft = $.reads.owner.chatDrafts[composerKey(props)] ?? emptyChatDraft
        const { stops, goBacks } = draft
        const returned = stops.length + goBacks.length === 0 ? [] : returnedBy(view.rows, stops, goBacks)
        const { point } = foldOf(draft)
        const lost = point !== null && !stands(point, view)
        const { permission, run } = faced(followed)
        const sought = soughtIn(view, opened, seeking)
        const failed = cameLive ? failedToLoad(model.pictures, Object.keys(model.pictures)) : []
        const loading = loadPictures(model.pictures, props, failed)
        const shown = $.evolve({
          view,
          permission,
          tapped: unsettled ? tapped : null,
          ...(stopOver ? { stop: null } : {}),
          inboxOpen: model.inboxOpen && (view.state?.inbox ?? []).length > 0,
          ...(failed.length > 0 ? { pictures: loading.pictures } : {}),
          asked: unasked.length === 0 ? asked : new Set([...asked, ...unasked]),
          ...(follows ? toEnd(model) : {}),
          ...(toast === undefined ? {} : { toast }),
          ...sought.found,
        }).run(
          ...(seeking === null ? readFolds(view, opened) : sought.run),
          ...readRules(unasked),
          ...loading.run,
          ...run,
          ...(toast === undefined ? [] : [WaitBeforeCopyToastEnds.make()]),
        )
        const given =
          returned.length === 0
            ? shown
            : shown.send(Owner, AppMessage.ReturnedWords({ ...props, returned })).run(showCaret)
        if (lost) return given.send(Owner, AppMessage.LostGoBackPoint(props))
        const rested = view.state?.status === 'idle' && before?.state?.status !== 'idle'
        return rested && draft.chosen !== null ? given.send(Owner, AppMessage.RestedAtPoint(props)) : given
      }
      case 'ReachedDay':
        return $.evolve({ now: message.now })
      case 'ScrolledChat': {
        const { first, atEnd, scrolling } = message
        const reachedEnd = model.reachedEnd || atEnd
        const older = model.view?.older
        const reads =
          reachedEnd &&
          first <= readsOlderWithin &&
          older?.more === true &&
          !older.reading &&
          older.failed === undefined
        return $.evolve({
          atEnd,
          reachedEnd,
          seeking: scrolling ? null : model.seeking,
          following: atEnd
            ? model.following || scrolling
            : model.following && !scrolling && !model.reachedEnd,
        }).run(...(reads ? [tell({ ask: 'readOlder' })] : []))
      }
      case 'PressedChatEnd':
        return $.evolve(toEnd(model))
      case 'PressedReadOlder':
        return $.run(tell({ ask: 'readOlder' }))
      case 'PressedReopenChat':
        return $.run(tell({ ask: 'reopen' }))
      case 'PressedReadFold':
        return $.run(tell({ ask: 'unfold', rowIds: [message.rowId] }))
      case 'PressedChatFold': {
        const { key } = message
        if (!model.opened.has(key)) {
          const opened = new Set(model.opened).add(key)
          return $.evolve({ opened, following: false, scrollTo: staying(model) }).run(
            ...readFolds(model.view, opened),
          )
        }
        const rowIds = model.view === null ? [] : foldedBy(model.view, model.opened, key)
        const message_ = [...model.long].find((rowId) => fullKey(rowId) === key)
        return $.evolve({
          opened: without(model.opened, [key]),
          following: false,
          scrollTo:
            message_ === undefined
              ? staying(model)
              : {
                  target: ScrollTarget.Key({ key: message_ }),
                  align: 'nearest',
                  id: Number(model.scrollTo.id) + 1,
                },
        }).run(...(rowIds.length === 0 ? [] : [tell({ ask: 'fold', rowIds })]))
      }
      case 'TookCardKeyboard':
        return $.evolve({ following: false, scrollTo: staying(model) })
      case 'MeasuredLongMessage':
        return $.evolve({ long: new Set(model.long).add(message.rowId) })
      case 'PressedCopyMessage':
        return $.evolve({ copying: message.rowId }).run(CopyText.make({ text: message.text }))
      case 'SucceededCopyText':
        return $.evolve({ copied: model.copying, copying: null, toast: 'Copied!' }).run(
          WaitBeforeCopyMarkEnds.make(),
          WaitBeforeCopyToastEnds.make(),
        )
      case 'FailedCopyText':
        return $.evolve({ copying: null, toast: `Not copied: ${message.message}` }).run(
          WaitBeforeCopyToastEnds.make(),
        )
      case 'CompletedCopyMark':
        return $.evolve({ copied: null })
      case 'CompletedCopyToast':
        return $.evolve({ toast: null })
      case 'PressedStopChat': {
        const target = model.view?.state?.stopTarget
        return target === undefined || model.stop !== null
          ? model
          : $.evolve({ stop: { target, status: 'confirming' as const } }).run(hideKeyboard)
      }
      case 'PressedKeepWorking':
        return model.stop?.status === 'confirming' ? $.evolve({ stop: null }) : model
      case 'PressedConfirmStop': {
        const { requestId } = message
        if (model.stop?.status !== 'confirming') return model
        const { target } = model.stop
        return $.evolve({ stop: { target, status: 'sent' as const }, note: '' })
          .run(StopChat.make({ ...props, requestId, target }))
          .send(Owner, AppMessage.StoppedChat({ ...props, requestId }))
      }
      case 'SucceededStopChat':
        return model
      case 'FailedStopChat': {
        const { requestId, refused, message: why } = message
        const failed = $.evolve({ stop: null, note: why })
        return refused ? failed.send(Owner, AppMessage.RefusedStop({ ...props, requestId })) : failed
      }
      case 'PressedGoBack': {
        const { view } = model
        const row = view?.rows.find(({ id }) => id === message.rowId)
        const point = view && row?._tag === 'user' ? pointAt(view, row) : undefined
        if (point === undefined || row?._tag !== 'user') return model
        return $.evolve({ note: '', ...toEnd(model) })
          .send(Owner, AppMessage.ChoseGoBack({ ...props, chosen: chosenAt(point, row) }))
          .run(showCaret)
      }
      case 'PressedBringBack': {
        const { goBack, requestId } = message
        if (model.bringing) return model
        return $.evolve({ bringing: true, note: '' })
          .run(BringBackTurns.make({ ...props, goBack, requestId }))
          .send(Owner, AppMessage.AskedBringBack({ ...props, requestId }))
      }
      case 'SucceededBringBack':
        return $.evolve({ bringing: false })
      case 'FailedBringBack': {
        const { requestId, refused, message: why } = message
        const failed = $.evolve({ bringing: false, note: why })
        return refused ? failed.send(Owner, AppMessage.RefusedBringBack({ ...props, requestId })) : failed
      }
      case 'PressedShowStart':
        return $.run(showStart)
      case 'PressedContinueChat':
        return model.continuing
          ? model
          : $.evolve({ continuing: true, note: '', ...toEnd(model) }).run(ContinueChat.make(props))
      case 'SucceededContinueChat':
        return $.evolve({ continuing: false })
      case 'FailedContinueChat':
        return $.evolve({ continuing: false, note: message.message })
      case 'SucceededReadRules': {
        const { answers, rules } = message
        return $.evolve({
          held: (held) => ({
            ...held,
            ...Object.fromEntries(
              answers.map((answer) => [answer, rules.filter((rule) => rule.answer === answer)]),
            ),
          }),
        })
      }
      case 'FailedReadRules':
        return model
      case 'PressedRevokeRule': {
        const { answer, ruleIds } = message
        return $.evolve({
          revokes: (revokes) => ({ ...revokes, [answer]: { status: 'sending' as const } }),
        }).run(RevokeRule.make({ pairingId: props.pairingId, answer, ruleIds }))
      }
      case 'SucceededRevokeRule':
        return $.evolve({ held: (held) => ({ ...held, [message.answer]: [] }) })
      case 'FailedRevokeRule':
        return $.evolve({
          revokes: (revokes) => ({
            ...revokes,
            [message.answer]: { status: 'failed' as const, message: message.message },
          }),
        }).run(...readRules([message.answer]))
      case 'MeasuredChatRoom':
        return $.evolve({ permission: (permission) => ({ ...permission, room: message.height }) })
      case 'MeasuredWindow': {
        const { width, fontScale } = message
        return $.evolve({ permission: (permission) => ({ ...permission, window: { width, fontScale } }) })
      }
      case 'MeasuredPermission': {
        const { key, height, lines } = message
        return $.evolve({
          permission: withMeasure(model.permission, key, {
            ...(height === undefined ? {} : { height }),
            ...(lines === undefined ? {} : { lines }),
          }),
        })
      }
      case 'CompletedPermissionPause':
        return $.evolve({ permission: (permission) => ({ ...permission, takesAnswers: true }) })
      case 'PressedWaitingCall': {
        const { permission, run } = faced(showing(model.permission, calls, message.call, 'panel'))
        const sought = soughtIn(model.view, model.opened, message.call)
        return $.evolve({ permission, tapped: null, ...sought.found }).run(...run, ...sought.run)
      }
      case 'PressedFindCall': {
        const sought = soughtIn(model.view, model.opened, message.call)
        return $.evolve(sought.found).run(...sought.run)
      }
      case 'PressedReviewCall': {
        const { permission, run } = faced(showing(model.permission, calls, message.call, 'review'))
        return $.evolve({ permission }).run(...run)
      }
      case 'PressedRefuseWithWords': {
        const { permission, run } = faced(showing(model.permission, calls, message.call, 'words'))
        return $.evolve({ permission }).run(...run)
      }
      case 'PressedCloseReview':
      case 'PressedLeaveRefusalWords': {
        const { face } = model.permission
        if (!('call' in face)) return model
        const to = face.shows === 'words' ? face.from : 'panel'
        const { permission, run } = faced(showing(model.permission, calls, face.call, to))
        return $.evolve({ permission }).run(...run)
      }
      case 'ChangedRefusalWords':
        return $.evolve({
          permission: (permission) => ({
            ...permission,
            words: { ...permission.words, [message.call]: message.value },
          }),
        })
      case 'PressedPermissionPattern':
        return $.evolve({
          permission: (permission) => ({
            ...permission,
            picks: { ...permission.picks, [message.call]: message.pick },
          }),
        })
      case 'PressedAnswerCall': {
        const { call, choice, patterns } = message
        const { permission } = model
        if (!answers(permission, call)) return model
        const words = isWriting(permission) ? (permission.words[call] ?? '').trim() : ''
        return $.evolve({
          permission: {
            ...permission,
            answering: { ...permission.answering, [call]: { status: 'sending' as const, choice } },
          },
        }).run(AnswerCall.make({ ...props, call, choice, patterns, words }))
      }
      case 'SucceededAnswerCall':
        return model
      case 'FailedAnswerCall': {
        const { call, message: why } = message
        const { answering } = model.permission
        return call in answering
          ? $.evolve({
              permission: (permission) => ({
                ...permission,
                answering: { ...answering, [call]: { status: 'failed' as const, message: why } },
              }),
            })
          : model
      }
      case 'PressedChatInbox':
        return $.evolve({ inboxOpen: true })
      case 'PressedCloseChatInbox':
        return $.evolve({ inboxOpen: false })
      case 'SubmittedChatDraft':
        return $.evolve({ note: '', ...toEnd(model) }).send(Owner, message)
      case 'PressedPicture': {
        const gallery = galleryOf(model.pictures, message.ids, message.id)
        return gallery ? $.evolve({ zoom: gallery }) : model
      }
      case 'PressedHideKeyboard':
        return $.run(hideKeyboard)
      default: {
        const bell = bellAfter(model, message)
        if (bell) return $.evolve(bell)
        const zoom = zoomAfter(message)
        if (zoom) return $.evolve(zoom)
        const loaded = picturesAfter(model.pictures, props, message)
        if (loaded) return $.evolve({ pictures: loaded.pictures }).run(...loaded.run)
        const go = navigationOf(message)
        return go ? $.run(go) : isOwnerMessage(message) ? $.send(Owner, message) : model
      }
    }
  },
  subscriptions: ({ props: { pairingId, sessionId } }) => [
    Subscription.make('followed-chat', [pairingId, sessionId], () =>
      Stream.unwrap(Effect.map(Phone, (phone) => phone.followChat(pairingId, sessionId))).pipe(
        Stream.map((view) => AppMessage.FollowedChat({ view })),
      ),
    ),
    Dimensions.onChange(({ window: { width, fontScale } }) =>
      AppMessage.MeasuredWindow({ width, fontScale }),
    ),
    zoomWidths,
    Subscription.make('days', days.pipe(Stream.map((now) => AppMessage.ReachedDay({ now })))),
  ],
  view: (h, local) => {
    const { owner } = h.reads
    const open = h.props
    const palette = owner.dark ? chatDark : chatLight
    const home = owner.homes.find((candidate) => candidate.pairing.id === open.pairingId)
    const session = home?.sessions.find((candidate) => candidate.id === open.sessionId)
    if (!home || !session) return h.view
    const { view } = local
    const live = home.status === 'online' && !session.offline
    const sends = live && view?.status._tag === 'Live'
    const queued = view?.state?.inbox ?? []
    const calls = view?.waiting.calls ?? []
    const continues = sends && !local.continuing && canContinue(view)
    const draft = owner.chatDrafts[composerKey(open)] ?? emptyChatDraft
    const note = local.note || draftNote(draft, home.pairing.homeName)
    const words = fieldWords(draft)
    const fold = foldOf(draft)
    const pictured = words.pictures.length > 0
    const returned = draft.chosen === null ? draft.returned : 0
    const fits = fieldFits(local.permission, {
      continues,
      returned: returned > 0,
      pictures: pictured,
    })
    const readsAside = home.api >= homeGoBackApi
    const goesBack = sends && readsAside && draft.sending === null && draft.goingBack === null
    const shown: Shown = {
      open,
      agent: {
        id: session.agent,
        name: session.agentName ?? session.agent,
        ...(session.bot === null ? {} : { bot: session.title }),
      },
      palette,
      mention: mentionsShown(owner, open.pairingId),
      mentions: wordsShown(owner, open.pairingId),
      state: view?.state,
      waits: calls.length > 0,
      ringed: calls.length > 1 ? (askedCall(local.permission) ?? calls[0]!.id) : undefined,
      now: Math.max(local.now, owner.now),
      opened: local.opened,
      long: local.long,
      copied: local.copied,
      pictures: local.pictures as PictureStates,
      held: local.held,
      revokes: local.revokes as Readonly<Record<string, Revoke>>,
      chooses: goesBack && draft.chosen === null,
      bringsBack: goesBack,
      summarizing: {
        summary: draft.chosen?.summary ?? null,
        offered: goesBack && home.api >= homeSummaryApi && draft.chosen?.point.summarizes === true,
        works: view?.state !== undefined && view.state.status !== 'idle',
      },
      takingFiles: { files: draft.chosen?.files ?? null, takes: draft.chosen?.takesFiles ?? false },
      readsAside,
    }
    return KeyboardAvoidingView(h, {
      view: (avoiding) =>
        avoiding
          .root(h.view.prop('testID', 'chat').style({ flex: 1, backgroundColor: palette.page }))
          .children(
            Header(h, palette, owner, home, session, view?.state, live),
            local.bellOpen
              ? BellPanel(h, palette, open, home, activePushBell(session.pushBell, owner.now), local, owner)
              : null,
            h.view
              .prop('testID', 'chat-room')
              .style({ flex: 1 })
              .on('layout', ({ layout }) => AppMessage.MeasuredChatRoom({ height: layout.height }))
              .children(
                h.view
                  .key('feed')
                  .style({ flex: 1 })
                  .children(
                    Body(h, shown, local, session, fold, queued.length > 0 || continues, carries(owner)),
                    view?.state ? Older(h, palette, view) : null,
                    Floats(h, palette, liftOf(owner.dark), {
                      queued: queued.length,
                      continues,
                      atEnd: local.atEnd || !view?.state,
                    }),
                  ),
                PermissionPanel(h, palette, local.permission, calls, sends, pictured && fits.tray),
                Banner(h, palette, home, session, view),
                note
                  ? h.text
                      .key('note')
                      .prop('accessibilityRole', 'alert')
                      .style({
                        fontSize: 13,
                        color: palette.error,
                        paddingHorizontal: 16,
                        paddingBottom: 6,
                      })
                      .children(note)
                  : null,
                Composer(h, palette, open, draft, {
                  action: draft.chosen
                    ? 'Go back and send'
                    : view === null
                      ? 'Send'
                      : composerAction(view, saysSomething(words)),
                  live: sends,
                  stops: local.stop?.status !== 'sent' && view?.state?.stopTarget !== undefined,
                  hidden: isWriting(local.permission),
                  fits,
                  pictures: local.pictures as PictureStates,
                }),
              ),
            local.toast === null ? null : Toast(h, palette, local.toast),
            local.inboxOpen ? Inbox(h, palette, queued) : null,
            local.stop?.status === 'confirming'
              ? StopDialog(h, palette, session.crewMemberName ?? (session.title || session.id), queued)
              : null,
            PermissionReview(h, palette, local.permission, calls, sends),
            ZoomView(h, owner, local.zoom, local.zoomWidth),
          ),
    })
  },
})
