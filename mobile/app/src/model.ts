import * as UiSchema from '@effect/ui/UiSchema'
import { Draft, PhoneAsk } from 'attn-phone-core/asks/ask'
import { GardenSeed, SeedDetail, Verb } from 'attn-phone-core/garden/seed'
import { WaitRequest } from 'attn-phone-core/garden/wait'
import { Pairing } from 'attn-phone-core/pairing'
import { CrewMemberBetweenSessions, Home, QueueSession } from 'attn-phone-core/queue'
import { terminalKeys } from 'attn-phone-core/terminal/keys'
import { Schema } from 'effect'
import { PushToken } from './push'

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

export const Zoom = Schema.Union([
  Schema.Struct({ kind: Schema.Literal('image'), url: Schema.String, alt: Schema.String }),
  Schema.Struct({ kind: Schema.Literal('diagram'), svg: Schema.String }),
])
export type Zoom = typeof Zoom.Type

const OpenAskId = Schema.Struct({ pairingId: Schema.String, askId: Schema.String })

const AnswerState = Schema.Union([
  Schema.Struct({ status: Schema.Literal('sending') }),
  Schema.Struct({ status: Schema.Literal('failed'), message: Schema.String }),
])

export const OpenSeedId = Schema.Struct({ pairingId: Schema.String, seedId: Schema.String })
export type OpenSeedId = typeof OpenSeedId.Type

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

export const OpenSession = Schema.Struct({ pairingId: Schema.String, sessionId: Schema.String })
export type OpenSession = typeof OpenSession.Type

export const OwnerModel = Schema.Struct({
  screen: Schema.Literals(['queue', 'pairings', 'session', 'ask', 'garden', 'seed']),
  openSession: Schema.NullOr(OpenSession),
  composers: Schema.Record(Schema.String, Composer),
  swipeBackWidth: Schema.NullOr(Schema.Finite),
  dark: Schema.Boolean,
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
  openAsk: Schema.NullOr(OpenAskId),
  drafts: Schema.Record(Schema.String, Draft),
  answering: Schema.Record(Schema.String, AnswerState),
  mentionVersion: Schema.Finite,
  mentions: Schema.Array(SeedMention),
  mentionError: Schema.String,
  images: Schema.Record(Schema.String, ImageState),
  diagrams: Schema.Record(Schema.String, DiagramState),
  seedTrail: Schema.Array(OpenSeedId),
  seedPage: SeedPage,
  seedNotes: Schema.Record(Schema.String, NoteDraft),
  waitRequests: Schema.Record(Schema.String, WaitRequest),
  pushToken: Schema.NullOr(PushToken),
  pushNote: Schema.String,
  pushRefusals: Schema.Record(Schema.String, Schema.String),
})
export type OwnerModel = typeof OwnerModel.Type

const Seeded = { pairingId: Schema.String, seedId: Schema.String }

const ownerCases = {
  SucceededLoadPairings: { pairings: Schema.Array(Pairing) },
  FailedLoadPairings: { message: Schema.String },
  SucceededSavePairings: {},
  FailedSavePairings: { message: Schema.String },
  ChangedAppState: { state: Schema.String },
  ChangedColorScheme: { scheme: Schema.String },
  Ticked: { now: Schema.Finite },
  WelcomedByHome: {
    pairingId: Schema.String,
    api: Schema.Finite,
    homeName: Schema.String,
    profileName: Schema.String,
  },
  ReceivedSessions: {
    pairingId: Schema.String,
    sessions: Schema.Array(QueueSession),
    crewBetweenSessions: Schema.optionalKey(Schema.Array(CrewMemberBetweenSessions)),
  },
  ReceivedAsks: { pairingId: Schema.String, asks: Schema.Array(PhoneAsk) },
  ReceivedGarden: { pairingId: Schema.String, seeds: Schema.Array(GardenSeed) },
  ChangedSeed: Seeded,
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
  PressedQueueTab: {},
  PressedGardenTab: {},
  PressedPairingsTab: {},
  PressedBack: {},
  StartedSwipeBack: {},
  MeasuredSwipeBack: { width: Schema.Finite },
  PressedForget: { pairingId: Schema.String },
  PressedForgetAnyway: { pairingId: Schema.String },
  PressedKeepPairing: { pairingId: Schema.String },
  SucceededRevokePairing: { pairingId: Schema.String },
  FailedRevokePairing: { pairingId: Schema.String, message: Schema.String },
  PressedMemberBetweenSessions: { pairingId: Schema.String, crewMember: Schema.String },
  SucceededStartCrewMember: { key: Schema.String },
  FailedStartCrewMember: { key: Schema.String, message: Schema.String },
  PressedAsk: { pairingId: Schema.String, askId: Schema.String },
  PressedChoice: { key: Schema.String, label: Schema.String },
  UpdatedOther: { key: Schema.String, value: Schema.String },
  UpdatedText: { key: Schema.String, value: Schema.String },
  UpdatedAnswerNote: { value: Schema.String },
  PressedAcceptRecommended: {},
  PressedSend: {},
  SucceededSendAnswer: { pairingId: Schema.String, askId: Schema.String },
  FailedSendAnswer: { pairingId: Schema.String, askId: Schema.String, message: Schema.String },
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
  SucceededLoadImage: { key: Schema.String, url: Schema.String },
  FailedLoadImage: { key: Schema.String, message: Schema.String, retry: Schema.Boolean },
  LoadedImageView: { key: Schema.String, width: Schema.Finite, height: Schema.Finite },
  RenderedDiagram: { code: Schema.String, svg: Schema.String, width: Schema.Finite, height: Schema.Finite },
  FailedDiagram: { code: Schema.String, message: Schema.String },
  PressedLink: { url: Schema.String },
  PressedSeed: Seeded,
  SucceededGetSeed: { ...Seeded, detail: SeedDetail },
  FailedGetSeed: { ...Seeded, message: Schema.String },
  PressedReloadSeed: {},
  UpdatedSeedNote: { value: Schema.String },
  PressedAddNote: {},
  SucceededAddNote: { key: Schema.String, text: Schema.String },
  FailedAddNote: { key: Schema.String, message: Schema.String },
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
  TappedNotification: { pairingId: Schema.String, sessionId: Schema.String, askId: Schema.String },
  PressedSession: { pairingId: Schema.String, sessionId: Schema.String },
  ChangedComposer: { value: Schema.String },
  SubmittedComposer: {},
  DeliveredPrompt: { key: Schema.String, text: Schema.String },
  FailedPrompt: { key: Schema.String, message: Schema.String },
  MovedSeed: Seeded,
}

const screenCases = {
  PressedFollows: {},
  PressedCopy: { text: Schema.String },
  SucceededCopyText: { text: Schema.String },
  FailedCopyText: { text: Schema.String, message: Schema.String },
  PressedImage: { url: Schema.String, alt: Schema.String },
  PressedDiagram: { svg: Schema.String },
  PressedCloseZoom: {},
  PressedMove: { verb: Verb },
  UpdatedMoveText: { value: Schema.String },
  PressedCancelMove: {},
  PressedConfirmMove: {},
  SucceededMoveSeed: { key: Schema.String },
  FailedMoveSeed: { key: Schema.String, message: Schema.String },
  PressedKey: { key: Schema.Literals(terminalKeys) },
  PressedHideKeyboard: {},
  TappedTerminal: {},
  ChangedKeyboard: { height: Schema.Finite },
  ChangedTerminalStatus: { text: Schema.String },
}

export const OwnerMessage = UiSchema.TaggedEnum(ownerCases)
export type OwnerMessage = typeof OwnerMessage.Type

export const ownerTags = Object.keys(ownerCases) as ReadonlyArray<OwnerMessage['_tag']>

export const AppMessage = UiSchema.TaggedEnum({ ...ownerCases, ...screenCases })
export type AppMessage = typeof AppMessage.Type

const ownerTagSet: ReadonlySet<string> = new Set(ownerTags)

export const isOwnerMessage = (message: AppMessage): message is OwnerMessage => ownerTagSet.has(message._tag)
