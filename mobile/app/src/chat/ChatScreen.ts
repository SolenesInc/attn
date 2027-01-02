import {
  AccessibilityInfo,
  BackHandler,
  Dimensions,
  Keyboard,
  KeyboardAvoidingView,
  Modal,
  Pressable,
  VirtualList,
} from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Command from '@effect/ui/Command'
import * as Subscription from '@effect/ui/Subscription'
import { ScrollTarget, ScrollTo } from '@effect/ui/Virtualizer'
import { mermaidBlocksIn } from 'attn-phone-core/asks/markdown'
import { ChatRefused, type ChatView } from 'attn-phone-core/chat/chat'
import {
  hiddenCompactionNotices,
  pickFailureOf,
  pressFailure,
  refusedSendFailure,
  standingFailure,
  type PressFailure,
  type StandingContext,
} from 'attn-phone-core/chat/failure'
import { lookAt, readChangedFiles, readFileDiff, type Look } from 'attn-phone-core/chat/look'
import {
  canContinue,
  chatItems,
  composerAction,
  returnedBy,
  wayTo,
  wordsIn,
  type ChatItem,
  askOfCard,
} from 'attn-phone-core/chat/items'
import { planLimits, type PlanLimit } from 'attn-phone-core/chat/limits'
import { backgroundKey, liveKey, liveWork } from 'attn-phone-core/chat/live'
import { answerOf, answersWithRules, patternWords } from 'attn-phone-core/chat/rules'
import type { ChatAssistantRow, ChatReasoningRow, ChatState } from 'attn-phone-core/chat/rows.generated'
import { counted, tokensShort } from 'attn-phone-core/chat/words'
import { withBroughtNames } from 'attn-phone-core/files'
import {
  homeAttachmentsApi,
  homeFailureApi,
  homeFilesApi,
  homeModelsApi,
  homePushBellApi,
  homeTreeApi,
} from 'attn-phone-core/link'
import { joinedIds, writtenIds, type MentionedIds } from 'attn-phone-core/mentions'
import type { ChatRow } from 'attn-phone-core/chat/rows'
import {
  activePushBell,
  asksOfBot,
  homeBotDetailsApi,
  homeBotsApi,
  isFailed,
  sessionOf,
  workerIsBusy,
  type Home,
  type QueueSession,
} from 'attn-phone-core/queue'
import { Effect, Schema, Stream } from 'effect'
import { ReadUploadGallery, chatDraftAttachmentFailure, type GallerySource } from '../attachments'
import { artifactLink } from '../artifactPage'
import { CopyText } from '../AskScreen'
import { BellLocal, BellPanel, bellAfter, bellSaid, closedBell } from '../Bell'
import { ChainMark, showsChain } from '../AgentTree'
import { SettleButton, UnderHeader } from '../AgentTrack'
import { BotTop, HeaderButton, RingedQuestionSign } from '../Bots'
import { mentionedIn, mentionsShown, wordsShown } from '../mentions'
import { SessionTitle } from '../Reference'
import { sessionFilesOf } from '../sessionFiles'
import {
  AppMessage,
  CallAct,
  FollowedChatView,
  HeldRule,
  PermissionChoice,
  TappedSession,
  Zoom,
  isOwnerMessage,
  type ChatDraft,
  type OwnerModel,
} from '../model'
import {
  activePendingPictures,
  activePictureOrder,
  composerKey,
  emptyChatDraft,
  fieldWords,
  orderedPictures,
} from '../chatDrafts'
import { Owner, hideKeyboard, pageIn, placeFilesCommand, replyFailure } from '../Owner'
import { ZoomView, carries, diagramShown, zoomAfter, zoomWidths } from '../Page'
import { Phone, PhoneError, type HomeCommand } from '../Phone'
import { launchText } from '../QueueScreen'
import { navigationOf, openArtifact } from '../routes'
import { Title, chatDark, chatLight, readable, type ChatPalette, type H } from '../ui'
import { days } from './Clocks'
import { Composer, StopDialog, draftNote, showCaret, showStart } from './Composer'
import { PickFailureBar, PressFailureBar, StandingFailureBar } from './Failure'
import { Icon, SessionMark, Spinner, chatWhere, logoUriOf, type ChatIcon } from './Marks'
import { Limits, LimitsCard, limitsClock } from './Limits'
import { actKey } from './CallActions'
import { leastFeed, LiveCard } from './LiveCard'
import {
  ModelButton,
  ModelReads,
  ModelSheet,
  ModelSheetOver,
  PickModel,
  ReadModels,
  endedRead,
  markedModel,
  modelLogo,
  modelSaid,
  noModelReads,
  openedSheet,
  pickIn,
  showModelTab,
  startedRead,
  turnedTo,
  unreadAgents,
  type ChatOn,
} from './ModelSheet'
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
  MessageImageState,
  ReadMessageGallery,
  failedMessageImages,
  loadMessageImages,
  messageGalleryRequest,
  messageImagesAfter,
  type MessageImageStates,
} from './MessageImages'
import {
  PictureState,
  SaidWithChips,
  failedToLoad,
  galleryOf,
  loadPictures,
  picturesAfter,
  type PictureStates,
} from './Pictures'
import { PlacePanel, panelHeight, standingAt, viewAt } from './Place'
import { ItemView, Retry, fullKey, leastHeight, litFor, parsedRow, type Revoke, type Shown } from './Rows'
import { Sheet, SheetOver, sheetAfter, sheetOf } from './Sheets'
import { TreeButton, TreeOver } from './Tree'

const ChatAsk = Schema.Union([
  Schema.Struct({ ask: Schema.Literals(['readOlder', 'readWaiting', 'readTree', 'reopen']) }),
  Schema.Struct({ ask: Schema.Literal('look'), place: Schema.NullOr(Schema.Finite) }),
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
            else if ('place' in told) chat.look(told.place)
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

export class DismissFailure extends Command.Service<DismissFailure>()('attn/DismissFailure', {
  args: {
    pairingId: Schema.String,
    sessionId: Schema.String,
    requestId: Schema.String,
    target: Schema.optionalKey(Schema.Literals(['run', 'pick'])),
  },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, sessionId, requestId, target }) =>
        phone.followedChat(pairingId, sessionId).pipe(
          Effect.flatMap((chat) =>
            Effect.tryPromise({
              try: () => chat.dismissFailure(requestId, target),
              catch: (error) =>
                new PhoneError({ message: error instanceof Error ? error.message : String(error) }),
            }),
          ),
          Effect.match({
            onSuccess: () => AppMessage.SucceededDismissFailure(target === undefined ? {} : { target }),
            onFailure: ({ message }) =>
              AppMessage.FailedDismissFailure({ message, ...(target === undefined ? {} : { target }) }),
          }),
        )
    }),
  )
}

export class CompactChat extends Command.Service<CompactChat>()('attn/CompactChat', {
  args: { pairingId: Schema.String, sessionId: Schema.String, requestId: Schema.String },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, sessionId, requestId }) =>
        phone
          .request(pairingId, { cmd: 'submit_prompt', session_id: sessionId, text: '/compact' }, requestId)
          .pipe(
            Effect.match({
              onSuccess: (reply) => {
                if (reply.event !== 'submit_result')
                  return AppMessage.FailedCompactChat({ message: replyFailure(reply.event) })
                return reply.delivered
                  ? AppMessage.SucceededCompactChat()
                  : AppMessage.FailedCompactChat({ message: reply.message || 'Not sent.' })
              },
              onFailure: ({ message }) => AppMessage.FailedCompactChat({ message }),
            }),
          )
    }),
  )
}

export class ReadRestored extends Command.Service<ReadRestored>()('attn/ReadRestored', {
  args: { pairingId: Schema.String, sessionId: Schema.String, entry: Schema.Finite },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, sessionId, entry }) =>
        phone.request(pairingId, placeFilesCommand(sessionId, { restored: entry })).pipe(
          Effect.match({
            onSuccess: (reply) => {
              const answer = pageIn(reply, readChangedFiles)
              return 'why' in answer
                ? AppMessage.FailedReadRestored({ entry, message: answer.why })
                : AppMessage.SucceededReadRestored({ entry, files: answer.holds })
            },
            onFailure: ({ message }) => AppMessage.FailedReadRestored({ entry, message }),
          }),
        )
    }),
  )
}

export class ReadDiff extends Command.Service<ReadDiff>()('attn/ReadDiff', {
  args: {
    pairingId: Schema.String,
    sessionId: Schema.String,
    of: Schema.Union([Schema.Struct({ place: Schema.Finite }), Schema.Struct({ restored: Schema.Finite })]),
    path: Schema.String,
  },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, sessionId, of, path }) =>
        phone.request(pairingId, { cmd: 'chat_file_diff', session_id: sessionId, ...of, path }).pipe(
          Effect.match({
            onSuccess: (reply) => {
              const answer = pageIn(reply, readFileDiff)
              return 'why' in answer
                ? AppMessage.FailedReadFileDiff({ path, message: answer.why })
                : AppMessage.SucceededReadFileDiff({ path, diff: answer.holds })
            },
            onFailure: ({ message }) => AppMessage.FailedReadFileDiff({ path, message }),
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
                message: why,
              }),
          }),
        )
    }),
  )
}

export class ActOnCall extends Command.Service<ActOnCall>()('attn/ActOnCall', {
  args: {
    pairingId: Schema.String,
    sessionId: Schema.String,
    requestId: Schema.String,
    call: Schema.String,
    act: CallAct,
  },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, sessionId, requestId, call, act }) =>
        phone.followedChat(pairingId, sessionId).pipe(
          Effect.mapError(({ message }) => ({ refused: false, message })),
          Effect.flatMap((chat) =>
            Effect.tryPromise({
              try: () => chat.act(call, act, requestId),
              catch: (error) => ({
                refused: error instanceof ChatRefused,
                message: error instanceof Error ? error.message : String(error),
              }),
            }),
          ),
          Effect.match({
            onSuccess: () => AppMessage.SucceededCallAct(),
            onFailure: (failed) => AppMessage.FailedCallAct({ call, act, ...failed }),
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
              catch: (error) =>
                new PhoneError({
                  message: error instanceof Error ? error.message : String(error),
                }),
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

const WaitBeforeCardLightEnds = Command.make(
  'attn/WaitBeforeCardLightEnds',
  { args: {}, mode: 'switch' },
  () => Effect.as(Effect.sleep(litFor), AppMessage.CompletedCardLight()),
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
  messageImages: Schema.Record(Schema.String, MessageImageState),
  zoom: Schema.NullOr(Zoom),
  zoomWidth: Schema.NullOr(Schema.Finite),
  toast: Schema.NullOr(Schema.String),
  asked: Schema.ReadonlySet(Schema.String),
  held: Schema.Record(Schema.String, Schema.Array(HeldRule)),
  revokes: Schema.Record(Schema.String, RevokeState),
  continuing: Schema.Boolean,
  tree: Schema.Literals(['closed', 'open', 'closing']),
  reducesMotion: Schema.Boolean,
  limitsOpen: Schema.Boolean,
  readsAloud: Schema.Boolean,
  sheet: Schema.NullOr(Sheet),
  modelReads: ModelReads,
  modelSheet: Schema.NullOr(ModelSheet),
  stop: Schema.NullOr(
    Schema.Struct({
      target: StopTarget,
      status: Schema.Literals(['confirming', 'sent']),
    }),
  ),
  actsSent: Schema.ReadonlySet(Schema.String),
  refused: Schema.NullOr(
    Schema.Struct({
      sentence: Schema.String,
      details: Schema.optionalKey(Schema.String),
      call: Schema.optionalKey(Schema.String),
    }),
  ),
  pressDetailsOpen: Schema.Boolean,
  dismissedFailure: Schema.NullOr(Schema.String),
  dismissingFailure: Schema.Boolean,
  dismissingPickFailure: Schema.Boolean,
  compacting: Schema.Boolean,
  inboxOpen: Schema.Boolean,
  keyboardUp: Schema.Boolean,
  permission: Permission,
  seeking: Schema.NullOr(Schema.String),
  tapped: Schema.NullOr(Schema.String),
  seekingAsk: Schema.NullOr(Schema.String),
  lit: Schema.NullOr(Schema.Struct({ ask: Schema.String, time: Schema.Finite })),
})
type ChatLocal = typeof ChatLocal.Type

/** Where the chat stands on the screen: at the place looked at, or where a message from there is on its way to. */
const lookOf = ({ look, departed }: ChatDraft): Look | null => look ?? departed?.look ?? null

/** Whether the user can look elsewhere, which waits while a message is on its way. */
const looksAround = ({ sending, departed }: ChatDraft) => sending === null && departed === null

const chatOn = (view: ChatView | null, session: QueueSession): ChatOn => {
  const picked = view?.state?.model
  return {
    running: session.agent,
    agent: picked?.harness || session.agent,
    model: picked?.model ?? '',
    effort: picked?.effort ?? '',
  }
}

type Laid = {
  readonly opened: ReadonlySet<string>
  readonly hiddenKey: string
  readonly items: ReadonlyArray<ChatItem>
  readonly keys: ReadonlyArray<string>
  readonly sizes: ReadonlyArray<number>
}

const laidViews = new WeakMap<ChatView, Laid>()

const laidOut = (view: ChatView, opened: ReadonlySet<string>, hiddenNotices?: ReadonlySet<string>): Laid => {
  const hiddenKey =
    hiddenNotices === undefined || hiddenNotices.size === 0 ? '' : [...hiddenNotices].join('\0')
  const known = laidViews.get(view)
  if (known?.opened === opened && known.hiddenKey === hiddenKey) return known
  const items = chatItems(
    hiddenNotices === undefined || hiddenNotices.size === 0 ? view : { ...view, hiddenNotices },
    opened,
  )
  const laid = { opened, hiddenKey, items, keys: items.map(({ key }) => key), sizes: items.map(leastHeight) }
  laidViews.set(view, laid)
  return laid
}

const itemsOf = (view: ChatView, opened: ReadonlySet<string>) => laidOut(view, opened).items

const standingContextOf = (
  view: ChatView | null,
  away: boolean,
  home: Home | undefined,
  session: QueueSession | undefined,
  dismissedId: string | null,
  now: number,
): StandingContext => ({
  rows: view?.rows ?? [],
  status: away ? undefined : view?.state?.status,
  sessionFailure:
    away || view === null || view.status._tag === 'Opening' || session === undefined || !isFailed(session)
      ? null
      : session.failure,
  hasSessionFailure: home !== undefined && home.api >= homeFailureApi,
  dismissedId,
  now,
})

const draftRefusalFailure = (draft: ChatDraft, now: number): PressFailure | undefined => {
  const { refused } = draft
  if (refused === null) return undefined
  switch (refused.kind) {
    case 'send':
      return refusedSendFailure(refused.failure, refused.message, now)
    case 'go_back':
      return refusedSendFailure(refused.failure, refused.message, now, 'Could not go back')
    case 'attach':
      return pressFailure('Could not attach', refused.message)
    case 'clipboard':
      return { sentence: refused.message }
  }
}

const unread = (view: ChatView, opened: ReadonlySet<string>): ReadonlyArray<string> =>
  itemsOf(view, opened).flatMap((item) =>
    item.kind === 'reading' && !view.unfolded.has(item.rowId) ? [item.rowId] : [],
  )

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

const canPickModels = (home: Home, session: QueueSession): boolean =>
  home.api >= homeModelsApi && session.bot === null

const BotHeader = (
  h: H,
  palette: ChatPalette,
  owner: OwnerModel,
  home: Home,
  session: QueueSession,
  live: boolean,
) => {
  const bell = activePushBell(session.pushBell, owner.now)
  const told = home.api >= homeBotsApi
  const question = asksOfBot(home, session)[0] ?? null
  const under = told ? session.description : chatWhere(home.pairing, session, owner.homes.length)
  return BotTop(h, palette, { session, live, question, under }, [
    told && question !== null
      ? HeaderButton(
          h,
          'Go to the question',
          AppMessage.PressedGoToQuestion({ ask: question.id }),
          RingedQuestionSign(h, palette),
        )
      : null,
    home.api >= homeBotDetailsApi && session.bot !== null
      ? HeaderButton(
          h,
          `Open ${session.title}'s details`,
          AppMessage.PressedBotDetails({
            pairingId: home.pairing.id,
            bot: session.bot,
            ...(live && workerIsBusy(home, session.bot) ? { tab: 'workers' } : {}),
          }),
          Icon(h, 'info', 22, palette.text),
        )
      : null,
    home.api >= homePushBellApi
      ? HeaderButton(
          h,
          bellSaid(bell),
          AppMessage.PressedToggleBellMenu(),
          Icon(h, bell?.level === 'none' ? 'bellOff' : 'bell', 21, palette.text),
        ).prop('testID', 'session-bell-button')
      : null,
  ])
}

const Header = (
  h: H,
  palette: ChatPalette,
  owner: OwnerModel,
  home: Home,
  session: QueueSession,
  state: ChatState | undefined,
  live: boolean,
  treeOpen: boolean | undefined,
  limits: { readonly all: ReadonlyArray<PlanLimit>; readonly now: number; readonly open: boolean },
) => {
  const bell = activePushBell(session.pushBell, owner.now)
  const hasLimits = limits.all.length > 0
  const button = (icon: ChatIcon, size: number, color: string, label: string, onPress: AppMessage) =>
    HeaderButton(h, label, onPress, Icon(h, icon, size, color))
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
        h.view.style({ flexDirection: 'row', alignItems: 'center', gap: 10 }).children(
          SessionMark(h, palette, {
            state: session.state,
            live,
            failed: isFailed(session),
            logoUri: logoUriOf(owner.logos, session.agentLogo),
            size: 20,
            ground: palette.page,
          }),
          SessionTitle(
            h,
            session,
            Title(
              h,
              palette,
              palette.text,
              session.crewMemberName ?? (session.title || session.id),
              session.chief,
            ).style({ fontSize: 17, lineHeight: 22 }),
          ),
        ),
        h.view.style({ flexDirection: 'row', alignItems: 'center', gap: 10 }).children(
          showsChain(home, session) ? ChainMark(h, palette, home, session, live) : null,
          h.text
            .prop('numberOfLines', 1)
            .style({ flex: 1, fontSize: 12, lineHeight: 17, color: palette.muted })
            .children(chatWhere(home.pairing, session, owner.homes.length)),
          hasLimits ? null : Meter(h, palette, state),
        ),
        hasLimits
          ? h.view
              .style({ flexDirection: 'row', alignItems: 'center', gap: 5 })
              .children(Meter(h, palette, state), Limits(h, palette, limits.all, limits.now, limits.open))
          : null,
      ),
      treeOpen === undefined ? null : TreeButton(h, palette, treeOpen),
      button(
        'files',
        21,
        palette.text,
        'Files',
        AppMessage.PressedSessionFiles({ pairingId: home.pairing.id, sessionId: session.id }),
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
      SettleButton(h, home, session),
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

const Middle = (h: H, palette: ChatPalette, text: string, spins: boolean, color: string = palette.muted) =>
  h.view
    .style({ flex: 1, alignItems: 'center', justifyContent: 'center', padding: 24, gap: 12 })
    .children(
      spins ? Spinner(h, palette, 20) : null,
      h.text.style({ fontSize: 15, color, textAlign: 'center' }).children(text),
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

const Older = (
  h: H,
  palette: ChatPalette,
  older: { readonly reading: boolean; readonly failed?: string },
  what: { readonly reading: string; readonly failed: string },
) =>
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
              borderColor: older.failed === undefined ? palette.line : palette.errorBorder,
              backgroundColor: palette.surface,
            })
            .children(
              older.failed === undefined ? Spinner(h, palette, 12) : null,
              h.text
                .style({
                  flexShrink: 1,
                  fontSize: 13,
                  color: older.failed === undefined ? palette.muted : palette.error,
                })
                .children(older.failed === undefined ? what.reading : `${what.failed}: ${older.failed}`),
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
    box(`Not live: ${why}`, palette.error, palette.errorBorder, reopens)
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

const rowDiagrams = new WeakMap<ChatRow, ReadonlyArray<string>>()

const diagramsInRow = (row: ChatRow): ReadonlyArray<string> => {
  if (row._tag !== 'assistant' || row.streaming === true) return []
  const known = rowDiagrams.get(row)
  if (known) return known
  const found = mermaidBlocksIn(row.text)
  rowDiagrams.set(row, found)
  return found
}

const listDiagrams = new WeakMap<ReadonlyArray<ChatRow>, ReadonlyArray<string>>()

const diagramsInList = (rows: ReadonlyArray<ChatRow>): ReadonlyArray<string> => {
  const known = listDiagrams.get(rows)
  if (known) return known
  const diagrams = new Set<string>()
  for (const row of rows) {
    for (const diagram of diagramsInRow(row)) diagrams.add(diagram)
  }
  const result = [...diagrams]
  listDiagrams.set(rows, result)
  return result
}

const mermaidDiagrams = new WeakMap<ChatView, ReadonlyArray<string>>()

const mermaidDiagramsIn = (view: ChatView): ReadonlyArray<string> => {
  const known = mermaidDiagrams.get(view)
  if (known) return known
  const lists: Array<ReadonlyArray<ChatRow>> = [view.rows]
  if (view.looked !== undefined && view.looked.rows.length > 0) lists.push(view.looked.rows)
  for (const work of view.unfolded.values()) {
    if (work.rows.length > 0) lists.push(work.rows)
  }
  let result: ReadonlyArray<string>
  if (lists.length === 1) {
    result = diagramsInList(lists[0]!)
  } else {
    const diagrams = new Set<string>()
    for (const shown of lists) {
      for (const diagram of diagramsInList(shown)) diagrams.add(diagram)
    }
    result = [...diagrams]
  }
  mermaidDiagrams.set(view, result)
  return result
}

const listIds = new WeakMap<ReadonlyArray<ChatRow>, MentionedIds>()

const idsInList = (rows: ReadonlyArray<ChatRow>): MentionedIds => {
  const known = listIds.get(rows)
  if (known) return known
  const result = joinedIds(
    rows.flatMap((row) => (row._tag === 'assistant' || row._tag === 'reasoning' ? [idsInRow(row)] : [])),
  )
  listIds.set(rows, result)
  return result
}

const viewIds = new WeakMap<ChatView, MentionedIds>()

const idsInRows = (view: ChatView): MentionedIds => {
  const known = viewIds.get(view)
  if (known) return known
  const lists: Array<ReadonlyArray<ChatRow>> = [view.rows]
  if (view.looked !== undefined && view.looked.rows.length > 0) lists.push(view.looked.rows)
  for (const work of view.unfolded.values()) {
    if (work.rows.length > 0) lists.push(work.rows)
  }
  const result = joinedIds(lists.map(idsInList))
  viewIds.set(view, result)
  return result
}

const Feed = (
  h: H,
  shown: Shown,
  local: ChatLocal,
  view: ChatView,
  pills: boolean,
  carrying: boolean,
  hiddenNotices: ReadonlySet<string> | undefined,
) => {
  const { items, keys, sizes } = laidOut(view, local.opened, hiddenNotices)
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
              ...readable,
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
              element: h.view.key(item.key).children(ItemView(h, shown, item, items[index + 1])),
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
  view: ChatView | null,
  session: QueueSession,
  pills: boolean,
  carrying: boolean,
  hiddenNotices: ReadonlySet<string> | undefined,
) => {
  const { palette } = shown
  if (view?.status._tag === 'Unserved') return Middle(h, palette, view.status.reason, false, palette.error)
  if (view?.state === undefined) {
    if (session.launch) {
      const starts = session.launch.error === null
      return Middle(h, palette, launchText(session.launch), starts, starts ? palette.muted : palette.error)
    }
    return view === null || view.status._tag === 'Opening'
      ? Middle(h, palette, 'Opening the chat…', true)
      : h.view.style({ flex: 1 })
  }
  return laidOut(view, local.opened, hiddenNotices).items.length === 0 && !view.older.more
    ? Middle(h, palette, view.looked ? 'The start of this chat.' : 'No messages yet.', false)
    : Feed(h, shown, local, view, pills, carrying, hiddenNotices)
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
        diagrams: view === null ? [] : mermaidDiagramsIn(view),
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
    messageImages: {},
    zoom: null,
    zoomWidth: null,
    toast: null,
    asked: new Set<string>(),
    held: {},
    revokes: {},
    continuing: false,
    tree: 'closed' as const,
    reducesMotion: false,
    limitsOpen: false,
    readsAloud: false,
    sheet: null,
    modelReads: noModelReads,
    modelSheet: null,
    stop: null,
    actsSent: new Set<string>(),
    refused: null,
    pressDetailsOpen: false,
    dismissedFailure: null,
    dismissingFailure: false,
    dismissingPickFailure: false,
    compacting: false,
    inboxOpen: false,
    keyboardUp: false,
    permission: noPermission,
    seeking: null,
    tapped: props.call ?? null,
    seekingAsk: props.ask ?? null,
    lit: null,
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
    const draft = $.reads.owner.chatDrafts[composerKey(props)] ?? emptyChatDraft
    const home = $.reads.owner.homes.find((candidate) => candidate.pairing.id === props.pairingId)
    const session = sessionOf(home, props.sessionId)
    const on = session && chatOn(model.view, session)
    const readModels = (from: ModelReads, agents: ReadonlyArray<string>, renew: boolean) => {
      let reads = from
      const run = agents.map((agent) => {
        reads = startedRead(reads, agent)
        return ReadModels.make({ ...props, agent, read: reads.asked, renew })
      })
      return { modelReads: reads, run }
    }
    const readsModels =
      home !== undefined &&
      session !== undefined &&
      canPickModels(home, session) &&
      home.status === 'online' &&
      !session.offline
    const showModels = (modelSheet: ModelSheet) => {
      if (!readsModels) return $.evolve({ modelSheet })
      const { modelReads, run } = readModels(model.modelReads, [modelSheet.agent], true)
      return $.evolve({ modelSheet, modelReads }).run(...run)
    }
    const clearPress = { refused: null, pressDetailsOpen: false }
    const startPress = (changes: Partial<ChatLocal>) => {
      const next = $.evolve({ ...clearPress, ...changes })
      return draft.refused === null ? next : next.send(Owner, AppMessage.DismissedDraftRefusal(props))
    }
    const away = lookOf(draft) !== null
    const latest = model.view?.state?.place
    const seen = model.view && viewAt(model.view, away)
    const movedTo = (changes: Partial<ChatLocal>, look: Look | null) =>
      $.evolve(changes)
        .send(Owner, AppMessage.LookedAt({ ...props, look }))
        .run(tell({ ask: 'look', place: look && look.place }))
    const closing = model.reducesMotion ? ('closed' as const) : ('closing' as const)
    const latestAgain = (changes: Partial<ChatLocal>) =>
      draft.look === null ? $.evolve(changes) : movedTo(changes, null)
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
    const soughtCard = (view: ChatView | null, ask: string | null) => {
      if (ask === null || view?.state === undefined) return { found: { seekingAsk: ask }, run: [] }
      const items = itemsOf(view, model.opened)
      const card = items.find((item) => item.kind === 'card' && askOfCard(item.row) === ask)
      if (card === undefined) {
        const reads = view.older.more && !view.older.reading && view.older.failed === undefined
        return {
          found: { seekingAsk: view.older.more ? ask : null },
          run: reads ? [tell({ ask: 'readOlder' })] : [],
        }
      }
      const time = Number(model.scrollTo.id) + 1
      return {
        found: {
          seekingAsk: null,
          following: items.findLast(({ kind }) => kind !== 'turnEnd') === card,
          scrollTo: { target: ScrollTarget.Key({ key: card.key }), align: 'center' as const, id: time },
          lit: { ask, time },
        },
        run: [WaitBeforeCardLightEnds.make()],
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
        const { stops, departures } = draft
        const returned =
          stops.length + departures.length === 0 ? [] : returnedBy(view.rows, stops, departures)
        const place = view.state?.place
        const stays = draft.look !== null && view.state !== undefined
        const comesBack =
          stays &&
          (place === undefined ||
            seeking !== null ||
            (draft.look?.edits === null && draft.look.place === place))
        const wentOn = draft.departed !== null && place !== undefined && place !== draft.departed.latest
        const wanted = comesBack || wentOn ? null : (lookOf(draft)?.place ?? null)
        const looksAt = view.looking?.place ?? view.looked?.place ?? null
        const shownView = viewAt(view, wanted !== null)
        const arrived = view.looked?.place !== before?.looked?.place
        const { permission, run } = faced(followed)
        const sought = soughtIn(view, opened, seeking)
        const soughtAsk = soughtCard(view, model.seekingAsk)
        const models = readModels(
          model.modelReads,
          readsModels && session !== undefined && view.status._tag === 'Live' && view.state !== undefined
            ? unreadAgents(
                model.modelReads,
                [chatOn(view, session).agent, ...(model.modelSheet ? [model.modelSheet.agent] : [])],
                cameLive,
              )
            : [],
          false,
        )
        const failed = cameLive ? failedToLoad(model.pictures, Object.keys(model.pictures)) : []
        const loading = loadPictures(model.pictures, props, failed)
        const failedImages = cameLive ? failedMessageImages(model.messageImages) : []
        const loadingImages = loadMessageImages(model.messageImages, props, failedImages)
        const shown = $.evolve({
          view,
          permission,
          modelReads: models.modelReads,
          tapped: unsettled ? tapped : null,
          ...(stopOver ? { stop: null } : {}),
          ...(view.state?.status !== 'idle' && model.dismissedFailure !== null
            ? { dismissedFailure: null }
            : {}),
          inboxOpen: model.inboxOpen && (view.state?.inbox ?? []).length > 0,
          ...(failed.length > 0 ? { pictures: loading.pictures } : {}),
          ...(failedImages.length > 0 ? { messageImages: loadingImages.images } : {}),
          asked: unasked.length === 0 ? asked : new Set([...asked, ...unasked]),
          ...(follows || arrived || wentOn ? toEnd(model) : {}),
          ...(toast === undefined ? {} : { toast }),
          ...sought.found,
          ...soughtAsk.found,
        }).run(
          ...soughtAsk.run,
          ...(seeking === null ? readFolds(shownView, opened) : sought.run),
          ...readRules(unasked),
          ...models.run,
          ...loading.run,
          ...loadingImages.run,
          ...run,
          ...(toast === undefined ? [] : [WaitBeforeCopyToastEnds.make()]),
          ...(wanted === looksAt ? [] : [tell({ ask: 'look', place: wanted })]),
        )
        const given =
          returned.length === 0
            ? shown
            : shown.send(Owner, AppMessage.ReturnedWords({ ...props, returned })).run(showCaret)
        if (wentOn) return given.send(Owner, AppMessage.WentOn(props))
        if (comesBack) return given.send(Owner, AppMessage.LookedAt({ ...props, look: null }))
        const rested = view.state?.status === 'idle' && (cameLive || before?.state?.status !== 'idle')
        return rested && draft.look !== null ? given.send(Owner, AppMessage.RestedAtPlace(props)) : given
      }
      case 'ReachedDay':
        return $.evolve({ now: message.now })
      case 'ReachedLimits': {
        const { now } = message
        const limitsOpen = model.limitsOpen && planLimits(model.view?.state, now).length > 0
        return $.evolve({ now, limitsOpen })
      }
      case 'PressedLimits':
        return $.evolve({ limitsOpen: !model.limitsOpen, bellOpen: false })
      case 'ScrolledChat': {
        const { first, atEnd, scrolling } = message
        const reachedEnd = model.reachedEnd || atEnd
        const older = seen?.older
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
        const standingRow = standingFailure(
          standingContextOf(
            seen,
            away,
            home,
            session,
            model.dismissedFailure,
            Math.max(model.now, $.reads.owner.now),
          ),
        )?.row
        const pickRow = away ? undefined : pickFailureOf(seen?.state?.pick_failure)?.row
        const staysAtEnd =
          (key === liveKey ||
            key === backgroundKey ||
            (standingRow !== undefined && key === standingRow) ||
            (pickRow !== undefined && key === pickRow)) &&
          (model.atEnd || model.following)
        if (!model.opened.has(key)) {
          const opened = new Set(model.opened).add(key)
          return $.evolve({
            opened,
            ...(staysAtEnd ? toEnd(model) : { following: false, scrollTo: staying(model) }),
          }).run(...readFolds(seen, opened))
        }
        const rowIds = seen?.unfolded.has(key) ? [key] : []
        const message_ = [...model.long].find((rowId) => fullKey(rowId) === key)
        return $.evolve({
          opened: without(model.opened, [key]),
          ...(staysAtEnd
            ? toEnd(model)
            : {
                following: false,
                scrollTo:
                  message_ === undefined
                    ? staying(model)
                    : {
                        target: ScrollTarget.Key({ key: message_ }),
                        align: 'nearest',
                        id: Number(model.scrollTo.id) + 1,
                      },
              }),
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
        return target === undefined || model.stop !== null || model.view?.state?.stoppingSince !== undefined
          ? model
          : $.evolve({ stop: { target, status: 'confirming' as const } }).run(hideKeyboard)
      }
      case 'PressedKeepWorking':
        return model.stop?.status === 'confirming' ? $.evolve({ stop: null }) : model
      case 'PressedConfirmStop': {
        const { requestId } = message
        if (model.stop?.status !== 'confirming') return model
        const { target } = model.stop
        return startPress({ stop: { target, status: 'sent' as const } })
          .run(StopChat.make({ ...props, requestId, target }))
          .send(Owner, AppMessage.StoppedChat({ ...props, requestId }))
      }
      case 'SucceededStopChat':
        return model
      case 'FailedStopChat': {
        const { requestId, refused, message: why } = message
        const failed = $.evolve({
          stop: null,
          refused: pressFailure('Could not stop', why),
          pressDetailsOpen: false,
        })
        return refused ? failed.send(Owner, AppMessage.RefusedStop({ ...props, requestId })) : failed
      }
      case 'PressedCallAct': {
        const { call, act, requestId } = message
        const key = actKey(call, act)
        if (model.actsSent.has(key)) return model
        return startPress({ actsSent: new Set([...model.actsSent, key]) }).run(
          ActOnCall.make({ ...props, requestId, call, act }),
        )
      }
      case 'SucceededCallAct':
        return model
      case 'FailedCallAct': {
        const { call, act, refused, message: why } = message
        const unsent = act === 'stop' ? 'Could not stop it' : 'Could not move it to the background'
        return $.evolve({
          actsSent: new Set(without(model.actsSent, [actKey(call, act)])),
          refused: refused ? pressFailure(why) : pressFailure(unsent, why),
          pressDetailsOpen: false,
        })
      }
      case 'PressedTree': {
        if (model.tree !== 'open')
          return $.evolve({ tree: 'open' as const, bellOpen: false, limitsOpen: false }).run(hideKeyboard)
        return $.evolve({ tree: closing })
      }
      case 'FadedTree':
        return model.tree === 'closing' ? $.evolve({ tree: 'closed' as const }) : model
      case 'LearnedReduceMotion':
        return $.evolve({ reducesMotion: message.reduced })
      case 'LearnedScreenReader':
        return $.evolve({ readsAloud: message.runs })
      case 'PressedReadTree':
        return $.run(tell({ ask: 'readTree' }))
      case 'PressedPlace':
      case 'PressedVersion': {
        if (latest === undefined || !looksAround(draft)) return model
        const { entry } = message
        const place = message._tag === 'PressedPlace' ? entry : (model.view?.tree?.newest.get(entry) ?? entry)
        const next = {
          ...clearPress,
          tree: model.tree === 'open' ? closing : model.tree,
          ...toEnd(model),
        }
        return movedTo(next, place === latest ? null : lookAt(place))
      }
      case 'PressedEditMessage': {
        const row = seen?.rows.find(({ id }) => id === message.rowId)
        const place = row?._tag === 'user' ? model.view?.tree?.places.get(row.entry) : undefined
        if (latest === undefined || row?._tag !== 'user' || !place || !looksAround(draft)) return model
        const next = { ...clearPress, ...toEnd(model) }
        return movedTo(next, lookAt(place.after, wordsIn(row))).run(showCaret)
      }
      case 'PressedLatest':
        return movedTo({ ...clearPress, ...toEnd(model) }, null)
      case 'PressedShowFiles':
        return $.evolve({ sheet: sheetOf({ shows: 'files' }) }).run(hideKeyboard)
      case 'PressedShowSummary':
        return $.evolve({ sheet: sheetOf({ shows: 'summary' }) }).run(hideKeyboard)
      case 'PressedShowSentSummary':
        return $.evolve({ sheet: sheetOf({ shows: 'sent summary', text: message.text }) }).run(hideKeyboard)
      case 'PressedShowRestored':
        return $.evolve({
          sheet: sheetOf({ shows: 'restored', entry: message.entry, files: null }),
        }).run(hideKeyboard, ReadRestored.make({ ...props, entry: message.entry }))
      case 'PressedCloseSheet':
        return $.evolve({ sheet: null })
      case 'PressedRemoveSummary':
        return $.evolve({ sheet: null }).send(Owner, message)
      case 'PressedChangedFile': {
        const { path } = message
        const { sheet } = model
        if (sheet === null) return model
        const known = sheet.diffs[path]
        const again = known !== undefined && 'failed' in known
        if (sheet.file === path && !again) return $.evolve({ sheet: { ...sheet, file: null } })
        const { [path]: _, ...others } = sheet.diffs
        const opened = $.evolve({ sheet: { ...sheet, file: path, diffs: again ? others : sheet.diffs } })
        const of =
          sheet.shown.shows === 'restored'
            ? { restored: sheet.shown.entry }
            : draft.look && { place: draft.look.place }
        return of === null || (known !== undefined && !again)
          ? opened
          : opened.run(ReadDiff.make({ ...props, of, path }))
      }
      case 'PressedShowStart':
        return $.run(showStart)
      case 'PressedContinueChat': {
        if (model.continuing) return model
        return startPress({ continuing: true, ...toEnd(model) }).run(ContinueChat.make(props))
      }
      case 'SucceededContinueChat':
        return $.evolve({ continuing: false })
      case 'FailedContinueChat':
        return $.evolve({
          continuing: false,
          refused: pressFailure('Could not continue', message.message),
          pressDetailsOpen: false,
        })
      case 'PressedDismissFailure': {
        if (away || session === undefined) return model
        if (message.target === 'pick') {
          if (
            model.dismissingPickFailure ||
            home === undefined ||
            home.api < homeFailureApi ||
            model.view?.state?.pick_failure === undefined
          )
            return model
          return startPress({ dismissingPickFailure: true }).run(
            DismissFailure.make({ ...props, requestId: message.requestId, target: 'pick' }),
          )
        }
        if (model.dismissingFailure) return model
        if (home !== undefined && home.api >= homeFailureApi) {
          if (session.failure === null || !isFailed(session)) return model
          return startPress({ dismissingFailure: true }).run(
            DismissFailure.make({ ...props, requestId: message.requestId }),
          )
        }
        const standing = standingFailure(
          standingContextOf(
            seen,
            away,
            home,
            session,
            model.dismissedFailure,
            Math.max(model.now, $.reads.owner.now),
          ),
        )
        if (standing?.row === undefined) return model
        return startPress({ dismissedFailure: standing.row })
      }
      case 'SucceededDismissFailure':
        return $.evolve(
          message.target === 'pick' ? { dismissingPickFailure: false } : { dismissingFailure: false },
        )
      case 'FailedDismissFailure':
        return $.evolve({
          ...(message.target === 'pick' ? { dismissingPickFailure: false } : { dismissingFailure: false }),
          refused: pressFailure('Could not close this card', message.message),
          pressDetailsOpen: false,
        })
      case 'PressedModels':
        return on === undefined ? model : showModels(openedSheet(on)).run(hideKeyboard)
      case 'PressedCloseModels':
        return $.evolve({ modelSheet: null })
      case 'PressedModelAgent': {
        const { modelSheet } = model
        if (modelSheet === null || on === undefined || modelSheet.agent === message.agent) return model
        return showModels(turnedTo(modelSheet, on, message.agent))
      }
      case 'PlacedModelAgent':
        return model.modelSheet === null
          ? model
          : $.evolve({ modelSheet: { ...model.modelSheet, placed: true } }).run(showModelTab(message.x))
      case 'PressedModel':
        return model.modelSheet === null
          ? model
          : $.evolve({ modelSheet: markedModel(model.modelSheet, model.modelReads, message.model) })
      case 'PressedMoreModels': {
        const { modelSheet } = model
        if (modelSheet === null) return model
        return $.evolve({
          modelSheet: { ...modelSheet, unfolded: new Set([...modelSheet.unfolded, message.group]) },
        })
      }
      case 'PressedEffort':
        return model.modelSheet === null
          ? model
          : $.evolve({ modelSheet: { ...model.modelSheet, effort: message.effort } })
      case 'PressedReadModels':
        return model.modelSheet === null ? model : showModels(model.modelSheet)
      case 'SucceededReadModels': {
        const { agent, read, models } = message
        const modelReads = endedRead(model.modelReads, agent, read, { models })
        if (modelReads === model.modelReads) return model
        const hashes = models.agents.flatMap(({ logo }) => (logo === null ? [] : [logo]))
        return $.evolve({ modelReads }).send(Owner, AppMessage.SawAgentLogos({ pairingId, hashes }))
      }
      case 'FailedReadModels':
        return $.evolve({
          modelReads: endedRead(model.modelReads, message.agent, message.read, { failed: message.message }),
        })
      case 'PressedUseModel': {
        const pick = model.modelSheet && on ? pickIn(model.modelSheet, model.modelReads, on) : undefined
        if (pick === undefined) return model
        return startPress({ modelSheet: null }).run(
          PickModel.make({ ...props, requestId: message.requestId, pick }),
        )
      }
      case 'SucceededPickModel':
        return model
      case 'FailedPickModel':
        return $.evolve({
          refused: pressFailure('Could not switch the model', message.message),
          pressDetailsOpen: false,
        })
      case 'PressedCompactChat': {
        if (model.compacting || away) return model
        return startPress({ compacting: true }).run(
          CompactChat.make({ ...props, requestId: message.requestId }),
        )
      }
      case 'SucceededCompactChat':
        return $.evolve({ compacting: false })
      case 'FailedCompactChat':
        return $.evolve({
          compacting: false,
          refused: pressFailure('Could not compact', message.message),
          pressDetailsOpen: false,
        })
      case 'PressedTogglePressDetails':
        return $.evolve({ pressDetailsOpen: !model.pressDetailsOpen })
      case 'PressedDismissPressFailure': {
        if (model.refused !== null) return $.evolve(clearPress)
        if (draft.refused !== null)
          return $.evolve({ pressDetailsOpen: false }).send(Owner, AppMessage.DismissedDraftRefusal(props))
        const attachment = chatDraftAttachmentFailure(draft)
        const next = $.evolve({ pressDetailsOpen: false })
        return attachment === undefined
          ? next
          : next.send(Owner, AppMessage.DismissedAttachmentFailure({ ...props, id: attachment.id }))
      }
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
        return latestAgain({ permission, tapped: null, ...sought.found }).run(...run, ...sought.run)
      }
      case 'PressedFindCall': {
        const sought = soughtIn(model.view, model.opened, message.call)
        return latestAgain(sought.found).run(...sought.run)
      }
      case 'PressedGoToQuestion': {
        const sought = soughtCard(model.view, message.ask)
        return latestAgain(sought.found).run(...sought.run)
      }
      case 'CompletedCardLight':
        return $.evolve({ lit: null })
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
        return startPress({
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
        if (!(call in answering)) return model
        const { [call]: _, ...rest } = answering
        return $.evolve({
          permission: (permission) => ({ ...permission, answering: rest }),
          refused: { ...pressFailure('Could not send your answer', why), call },
          pressDetailsOpen: false,
        })
      }
      case 'PressedChatInbox':
        return $.evolve({ inboxOpen: true })
      case 'PressedCloseChatInbox':
        return $.evolve({ inboxOpen: false })
      case 'SubmittedChatDraft':
        return $.evolve({ ...clearPress, sheet: null, ...toEnd(model) }).send(Owner, message)
      case 'PressedPicture': {
        const gallery = galleryOf(model.pictures, message.ids, message.id)
        return gallery ? $.evolve({ zoom: gallery }) : model
      }
      case 'PressedDraftPicture': {
        const words = fieldWords(draft)
        const slots = orderedPictures(words.pictures, activePendingPictures(draft), activePictureOrder(draft))
        const sources: Array<GallerySource & { readonly id: string }> = []
        const total = slots.length
        for (let index = 0; index < slots.length; index++) {
          const slot = slots[index]!
          if (slot.kind === 'ready') {
            const pic = slot.picture
            const name = total === 1 ? 'Picture' : `Picture ${index + 1}`
            const loaded = model.pictures[pic.id]
            const staged = draft.phoneUploads[pic.id]
            if (loaded?.status === 'loaded') {
              sources.push({ id: pic.id, kind: 'url', url: loaded.url, name })
            } else if (staged !== undefined) {
              sources.push({
                id: pic.id,
                kind: 'upload',
                path: staged.path,
                size: staged.size,
                mediaType: staged.mediaType,
                name,
              })
            }
          } else {
            const pending = slot.pending
            const staged = draft.phoneUploads[pending.id]
            if (staged !== undefined) {
              sources.push({
                id: pending.id,
                kind: 'upload',
                path: staged.path,
                size: staged.size,
                mediaType: staged.mediaType,
                name: pending.name,
              })
            }
          }
        }
        const at = sources.findIndex((source) => source.id === message.id)
        if (at < 0) return model
        const urls = sources.flatMap((source) =>
          source.kind === 'url' ? [{ url: source.url, name: source.name }] : [],
        )
        if (urls.length === sources.length) {
          return $.evolve({
            zoom: {
              kind: 'gallery',
              pictures: urls,
              at,
            },
          })
        }
        return $.run(
          ReadUploadGallery.make({
            sources: sources.map((source) =>
              source.kind === 'url'
                ? { kind: 'url' as const, url: source.url, name: source.name }
                : {
                    kind: 'upload' as const,
                    path: source.path,
                    size: source.size,
                    mediaType: source.mediaType,
                    name: source.name,
                  },
            ),
            at,
          }),
        )
      }
      case 'PressedImage': {
        const gallery = messageGalleryRequest(seen, model.messageImages, message.key, parsedRow)
        return gallery ? $.run(ReadMessageGallery.make(gallery)) : model
      }
      case 'OpenedMessageGallery':
      case 'OpenedUploadGallery':
        return $.evolve({ zoom: { kind: 'gallery', pictures: message.pictures, at: message.at } })
      case 'FailedMessageGallery':
      case 'FailedUploadGallery':
        return $.evolve({ toast: message.message }).run(WaitBeforeCopyToastEnds.make())
      case 'PressedLink': {
        const artifact = artifactLink(message.url)
        return artifact ? $.run(openArtifact({ pairingId, ...artifact })) : $.send(Owner, message)
      }
      case 'OpenedAttachSheet':
      case 'RetriedChatPicture':
      case 'RetriedChatFile':
        return model.refused === null ? $.send(Owner, message) : $.evolve(clearPress).send(Owner, message)
      case 'PressedHideKeyboard':
        return $.run(hideKeyboard)
      case 'ChangedKeyboard':
        return $.evolve({ keyboardUp: message.height > 0 })
      default: {
        const sheet = model.sheet && sheetAfter(model.sheet, message)
        if (sheet) return $.evolve({ sheet })
        const bell = bellAfter(model, message)
        if (bell) return $.evolve({ ...bell, limitsOpen: false })
        const zoom = zoomAfter(message)
        if (zoom) return $.evolve(zoom)
        const loaded = picturesAfter(model.pictures, props, message)
        if (loaded) return $.evolve({ pictures: loaded.pictures }).run(...loaded.run)
        const loadedImages = messageImagesAfter(model.messageImages, props, message)
        if (loadedImages)
          return loadedImages.images === model.messageImages && loadedImages.run.length === 0
            ? model
            : $.evolve({ messageImages: loadedImages.images }).run(...loadedImages.run)
        const go = navigationOf(message)
        return go ? $.run(go) : isOwnerMessage(message) ? $.send(Owner, message) : model
      }
    }
  },
  subscriptions: ({ props: { pairingId, sessionId }, model }) => [
    Keyboard.onChangeAtRest((keyboard) => AppMessage.ChangedKeyboard({ height: keyboard?.height ?? 0 })),
    model.tree === 'open' && BackHandler.onPress(AppMessage.PressedTree()),
    model.limitsOpen && BackHandler.onPress(AppMessage.PressedLimits()),
    limitsClock(model.view?.state, { open: model.limitsOpen, readAloud: model.readsAloud }),
    AccessibilityInfo.onChange('reduceMotion', (reduced) => AppMessage.LearnedReduceMotion({ reduced })),
    AccessibilityInfo.onChange('screenReader', (runs) => AppMessage.LearnedScreenReader({ runs })),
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
    const session = sessionOf(home, open.sessionId)
    if (!home || !session) return h.view
    const draft = owner.chatDrafts[composerKey(open)] ?? emptyChatDraft
    const { look } = draft
    const away = lookOf(draft) !== null
    const view = local.view && viewAt(local.view, away)
    const live = home.status === 'online' && !session.offline
    const sends = live && view?.status._tag === 'Live'
    const state = local.view?.state
    const queued = state?.inbox ?? []
    const calls = local.view?.waiting.calls ?? []
    const now = Math.max(local.now, owner.now)
    const limits = session.bot === null ? planLimits(state, now) : []
    const continues = !away && sends && !local.continuing && canContinue(view)
    const failureContext = standingContextOf(view, away, home, session, local.dismissedFailure, now)
    const standingChatFailure = standingFailure(failureContext)
    const pickChatFailure = away ? undefined : pickFailureOf(state?.pick_failure)
    const showStandingBar =
      standingChatFailure !== undefined &&
      (standingChatFailure.row === undefined || (!local.atEnd && !local.following))
    const hiddenNotices = hiddenCompactionNotices(view?.rows ?? [], standingChatFailure)
    const pressBar: PressFailure | undefined =
      local.refused ?? draftRefusalFailure(draft, now) ?? chatDraftAttachmentFailure(draft)
    const { face } = local.permission
    const reviewCall = face.shows === 'review' ? calls.find(({ id }) => id === face.call) : undefined
    const reviewPressFailure =
      reviewCall !== undefined && local.refused?.call === reviewCall.id ? local.refused : undefined
    const unconfirmedNote = draftNote(draft, home.pairing.homeName)
    const stopping =
      state !== undefined &&
      state.status !== 'idle' &&
      (state.stoppingSince !== undefined || local.stop?.status === 'sent')
    const words = fieldWords(draft)
    const activeFiles = draft.look?.edits
      ? draft.files.filter((file) => file.status !== 'ready')
      : draft.files
    const tree = home.api >= homeTreeApi && state?.place !== undefined ? local.view?.tree : undefined
    const standing = look && state?.place !== undefined ? standingAt(look, state.place, tree) : undefined
    const brief = local.permission.face.shows !== 'nothing'
    const treeOpen = (state?.branches ?? 0) > 1 ? local.tree === 'open' : undefined
    const looking = local.view?.looking
    const pictured =
      words.pictures.length > 0 || activePendingPictures(draft).length > 0 || activeFiles.length > 0
    const hasDraftContent = words.text.trim() !== '' || pictured
    const returned = look?.edits ? 0 : draft.returned
    const picksModels = canPickModels(home, session)
    const on = chatOn(local.view, session)
    const agentName = session.agentName ?? session.agent
    const fits = fieldFits(local.permission, {
      controls: picksModels,
      continues,
      returned: returned > 0,
      pictures: pictured,
      panel: standing ? panelHeight(standing, brief) : 0,
    })
    const shown: Shown = {
      open,
      palette,
      diagram: diagramShown(owner),
      mention: mentionsShown(owner, open.pairingId),
      mentions: wordsShown(owner, open.pairingId),
      files: sessionFilesOf(owner, open),
      state: view?.state,
      failureContext,
      canAct: sends,
      actsSent: local.actsSent,
      dismissingFailure: local.dismissingFailure,
      compacting: local.compacting,
      ringed: calls.length > 1 ? (askedCall(local.permission) ?? calls[0]!.id) : undefined,
      now,
      opened: local.opened,
      long: local.long,
      copied: local.copied,
      pictures: local.pictures as PictureStates,
      messageImages: local.messageImages as MessageImageStates,
      loadsMessageImages: home.api >= homeFilesApi,
      held: local.held,
      revokes: local.revokes as Readonly<Record<string, Revoke>>,
      questions: new Set(
        session.bot === null ? [] : home.asks.filter(({ bot }) => bot === session.bot).map(({ id }) => id),
      ),
      lit: local.lit && { ...local.lit, still: local.reducesMotion },
      tree: sends && looksAround(draft) ? tree : undefined,
    }
    const card =
      view === null || brief
        ? null
        : LiveCard(h, palette, {
            chat: view,
            work: liveWork(view),
            stopping,
            opened: local.opened,
            brief: local.keyboardUp,
            now,
            acting: { sent: local.actsSent, canAct: sends },
          })
    return KeyboardAvoidingView(h, {
      view: (avoiding) =>
        avoiding
          .root(h.view.prop('testID', 'chat').style({ flex: 1, backgroundColor: palette.page }))
          .children(
            session.bot === null
              ? Header(h, palette, owner, home, session, state, live, treeOpen, {
                  all: limits,
                  now,
                  open: local.limitsOpen,
                })
              : BotHeader(h, palette, owner, home, session, live),
            UnderHeader(h, { key: 'under-header', props: open }),
            local.bellOpen
              ? BellPanel(h, palette, open, home, activePushBell(session.pushBell, owner.now), local, owner)
              : null,
            h.view
              .key('chat-room')
              .prop('testID', 'chat-room')
              .style({ flex: 1 })
              .on('layout', ({ layout }) => AppMessage.MeasuredChatRoom({ height: layout.height }))
              .children(
                h.view
                  .key('feed')
                  .style({ flex: 1, minHeight: card === null || local.keyboardUp ? 0 : leastFeed })
                  .children(
                    Body(
                      h,
                      shown,
                      local,
                      view,
                      session,
                      queued.length > 0 || continues,
                      carries(owner),
                      hiddenNotices,
                    ),
                    away && looking
                      ? Older(
                          h,
                          palette,
                          {
                            reading: looking.failed === undefined,
                            ...(looking.failed === undefined ? {} : { failed: looking.failed }),
                          },
                          { reading: 'Reading this branch…', failed: 'Couldn’t read this branch' },
                        )
                      : view?.state
                        ? Older(h, palette, view.older, {
                            reading: 'Reading earlier messages…',
                            failed: 'Couldn’t read more messages',
                          })
                        : null,
                    Floats(h, palette, liftOf(owner.dark), {
                      queued: queued.length,
                      continues,
                      atEnd: local.atEnd || !view?.state,
                    }),
                  ),
                PermissionPanel(h, palette, local.permission, calls, sends, {
                  tray: pictured && fits.tray,
                  controls: picksModels,
                }),
                Banner(h, palette, home, session, local.view),
                card,
                showStandingBar
                  ? StandingFailureBar(h, palette, standingChatFailure!, {
                      key: standingChatFailure!.row ?? standingChatFailure!.kind,
                      open: local.opened.has(standingChatFailure!.row ?? standingChatFailure!.kind),
                      canAct: sends,
                      dismissing: local.dismissingFailure,
                      compacting: local.compacting,
                    })
                  : null,
                pickChatFailure !== undefined
                  ? PickFailureBar(h, palette, pickChatFailure, {
                      key: pickChatFailure.row!,
                      open: local.opened.has(pickChatFailure.row!),
                      dismissing: local.dismissingPickFailure,
                    })
                  : null,
                pressBar !== undefined && reviewPressFailure === undefined
                  ? PressFailureBar(h, palette, pressBar, { open: local.pressDetailsOpen })
                  : null,
                unconfirmedNote !== ''
                  ? h.text
                      .key('unconfirmed-note')
                      .prop('accessibilityLiveRegion', 'polite')
                      .style({
                        fontSize: 13,
                        color: palette.muted,
                        paddingHorizontal: 16,
                        paddingBottom: 6,
                      })
                      .children(unconfirmedNote)
                  : null,
                Composer(h, palette, open, draft, {
                  bot: session.bot === null ? null : session.title,
                  action:
                    local.view === null ? 'Send' : composerAction(local.view, hasDraftContent, look !== null),
                  place: standing && {
                    panel: PlacePanel(h, palette, open, standing, {
                      works: state?.status !== 'idle',
                      writesNotes: state?.writesNotes === true,
                      brief,
                    }),
                    goesOn: standing.goesOn,
                  },
                  latest: state?.place ?? null,
                  live: sends,
                  model: picksModels
                    ? ModelButton(
                        h,
                        palette,
                        modelSaid(local.modelReads, on, agentName),
                        modelLogo(local.modelReads, on, owner.logos, session.agentLogo),
                      )
                    : null,
                  canAttach: home.api >= homeAttachmentsApi,
                  stops: !stopping && state?.stopTarget !== undefined,
                  stopping,
                  hidden: isWriting(local.permission),
                  fits,
                  pictures: local.pictures as PictureStates,
                }),
                local.tree === 'closed' || state?.place === undefined
                  ? null
                  : TreeOver(
                      h,
                      palette,
                      local.view ?? {},
                      { here: look ? look.place : state.place, latest: state.place },
                      { open: local.tree === 'open', still: local.reducesMotion },
                    ),
                local.limitsOpen && limits.length > 0 ? LimitsCard(h, palette, limits, now) : null,
              ),
            local.toast === null ? null : Toast(h, palette, local.toast),
            local.inboxOpen ? Inbox(h, palette, queued) : null,
            local.stop?.status === 'confirming'
              ? StopDialog(h, palette, session.crewMemberName ?? (session.title || session.id), queued)
              : null,
            PermissionReview(
              h,
              palette,
              local.permission,
              calls,
              sends,
              reviewPressFailure === undefined
                ? undefined
                : { failure: reviewPressFailure, detailsOpen: local.pressDetailsOpen },
            ),
            local.sheet ? SheetOver(h, palette, open, local.sheet, standing) : null,
            local.modelSheet
              ? ModelSheetOver(h, palette, local.modelSheet, {
                  on,
                  agentName,
                  working: state !== undefined && state.status !== 'idle',
                  reads: local.modelReads,
                  logos: owner.logos,
                  gone:
                    home.status !== 'online'
                      ? home.pairing.homeName
                      : session.offline || local.view?.status._tag === 'Away'
                        ? (session.host ?? home.pairing.homeName)
                        : null,
                })
              : null,
            ZoomView(h, owner, local.zoom, local.zoomWidth),
          ),
    })
  },
})
