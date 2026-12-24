import * as UiSchema from '@effect/ui/UiSchema'
import { Draft, PhoneAsk, Proposal } from 'attn-phone-core/asks/ask'
import { GardenSeed, SeedDetail, SeedStatus, Verb } from 'attn-phone-core/garden/seed'
import { DraftCopy, Kept, Words } from 'attn-phone-core/chat/draft'
import { WaitRequest } from 'attn-phone-core/garden/wait'
import { Pairing } from 'attn-phone-core/pairing'
import {
  CrewMemberBetweenSessions,
  Home,
  KnownPushBellScope,
  KnownPushLevel,
  PushPrefs,
  PushRules,
  QueueSession,
} from 'attn-phone-core/queue'
import type { ChatView } from 'attn-phone-core/chat/chat'
import { terminalKeys } from 'attn-phone-core/terminal/keys'
import { artifactKeys } from './artifactPage'
import { Schema } from 'effect'
import { PushToken } from 'attn-phone-core/push'
import { OpenedFile, SavedFile } from './savedFiles'

export const FollowedChatView = Schema.declare((input): input is ChatView => typeof input === 'object')

export const PermissionChoice = Schema.Literals(['now', 'session', 'always', 'refuse'])
export type PermissionChoice = typeof PermissionChoice.Type

export const HeldRule = Schema.Struct({
  id: Schema.String,
  answer: Schema.String,
  pattern: Schema.String,
  tool: Schema.String,
  scope: Schema.String,
  madeIn: Schema.String,
  madeAt: Schema.Finite,
})
export type HeldRule = typeof HeldRule.Type

const PairingFlow = Schema.Literals(['idle', 'scanning', 'pairing', 'failed'])

export const Forget = Schema.Union([
  Schema.Struct({ status: Schema.Literal('revoking') }),
  Schema.Struct({ status: Schema.Literal('unrevoked'), message: Schema.String }),
])
export type Forget = typeof Forget.Type

export const CrewStart = Schema.Union([
  Schema.Struct({ status: Schema.Literal('starting') }),
  Schema.Struct({ status: Schema.Literal('refused'), message: Schema.String }),
])
export type CrewStart = typeof CrewStart.Type

export const ImageState = Schema.Union([
  Schema.Struct({ status: Schema.Literal('loading') }),
  Schema.Struct({
    status: Schema.Literal('loaded'),
    url: Schema.String,
    still: Schema.String,
    width: Schema.Finite,
    height: Schema.Finite,
  }),
  Schema.Struct({ status: Schema.Literal('failed'), message: Schema.String, retry: Schema.Boolean }),
])
export type ImageState = typeof ImageState.Type

export const DiagramState = Schema.Union([
  Schema.Struct({ status: Schema.Literal('loading') }),
  Schema.Struct({
    status: Schema.Literal('rendered'),
    svg: Schema.String,
    width: Schema.Finite,
    height: Schema.Finite,
  }),
  Schema.Struct({ status: Schema.Literal('failed'), message: Schema.String }),
])
export type DiagramState = typeof DiagramState.Type

export const GalleryPicture = Schema.Struct({ url: Schema.String, name: Schema.String })
export type GalleryPicture = typeof GalleryPicture.Type

export const Zoom = Schema.Union([
  Schema.Struct({
    kind: Schema.Literal('gallery'),
    pictures: Schema.Array(GalleryPicture),
    at: Schema.Finite,
  }),
  Schema.Struct({ kind: Schema.Literal('diagram'), svg: Schema.String }),
])
export type Zoom = typeof Zoom.Type

const AnswerState = Schema.Union([
  Schema.Struct({ status: Schema.Literal('sending') }),
  Schema.Struct({ status: Schema.Literal('failed'), message: Schema.String }),
])

export const SeedPage = Schema.Union([
  Schema.Struct({ status: Schema.Literal('loading') }),
  Schema.Struct({ status: Schema.Literal('loaded'), detail: SeedDetail }),
  Schema.Struct({ status: Schema.Literal('failed'), message: Schema.String }),
])
export type SeedPage = typeof SeedPage.Type

export const NoteDraft = Schema.Struct({ text: Schema.String, sending: Schema.Boolean, error: Schema.String })
export type NoteDraft = typeof NoteDraft.Type

export const MoveDraft = Schema.Struct({
  verb: Verb,
  text: Schema.String,
  sending: Schema.Boolean,
  error: Schema.String,
})
export type MoveDraft = typeof MoveDraft.Type

export const Copied = Schema.Struct({ text: Schema.String, failure: Schema.NullOr(Schema.String) })
export type Copied = typeof Copied.Type

export const SeedMention = Schema.Struct({ text: Schema.String, seed_id: Schema.String })

export const Composer = Schema.Struct({ text: Schema.String, sending: Schema.Boolean, note: Schema.String })
export type Composer = typeof Composer.Type

export const ChatDraft = Schema.Struct({
  ...Words.fields,
  note: Schema.String,
  returned: Schema.Finite,
  sending: Schema.NullOr(
    Schema.Struct({
      requestId: Schema.String,
      ...Words.fields,
      afterTurn: Schema.Boolean,
      unconfirmed: Schema.Boolean,
    }),
  ),
  stops: Schema.Array(Schema.String),
  putAhead: Schema.NullOr(Schema.Struct({ words: Schema.String, of: Schema.String })),
  kept: Kept,
})
export type ChatDraft = typeof ChatDraft.Type

export const HomeChatDraft = Schema.Struct({
  sessionId: Schema.String,
  generation: Schema.Finite,
  words: Words,
})
export type HomeChatDraft = typeof HomeChatDraft.Type

export const OpenSession = Schema.Struct({ pairingId: Schema.String, sessionId: Schema.String })
export type OpenSession = typeof OpenSession.Type

export const TappedSession = Schema.Struct({ ...OpenSession.fields, call: Schema.optional(Schema.String) })

export const PushSync = Schema.Struct({ sessions: Schema.Boolean, asks: Schema.Boolean })
export type PushSync = typeof PushSync.Type

export const PushControlState = Schema.Union([
  Schema.Struct({ status: Schema.Literal('sending') }),
  Schema.Struct({ status: Schema.Literal('failed'), message: Schema.String }),
])
export type PushControlState = typeof PushControlState.Type

/** The seeds and sessions that a screen's texts name. */
export const Mentioned = Schema.Struct({
  pairingId: Schema.String,
  seeds: Schema.Array(Schema.String),
  sessions: Schema.Array(Schema.String),
})
export type Mentioned = typeof Mentioned.Type

/** What the home knows of a seed or session that the phone's garden and sessions lack. */
export const LookedUp = Schema.Union([
  Schema.Struct({ found: Schema.Literals(['asking', 'nothing', 'closed']) }),
  Schema.Struct({ found: Schema.Literal('seed'), status: SeedStatus }),
])
export type LookedUp = typeof LookedUp.Type

export const SeedVisuals = Schema.Struct({
  markdowns: Schema.Array(Schema.String),
  diagrams: Schema.Array(Schema.String),
  mentioned: Schema.Array(Mentioned),
  /** Whether the screen says how long ago things happened, which the clock keeps true. */
  ages: Schema.Boolean,
})
export type SeedVisuals = typeof SeedVisuals.Type

export const TodoToggleState = Schema.Struct({
  blockId: Schema.NullOr(Schema.String),
  checked: Schema.Boolean,
  error: Schema.String,
})
export type TodoToggleState = typeof TodoToggleState.Type

export const OwnerModel = Schema.Struct({
  composers: Schema.Record(Schema.String, Composer),
  chatDrafts: Schema.Record(Schema.String, ChatDraft),
  dark: Schema.Boolean,
  os: Schema.String,
  loaded: Schema.Boolean,
  unreadablePairings: Schema.String,
  foreground: Schema.Boolean,
  homes: Schema.Array(Home),
  crewStarts: Schema.Record(Schema.String, CrewStart),
  forgets: Schema.Record(Schema.String, Forget),
  pairingFlow: PairingFlow,
  pairingMessage: Schema.String,
  typedCode: Schema.String,
  now: Schema.Finite,
  drafts: Schema.Record(Schema.String, Draft),
  answering: Schema.Record(Schema.String, AnswerState),
  images: Schema.Record(Schema.String, ImageState),
  diagrams: Schema.Record(Schema.String, DiagramState),
  seedNotes: Schema.Record(Schema.String, NoteDraft),
  seedChanges: Schema.Record(Schema.String, Schema.Finite),
  gardenChanges: Schema.Record(Schema.String, Schema.Finite),
  seedVisuals: Schema.Array(SeedVisuals),
  lookedUp: Schema.Record(Schema.String, LookedUp),
  waitRequests: Schema.Record(Schema.String, WaitRequest),
  pushToken: Schema.NullOr(PushToken),
  pushNote: Schema.String,
  pushRefusals: Schema.Record(Schema.String, Schema.String),
  pushSync: Schema.Record(Schema.String, PushSync),
  pushBellRequests: Schema.Record(Schema.String, PushControlState),
  pushPrefsRequests: Schema.Record(Schema.String, PushControlState),
})
export type OwnerModel = typeof OwnerModel.Type

/** A file as the phone names it: the link, and the ask, chat message or seed that shows it. */
export const FileNamed = Schema.Struct({
  pairingId: Schema.String,
  target: Schema.String,
  askId: Schema.optional(Schema.String),
  sessionId: Schema.optional(Schema.String),
  entryId: Schema.optional(Schema.String),
  seedId: Schema.optional(Schema.String),
})
export type FileNamed = typeof FileNamed.Type

const Seeded = { pairingId: Schema.String, seedId: Schema.String }
const Asked = { pairingId: Schema.String, askId: Schema.String }
const Sessioned = { pairingId: Schema.String, sessionId: Schema.String }

export const DraftSaveAnswer = Schema.Struct({
  generation: Schema.Finite,
  outcome: Schema.Literals(['saved', 'stale', 'closed', 'refused', 'lost']),
  held: Schema.Finite,
})
export type DraftSaveAnswer = typeof DraftSaveAnswer.Type

const ownerCases = {
  SucceededLoadPairings: {
    pairings: Schema.Array(Pairing),
    drafts: Schema.Array(DraftCopy),
  },
  FailedLoadPairings: { message: Schema.String },
  SucceededSavePairings: {},
  FailedSavePairings: { message: Schema.String },
  ChangedAppState: { state: Schema.String },
  ChangedColorScheme: { scheme: Schema.String },
  DetectedPlatform: { os: Schema.String },
  Ticked: { now: Schema.Finite },
  WelcomedByHome: {
    pairingId: Schema.String,
    api: Schema.Finite,
    homeName: Schema.String,
    profileName: Schema.String,
    pushPrefs: Schema.optionalKey(PushPrefs),
  },
  ReceivedPushPrefs: { pairingId: Schema.String, pushPrefs: PushPrefs },
  ReceivedSessions: {
    pairingId: Schema.String,
    sessions: Schema.Array(QueueSession),
    crewBetweenSessions: Schema.optionalKey(Schema.Array(CrewMemberBetweenSessions)),
  },
  ReceivedAsks: { pairingId: Schema.String, asks: Schema.Array(PhoneAsk) },
  ReceivedGarden: { pairingId: Schema.String, seeds: Schema.Array(GardenSeed) },
  ChangedSeed: Seeded,
  ReceivedChatDrafts: { pairingId: Schema.String, drafts: Schema.Array(HomeChatDraft) },
  ReceivedChatDraft: { pairingId: Schema.String, draft: HomeChatDraft },
  WentOffline: { pairingId: Schema.String },
  LostHome: { pairingId: Schema.String, reason: Schema.String },
  ClosedByHome: { pairingId: Schema.String, reason: Schema.String, revoked: Schema.Boolean },
  PressedScan: {},
  ScannedCode: { code: Schema.String },
  CancelledScan: {},
  UpdatedTypedCode: { value: Schema.String },
  SubmittedTypedCode: {},
  SucceededPair: { pairing: Pairing },
  FailedPair: { message: Schema.String },
  PressedForget: { pairingId: Schema.String },
  PressedForgetAnyway: { pairingId: Schema.String },
  PressedKeepPairing: { pairingId: Schema.String },
  SucceededRevokePairing: { pairingId: Schema.String },
  FailedRevokePairing: { pairingId: Schema.String, message: Schema.String },
  PressedMemberBetweenSessions: { pairingId: Schema.String, crewMember: Schema.String },
  SucceededStartCrewMember: { key: Schema.String },
  FailedStartCrewMember: { key: Schema.String, message: Schema.String },
  PressedChoice: { ...Asked, key: Schema.String, label: Schema.String },
  UpdatedOther: { ...Asked, key: Schema.String, value: Schema.String },
  UpdatedText: { ...Asked, key: Schema.String, value: Schema.String },
  TookProposal: { ...Asked, key: Schema.String, proposal: Proposal },
  ShowedArtifactVersion: { ...Asked, artifactId: Schema.String, version: Schema.Finite },
  RestoredAnswer: { ...Asked, key: Schema.String },
  UpdatedAnswerNote: { ...Asked, value: Schema.String },
  PressedAcceptRecommended: Asked,
  PressedSend: Asked,
  SucceededSendAnswer: { pairingId: Schema.String, askId: Schema.String },
  FailedSendAnswer: { pairingId: Schema.String, askId: Schema.String, message: Schema.String },
  PressedDismiss: Asked,
  SucceededDismissAsk: { pairingId: Schema.String, askId: Schema.String },
  FailedDismissAsk: { pairingId: Schema.String, askId: Schema.String, message: Schema.String },
  SucceededLoadImage: { key: Schema.String, url: Schema.String, still: Schema.String },
  FailedLoadImage: { key: Schema.String, message: Schema.String, retry: Schema.Boolean },
  LoadedImageView: { key: Schema.String, width: Schema.Finite, height: Schema.Finite },
  RenderedDiagram: { code: Schema.String, svg: Schema.String, width: Schema.Finite, height: Schema.Finite },
  FailedDiagram: { code: Schema.String, message: Schema.String },
  PressedLink: { url: Schema.String },
  PressedWakeNow: Seeded,
  PressedCancelWait: Seeded,
  PressedKeepWaiting: Seeded,
  PressedConfirmCancelWait: Seeded,
  SucceededEndWait: { key: Schema.String },
  FailedEndWait: { key: Schema.String, message: Schema.String },
  ReceivedPushToken: { pushToken: PushToken },
  RefusedPush: { message: Schema.String },
  RegisteredPush: { homeKey: Schema.String },
  FailedPush: { homeKey: Schema.String, message: Schema.String },
  TappedNotification: {
    pairingId: Schema.String,
    sessionId: Schema.String,
    askId: Schema.String,
    call: Schema.String,
  },
  ChangedComposer: { ...Sessioned, value: Schema.String },
  SubmittedComposer: Sessioned,
  DeliveredPrompt: { key: Schema.String, text: Schema.String },
  FailedPrompt: { key: Schema.String, message: Schema.String },
  ChangedChatDraft: { ...Sessioned, value: Schema.String },
  SelectedInChatDraft: { ...Sessioned, start: Schema.Finite, end: Schema.Finite },
  RemovedDraftPicture: { ...Sessioned, id: Schema.String },
  SubmittedChatDraft: { ...Sessioned, requestId: Schema.String, afterTurn: Schema.Boolean },
  DeliveredWords: { ...Sessioned, requestId: Schema.String },
  RefusedWords: { ...Sessioned, requestId: Schema.String, message: Schema.String },
  LostWords: { ...Sessioned, requestId: Schema.String },
  RestedChatDraft: Sessioned,
  AnsweredChatDraftSave: {
    ...Sessioned,
    ...DraftSaveAnswer.fields,
  },
  StoppedChat: { ...Sessioned, requestId: Schema.String },
  RefusedStop: { ...Sessioned, requestId: Schema.String },
  ReturnedWords: {
    ...Sessioned,
    returned: Schema.Array(
      Schema.Struct({
        requestId: Schema.String,
        messages: Schema.Array(Words),
      }),
    ),
  },
  UpdatedSeedNote: { ...Seeded, value: Schema.String },
  PressedAddNote: Seeded,
  SucceededAddNote: { key: Schema.String, text: Schema.String },
  FailedAddNote: { key: Schema.String, message: Schema.String },
  PressedSetPushBell: {
    ...Sessioned,
    level: KnownPushLevel,
    scope: KnownPushBellScope,
    durationMs: Schema.NullOr(Schema.Finite),
  },
  PressedClearPushBell: { ...Sessioned, scope: KnownPushBellScope },
  SucceededPushBell: { key: Schema.String },
  FailedPushBell: { key: Schema.String, message: Schema.String },
  PressedSetPushPrefs: {
    pairingId: Schema.String,
    defaultLevel: Schema.optionalKey(KnownPushLevel),
    paused: Schema.optionalKey(Schema.Boolean),
    rules: Schema.optionalKey(PushRules),
  },
  SucceededPushPrefs: { pairingId: Schema.String },
  FailedPushPrefs: { pairingId: Schema.String, message: Schema.String },
  ShowedSeeds: { visuals: Schema.Array(SeedVisuals) },
  SucceededLookUp: { pairingId: Schema.String, answers: Schema.Record(Schema.String, LookedUp) },
  FailedLookUp: { pairingId: Schema.String, ids: Schema.Array(Schema.String) },
}

const screenCases = {
  PressedQueueTab: {},
  PressedGardenTab: {},
  PressedPairingsTab: {},
  PressedBack: {},
  StartedZoomSwipe: {},
  MeasuredZoom: { width: Schema.Finite },
  Mounted: {},
  ChangedOwner: {},
  PressedAsk: Asked,
  PressedSession: Sessioned,
  PressedNotifications: { pairingId: Schema.String },
  PressedSeed: Seeded,
  PressedFile: FileNamed.fields,
  ReceivedFilePart: { file: OpenedFile, received: Schema.Finite },
  SavedFile: { file: SavedFile },
  FailedFile: { message: Schema.String, refused: Schema.Boolean },
  ReadFileText: { text: Schema.String },
  NotedOnFile: { note: Schema.String },
  PressedRetryFile: {},
  PressedShowFile: {},
  PressedShareFile: {},
  PressedRunCommand: { ...Asked, index: Schema.Finite },
  SucceededGetAskSeedMentions: {
    pairingId: Schema.String,
    askId: Schema.String,
    version: Schema.Finite,
    mentions: Schema.Array(SeedMention),
  },
  FailedGetAskSeedMentions: {
    pairingId: Schema.String,
    askId: Schema.String,
    version: Schema.Finite,
    message: Schema.String,
  },
  SucceededGetSeed: { ...Seeded, detail: SeedDetail },
  FailedGetSeed: { ...Seeded, message: Schema.String },
  PressedReloadSeed: {},
  PressedFollows: {},
  PressedCopy: { text: Schema.String },
  SucceededCopyText: { text: Schema.String },
  FailedCopyText: { text: Schema.String, message: Schema.String },
  PressedImage: { src: Schema.String },
  PressedDiagram: { svg: Schema.String },
  PressedCloseZoom: {},
  PressedMove: { verb: Verb },
  UpdatedMoveText: { value: Schema.String },
  PressedCancelMove: {},
  PressedConfirmMove: {},
  SucceededMoveSeed: { key: Schema.String },
  FailedMoveSeed: { key: Schema.String, message: Schema.String },
  PressedToggleAttnDocBlock: { blockId: Schema.String, defaultCollapsed: Schema.Boolean },
  PressedToggleSeedTodo: { blockId: Schema.String, checked: Schema.Boolean },
  SucceededToggleSeedTodo: {
    ...Seeded,
    blockId: Schema.String,
    checked: Schema.Boolean,
    baseSha: Schema.String,
    bodyDocSha256: Schema.NullOr(Schema.String),
  },
  FailedToggleSeedTodo: { ...Seeded, blockId: Schema.String, message: Schema.String },
  PressedKey: { key: Schema.Literals(terminalKeys) },
  PressedHideKeyboard: {},
  TappedTerminal: {},
  ChangedKeyboard: { height: Schema.Finite },
  ChangedTerminalStatus: { text: Schema.String },
  LoadedArtifact: { version: Schema.Finite, html: Schema.String, nonce: Schema.String },
  FailedArtifact: { message: Schema.String },
  ChangedArtifact: { version: Schema.Finite, withdrawn: Schema.Boolean, receiver: Schema.Boolean },
  PressedNewVersion: {},
  PressedRetryArtifact: {},
  PressedArtifactKey: { key: Schema.Literals(artifactKeys) },
  FailedArtifactView: { message: Schema.String },
  PressedAnswerSheet: {},
  PressedProposal: {},
  PressedComment: {},
  LoadedArtifactPage: {},
  HeardArtifactPage: { data: Schema.String },
  UpdatedCommentWords: { value: Schema.String },
  PressedAddComment: {},
  PressedRemoveComment: { index: Schema.Finite },
  PressedSendComments: {},
  SucceededSendComments: {},
  FailedSendComments: { message: Schema.String },
  PressedToggleBellMenu: {},
  PressedBellScope: { scope: KnownPushBellScope },
  PressedBellDuration: { durationMs: Schema.NullOr(Schema.Finite) },
  FollowedChat: { view: FollowedChatView },
  ReachedDay: { now: Schema.Finite },
  ScrolledChat: { first: Schema.Finite, atEnd: Schema.Boolean, scrolling: Schema.Boolean },
  PressedChatEnd: {},
  PressedReadOlder: {},
  PressedReopenChat: {},
  PressedChatFold: { key: Schema.String },
  PressedReadFold: { rowId: Schema.String },
  MeasuredLongMessage: { rowId: Schema.String },
  PressedCopyMessage: { rowId: Schema.String, text: Schema.String },
  DrewPicture: { id: Schema.String },
  PressedPicture: { ids: Schema.Array(Schema.String), id: Schema.String },
  PressedRetryPictures: { ids: Schema.Array(Schema.String) },
  SucceededLoadPicture: { id: Schema.String, url: Schema.String },
  FailedLoadPicture: { id: Schema.String, message: Schema.String, retry: Schema.Boolean },
  CompletedCopyMark: {},
  CompletedCopyToast: {},
  PressedStopChat: {},
  PressedKeepWorking: {},
  PressedConfirmStop: { requestId: Schema.String },
  SucceededStopChat: {},
  FailedStopChat: { requestId: Schema.String, refused: Schema.Boolean, message: Schema.String },
  PressedShowStart: {},
  PressedContinueChat: {},
  SucceededContinueChat: {},
  FailedContinueChat: { message: Schema.String },
  SucceededReadRules: { answers: Schema.Array(Schema.String), rules: Schema.Array(HeldRule) },
  FailedReadRules: { message: Schema.String },
  PressedRevokeRule: { answer: Schema.String, ruleIds: Schema.Array(Schema.String) },
  SucceededRevokeRule: { answer: Schema.String },
  FailedRevokeRule: { answer: Schema.String, message: Schema.String },
  MeasuredChatRoom: { height: Schema.Finite },
  MeasuredWindow: { width: Schema.Finite, fontScale: Schema.Finite },
  MeasuredPermission: {
    key: Schema.String,
    height: Schema.optionalKey(Schema.Finite),
    lines: Schema.optionalKey(Schema.Finite),
  },
  CompletedPermissionPause: {},
  PressedWaitingCall: { call: Schema.String },
  PressedFindCall: { call: Schema.String },
  PressedReviewCall: { call: Schema.String },
  PressedCloseReview: {},
  PressedRefuseWithWords: { call: Schema.String },
  PressedLeaveRefusalWords: {},
  ChangedRefusalWords: { call: Schema.String, value: Schema.String },
  PressedPermissionPattern: { call: Schema.String, pick: Schema.Finite },
  PressedAnswerCall: {
    call: Schema.String,
    choice: PermissionChoice,
    patterns: Schema.Array(Schema.String),
  },
  SucceededAnswerCall: { call: Schema.String },
  FailedAnswerCall: { call: Schema.String, message: Schema.String },
  PressedApprovals: { pairingId: Schema.String },
  PressedReadRules: {},
  PressedChatInbox: {},
  PressedCloseChatInbox: {},
  PressedRunTiming: {},
  SucceededRunTiming: { table: Schema.String },
  FailedRunTiming: { message: Schema.String },
  PressedShareTiming: {},
}

export const OwnerMessage = UiSchema.TaggedEnum(ownerCases)
export type OwnerMessage = typeof OwnerMessage.Type

export const ownerTags = Object.keys(ownerCases) as ReadonlyArray<OwnerMessage['_tag']>

export const AppMessage = UiSchema.TaggedEnum({ ...ownerCases, ...screenCases })
export type AppMessage = typeof AppMessage.Type

const ownerTagSet: ReadonlySet<string> = new Set(ownerTags)

export const isOwnerMessage = (message: AppMessage): message is OwnerMessage => ownerTagSet.has(message._tag)
