import * as UiSchema from '@effect/ui/UiSchema'
import { Draft, PhoneAsk, Proposal } from 'attn-phone-core/asks/ask'
import { GardenSeed, SeedDetail, SeedStatus, Verb } from 'attn-phone-core/garden/seed'
import { ChatFile, ChatPictureUpload, DraftCopy, Kept, Words } from 'attn-phone-core/chat/draft'
import { ChangedFiles, Look, PlaceFiles, Summary } from 'attn-phone-core/chat/look'
import { WaitRequest } from 'attn-phone-core/garden/wait'
import { Pairing } from 'attn-phone-core/pairing'
import {
  ChatFailureKindSchema,
  CrewMemberBetweenSessions,
  Home,
  KnownPushBellScope,
  KnownPushLevel,
  PushPrefs,
  PushRules,
  QueueOrder,
  QueueSession,
} from 'attn-phone-core/queue'
import type { ChatView } from 'attn-phone-core/chat/chat'
import type { SurfaceChange } from 'attn-phone-core/link'
import type { StepMove } from 'attn-phone-core/surface/answers'
import type { Places } from 'attn-phone-core/surface/places'
import { HomeGatewaySessionFileUse } from 'attn-phone-core/homeGateway/generated'
import { terminalKeys } from 'attn-phone-core/terminal/keys'
import { artifactKeys } from './artifactPage'
import { Schema } from 'effect'
import { PushToken } from 'attn-phone-core/push'
import { OpenedFile, SavedFile } from './savedFiles'

export const FollowedChatView = Schema.declare((input): input is ChatView => typeof input === 'object')

export { ChangedFiles }

export const FileDiff = Schema.Union([
  Schema.Struct({ patch: Schema.String }),
  Schema.Struct({ none: Schema.Literals(['binary', 'too long']) }),
])

export const CallAct = Schema.Literals(['stop', 'background'])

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

export const AgentModels = Schema.Struct({
  machine: Schema.String,
  agents: Schema.Array(
    Schema.Struct({ id: Schema.String, name: Schema.String, logo: Schema.NullOr(Schema.String) }),
  ),
  status: Schema.Literals(['ready', 'signed_out', 'unavailable', 'unknown']),
  groups: Schema.Array(
    Schema.Struct({
      name: Schema.NullOr(Schema.String),
      detail: Schema.NullOr(Schema.String),
      unusable: Schema.NullOr(Schema.String),
      models: Schema.Array(
        Schema.Struct({
          id: Schema.String,
          name: Schema.String,
          efforts: Schema.Array(Schema.String),
          defaultEffort: Schema.NullOr(Schema.String),
          price: Schema.NullOr(Schema.String),
          more: Schema.Boolean,
        }),
      ),
    }),
  ),
})
export type AgentModels = typeof AgentModels.Type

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

export const Composer = Schema.Struct({ text: Schema.String, sending: Schema.Boolean, note: Schema.String })
export type Composer = typeof Composer.Type

export const AttachmentSource = Schema.Literals(['photos', 'camera', 'files', 'paste'])
export type AttachmentSource = typeof AttachmentSource.Type

export const AttachTarget = Schema.Union([
  Schema.Struct({ kind: Schema.Literal('chat'), pairingId: Schema.String, sessionId: Schema.String }),
  Schema.Struct({
    kind: Schema.Literal('askQuestion'),
    pairingId: Schema.String,
    askId: Schema.String,
    questionKey: Schema.String,
  }),
  Schema.Struct({ kind: Schema.Literal('askNote'), pairingId: Schema.String, askId: Schema.String }),
])
export type AttachTarget = typeof AttachTarget.Type

export const PickedAttachment = Schema.Struct({
  path: Schema.String,
  uri: Schema.String,
  name: Schema.String,
  size: Schema.Finite,
  mediaType: Schema.String,
  isImage: Schema.Boolean,
  width: Schema.optionalKey(Schema.Finite),
  height: Schema.optionalKey(Schema.Finite),
})
export type PickedAttachment = typeof PickedAttachment.Type

export const StagedUpload = Schema.Struct({
  path: Schema.String,
  uri: Schema.String,
  size: Schema.Finite,
  mediaType: Schema.String,
  unsent: Schema.Boolean,
  needsFreshId: Schema.Boolean,
  refused: Schema.Boolean,
  attempt: Schema.Finite,
})
export type StagedUpload = typeof StagedUpload.Type

export const DiscardOutcome = Schema.Literals(['done', 'refused', 'lost'])
export type DiscardOutcome = typeof DiscardOutcome.Type

export const PendingDiscard = Schema.Struct({
  attempt: Schema.Finite,
  sending: Schema.Boolean,
})
export type PendingDiscard = typeof PendingDiscard.Type

export const SubmitFailure = Schema.Struct({
  kind: ChatFailureKindSchema,
  details: Schema.optionalKey(Schema.String),
  limit: Schema.optionalKey(Schema.String),
  resetsAt: Schema.optionalKey(Schema.Finite),
})
export type SubmitFailure = typeof SubmitFailure.Type

export const DraftRefusal = Schema.Union([
  Schema.Struct({
    kind: Schema.Literal('send'),
    message: Schema.String,
    failure: Schema.optionalKey(SubmitFailure),
  }),
  Schema.Struct({
    kind: Schema.Literal('go_back'),
    message: Schema.String,
    failure: Schema.optionalKey(SubmitFailure),
  }),
  Schema.Struct({ kind: Schema.Literal('attach'), message: Schema.String }),
  Schema.Struct({ kind: Schema.Literal('clipboard'), message: Schema.String }),
])
export type DraftRefusal = typeof DraftRefusal.Type

export const ChatDraft = Schema.Struct({
  ...Words.fields,
  pendingPictures: Schema.Array(ChatPictureUpload),
  pictureOrder: Schema.Array(Schema.String),
  editPictureOrder: Schema.Array(Schema.String),
  files: Schema.Array(ChatFile),
  phoneUploads: Schema.Record(Schema.String, StagedUpload),
  refused: Schema.NullOr(DraftRefusal),
  returned: Schema.Finite,
  sending: Schema.NullOr(
    Schema.Struct({
      requestId: Schema.String,
      ...Words.fields,
      afterTurn: Schema.Boolean,
      place: Schema.NullOr(Schema.Finite),
      summary: Schema.NullOr(Schema.String),
      restores: Schema.Boolean,
      unconfirmed: Schema.Boolean,
    }),
  ),
  /** Where the user looks, unless that is the latest place. */
  look: Schema.NullOr(Look),
  /** The look that a message was sent from and where the chat was then, until the chat has gone on from there. */
  departed: Schema.NullOr(
    Schema.Struct({ requestId: Schema.String, look: Look, latest: Schema.NullOr(Schema.Finite) }),
  ),
  stops: Schema.Array(Schema.String),
  /** The messages sent from another place, whose words the chat may still return. */
  departures: Schema.Array(Schema.String),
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

/** Where the user stood in the queue when an answer or a settle went out. */
export const LeavingPlace = Schema.Struct({ place: Schema.String, after: Schema.Array(Schema.String) })

/** An ask, or an agent's own view where `askId` is null. */
export const StopPlace = Schema.Struct({
  pairingId: Schema.String,
  sessionId: Schema.String,
  askId: Schema.NullOr(Schema.String),
})

/** The chain of an agent, the question before one closes, or the queues of several profiles to fold. */
export const AgentSheetShown = Schema.Union([
  Schema.Struct({ shows: Schema.Literals(['chain', 'close']), ...OpenSession.fields }),
  Schema.Struct({ shows: Schema.Literal('fold') }),
])
export type AgentSheetShown = typeof AgentSheetShown.Type

export const TappedSession = Schema.Struct({
  ...OpenSession.fields,
  call: Schema.optional(Schema.String),
  ask: Schema.optional(Schema.String),
})

export const PushSync = Schema.Struct({ sessions: Schema.Boolean, asks: Schema.Boolean })
export type PushSync = typeof PushSync.Type

export const PushControlState = Schema.Union([
  Schema.Struct({ status: Schema.Literal('sending') }),
  Schema.Struct({ status: Schema.Literal('failed'), message: Schema.String }),
])
export type PushControlState = typeof PushControlState.Type

/** The seeds and sessions that a screen's texts name, and their words that the home may know as one. */
export const Mentioned = Schema.Struct({
  pairingId: Schema.String,
  seeds: Schema.Array(Schema.String),
  sessions: Schema.Array(Schema.String),
  slugs: Schema.Array(Schema.String),
  refs: Schema.Array(Schema.String),
})
export type Mentioned = typeof Mentioned.Type

/** What the home knows of a seed or session that the phone's garden and sessions lack. */
export const LookedUp = Schema.Union([
  Schema.Struct({ found: Schema.Literals(['asking', 'nothing']) }),
  /** `workerSeed` is the seed of a bot's worker, which the phone opens in place of the closed session. */
  Schema.Struct({
    found: Schema.Literal('closed'),
    workerSeed: Schema.NullOr(Schema.String),
    agentLogo: Schema.NullOr(Schema.String),
  }),
  Schema.Struct({ found: Schema.Literal('seed'), status: SeedStatus }),
])
export type LookedUp = typeof LookedUp.Type

/**
 * The seed or session that the home last named for a slug or for a session's short id. `round` is the request that
 * asks or asked for it, or null once the home's seeds or sessions changed and the phone must ask again.
 */
export const WordLookedUp = Schema.Struct({
  id: Schema.NullOr(Schema.String),
  round: Schema.NullOr(Schema.Finite),
})
export type WordLookedUp = typeof WordLookedUp.Type

export const CopyTarget = Schema.Struct({ kind: Schema.Literals(['seed', 'session']), id: Schema.String })

/** The text that a person touched, in points of the window. */
export const Anchor = Schema.Struct({ x: Schema.Finite, top: Schema.Finite, bottom: Schema.Finite })
export type Anchor = typeof Anchor.Type

/** The menu of a seed or session that a person holds, or what came of copying its id. */
export const ReferenceShown = Schema.Union([
  Schema.Struct({
    shown: Schema.Literal('menu'),
    pairingId: Schema.String,
    target: CopyTarget,
    at: Schema.NullOr(Anchor),
  }),
  Schema.Struct({
    shown: Schema.Literals(['copied', 'failed']),
    target: CopyTarget,
    at: Schema.NullOr(Anchor),
    attempt: Schema.Finite,
  }),
])
export type ReferenceShown = typeof ReferenceShown.Type

export const SeedVisuals = Schema.Struct({
  markdowns: Schema.Array(Schema.String),
  diagrams: Schema.Array(Schema.String),
  mentioned: Schema.Array(Mentioned),
  asks: Schema.optionalKey(Schema.Array(Schema.Struct({ pairingId: Schema.String, askId: Schema.String }))),
  /** Whether the screen says how long ago things happened, which the clock keeps true. */
  ages: Schema.Boolean,
  /** Whether the person carries a surface's node, so that the page under it must not scroll with the finger. */
  carrying: Schema.optionalKey(Schema.Boolean),
})
export type SeedVisuals = typeof SeedVisuals.Type

export const TodoToggleState = Schema.Struct({
  blockId: Schema.NullOr(Schema.String),
  checked: Schema.Boolean,
  error: Schema.String,
})
export type TodoToggleState = typeof TodoToggleState.Type

export const SurfaceDraft = Schema.Struct({
  typed: Schema.Record(Schema.String, Schema.String),
  picked: Schema.Record(Schema.String, Schema.Array(Schema.String)),
  checked: Schema.Record(Schema.String, Schema.Boolean),
  steps: Schema.Record(
    Schema.String,
    Schema.Struct({
      index: Schema.Finite,
      shown: Schema.NullOr(Schema.String),
      verdicts: Schema.Record(Schema.String, Schema.Literals(['kept', 'skipped'])),
    }),
  ),
})

export const SurfaceMove = Schema.Struct({
  dragged: Schema.String,
  target: Schema.String,
  before: Schema.NullOr(Schema.String),
})
export type SurfaceMove = typeof SurfaceMove.Type

/** What the person set under a form or steps and has not sent, by node id. */
export const SurfaceUnsent = Schema.Record(
  Schema.String,
  Schema.Struct({ within: Schema.String, title: Schema.String }),
)
export type SurfaceUnsent = typeof SurfaceUnsent.Type

/** What the program behind a surface makes of the last action on a node. */
export const SurfaceRun = Schema.Union([
  Schema.Struct({
    status: Schema.Literal('busy'),
    /** Which run this is, as the node that sent an earlier one may be gone and its id taken again. */
    run: Schema.Finite,
    takes: SurfaceDraft,
    undo: Schema.NullOr(SurfaceDraft),
    move: Schema.NullOr(SurfaceMove),
    gives: Schema.NullOr(Schema.String),
    sending: SurfaceUnsent,
  }),
  Schema.Struct({ status: Schema.Literal('failed'), reason: Schema.String }),
  Schema.Struct({ status: Schema.Literal('sent') }),
])
export type SurfaceRun = typeof SurfaceRun.Type

/** What the person did in one surface that its program has not taken, and what became of it, by node id. */
export const SurfaceWork = Schema.Struct({
  draft: SurfaceDraft,
  runs: Schema.Record(Schema.String, SurfaceRun),
  unsent: SurfaceUnsent,
})
export type SurfaceWork = typeof SurfaceWork.Type

/**
 * A file as the phone names it: the link, and the ask, chat message, seed, surface or note that shows it. `notebook` is
 * empty when the target is a path that the Notebook listed.
 */
export const FileNamed = Schema.Struct({
  pairingId: Schema.String,
  target: Schema.String,
  askId: Schema.optional(Schema.String),
  sessionId: Schema.optional(Schema.String),
  entryId: Schema.optional(Schema.String),
  seedId: Schema.optional(Schema.String),
  surfaceId: Schema.optional(Schema.String),
  notebook: Schema.optional(Schema.String),
})
export type FileNamed = typeof FileNamed.Type

/** A part of a note that the person chose, by its place in the text below the frontmatter. */
export const Passage = Schema.Struct({
  from: Schema.Finite,
  to: Schema.Finite,
  text: Schema.String,
  /** Whether the phone read the whole file, with this text in it once. */
  isUnique: Schema.Boolean,
})
export type Passage = typeof Passage.Type

export const CommentDraft = Schema.Struct({ text: Schema.String, passage: Schema.NullOr(Passage) })
export type CommentDraft = typeof CommentDraft.Type

/** A comment that the person sent, as this phone keeps it until the home has it. */
export const KeptComment = Schema.Struct({
  kind: Schema.Literal('comment'),
  id: Schema.String,
  file: FileNamed,
  text: Schema.String,
  passage: Schema.NullOr(Passage),
  at: Schema.Finite,
  /** Why the home did not take it, or empty while it waits. */
  refusal: Schema.String,
})
export type KeptComment = typeof KeptComment.Type

/** A plan that the person reviews: a seed's body, or a Markdown note. */
export const Planned = Schema.Struct({
  pairingId: Schema.String,
  seedId: Schema.optional(Schema.String),
  note: Schema.optional(Schema.String),
})
export type Planned = typeof Planned.Type

export const MarkKind = Schema.Literals(['change', 'remove', 'question'])
export type MarkKind = typeof MarkKind.Type

const marked = { kind: MarkKind, quote: Schema.String, line: Schema.Finite, text: Schema.String }

/** What the person wants of one paragraph of a plan. */
export const PlanMark = Schema.Struct({ id: Schema.String, ...marked })
export type PlanMark = typeof PlanMark.Type

/** The mark that the person writes now, new while its id is null. */
export const MarkEdit = Schema.Struct({ id: Schema.NullOr(Schema.String), ...marked })
export type MarkEdit = typeof MarkEdit.Type

/** A review as this phone keeps it until the home has it. */
export const KeptReview = Schema.Struct({
  kind: Schema.Literal('review'),
  plan: Planned,
  marks: Schema.Array(PlanMark),
  edit: Schema.NullOr(MarkEdit),
  /** The review on its way to the home, with the text that the person read and the answered marks it replies to. */
  sending: Schema.NullOr(
    Schema.Struct({ id: Schema.String, text: Schema.String, settles: Schema.Array(Schema.String) }),
  ),
  /** Why the home did not take it, or empty. */
  refusal: Schema.String,
})
export type KeptReview = typeof KeptReview.Type

export const SentMark = Schema.Struct({
  ...PlanMark.fields,
  answer: Schema.NullOr(Schema.String),
  needsUser: Schema.Boolean,
})
export type SentMark = typeof SentMark.Type

export const PlanRead = Schema.Struct({
  title: Schema.String,
  text: Schema.String,
  goesTo: Schema.String,
  /** Why nobody can get the marks, or empty. */
  noReceiver: Schema.String,
  review: Schema.NullOr(Schema.Struct({ text: Schema.String, marks: Schema.Array(SentMark) })),
})
export type PlanRead = typeof PlanRead.Type

/** The files that a session showed or named, as its home last listed them. */
export const SessionFilesListing = Schema.Struct({
  folder: Schema.String,
  files: Schema.Array(
    Schema.Struct({ path: Schema.String, how: Schema.Enum(HomeGatewaySessionFileUse), at: Schema.Finite }),
  ),
  more: Schema.Boolean,
  error: Schema.String,
})
export type SessionFilesListing = typeof SessionFilesListing.Type

/** Where the last comment on a file went. `count` tells a new answer from the one before. */
export const CommentAnswer = Schema.Struct({ count: Schema.Finite, said: Schema.String })
export type CommentAnswer = typeof CommentAnswer.Type

export const FileComments = Schema.Struct({
  threads: Schema.Array(
    Schema.Struct({
      id: Schema.String,
      quote: Schema.String,
      isPassageGone: Schema.Boolean,
      isResolved: Schema.Boolean,
      messages: Schema.Array(
        Schema.Struct({
          id: Schema.String,
          by: Schema.String,
          isUser: Schema.Boolean,
          text: Schema.String,
          at: Schema.Finite,
        }),
      ),
    }),
  ),
  goesTo: Schema.Array(Schema.String),
  /** Why nobody can get a comment, or empty. */
  noReceiver: Schema.String,
  /** Why the home did not read them, or empty. */
  error: Schema.String,
})
export type FileComments = typeof FileComments.Type

/** Where the user goes once an agent is done: to the next one that waits, or to the queue. */
export const AfterSettling = Schema.Literals(['next', 'queue'])
export type AfterSettling = typeof AfterSettling.Type

export const OwnerModel = Schema.Struct({
  afterSettling: AfterSettling,
  /** What the person typed about a file and did not send, by the file. */
  commentDrafts: Schema.Record(Schema.String, CommentDraft),
  /** The comments that no home has confirmed, in the order in which the person sent them. */
  comments: Schema.Array(KeptComment),
  /** The comments, by id, that this phone could not store and holds only while the app runs. */
  unstoredComments: Schema.Array(Schema.String),
  commentAnswers: Schema.Record(Schema.String, CommentAnswer),
  /** The reviews that no home has yet, by the plan. */
  reviews: Schema.Record(Schema.String, KeptReview),
  /** The plans whose review this phone could not store and holds only while the app runs. */
  unstoredReviews: Schema.Array(Schema.String),
  /** How often each plan's review changed at its home. */
  reviewChanges: Schema.Record(Schema.String, Schema.Finite),
  sessionFiles: Schema.Record(Schema.String, SessionFilesListing),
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
  attachSheet: Schema.NullOr(AttachTarget),
  askUploads: Schema.Record(Schema.String, StagedUpload),
  askAttachNotes: Schema.Record(Schema.String, Schema.String),
  pendingDiscards: Schema.Record(Schema.String, Schema.Record(Schema.String, PendingDiscard)),
  drafts: Schema.Record(Schema.String, Draft),
  answering: Schema.Record(Schema.String, AnswerState),
  /** The agents that the user settles, by `composerKey`. */
  settling: Schema.Record(Schema.String, AnswerState),
  agentSheet: Schema.NullOr(AgentSheetShown),
  /** The agents that the user closes or resumes, by `composerKey`. */
  ending: Schema.Record(Schema.String, AnswerState),
  /** The queues that the user folds or expands, by pairing. */
  folding: Schema.Record(Schema.String, AnswerState),
  /** The runs of the queue that the user opened since the app started, by `Run.key`. */
  openRuns: Schema.Array(Schema.String),
  images: Schema.Record(Schema.String, ImageState),
  logos: Schema.Record(Schema.String, Schema.String),
  logosAsked: Schema.Record(Schema.String, Schema.Array(Schema.String)),
  diagrams: Schema.Record(Schema.String, DiagramState),
  /** The pairing whose Notebook the phone shows, or null for the first one. */
  notebookOf: Schema.NullOr(Schema.String),
  /** By pairing, why the last rename or deletion of a board was not all done, until the next one starts. */
  boardErrors: Schema.Record(Schema.String, Schema.String),
  surfaces: Schema.Record(Schema.String, SurfaceWork),
  /** How many surface actions ran since the app started, which numbers each run. */
  surfaceRuns: Schema.Finite,
  seedNotes: Schema.Record(Schema.String, NoteDraft),
  seedChanges: Schema.Record(Schema.String, Schema.Finite),
  seedVisuals: Schema.Array(SeedVisuals),
  lookedUp: Schema.Record(Schema.String, LookedUp),
  words: Schema.Record(Schema.String, WordLookedUp),
  lookUpRound: Schema.Finite,
  reference: Schema.NullOr(ReferenceShown),
  /** How many copies of an id, and searches for one under a tap, ran since the app started. */
  referenceAttempt: Schema.Finite,
  waitRequests: Schema.Record(Schema.String, WaitRequest),
  pushToken: Schema.NullOr(PushToken),
  pushNote: Schema.String,
  pushRefusals: Schema.Record(Schema.String, Schema.String),
  pushSync: Schema.Record(Schema.String, PushSync),
  pushBellRequests: Schema.Record(Schema.String, PushControlState),
  pushPrefsRequests: Schema.Record(Schema.String, PushControlState),
})
export type OwnerModel = typeof OwnerModel.Type

export const NotebookEntry = Schema.Struct({
  path: Schema.String,
  isFolder: Schema.Boolean,
  title: Schema.String,
  changedAt: Schema.NullOr(Schema.Finite),
})
export type NotebookEntry = typeof NotebookEntry.Type

/** What the home answered when the phone asked for a folder, or for the notes that hold some words. */
export const NotebookListing = Schema.Struct({
  pairingId: Schema.String,
  asked: Schema.String,
  entries: Schema.Array(NotebookEntry),
  more: Schema.Boolean,
  error: Schema.String,
})
export type NotebookListing = typeof NotebookListing.Type

export const Board = Schema.Struct({
  id: Schema.String,
  name: Schema.String,
  usedAt: Schema.NullOr(Schema.Finite),
  pages: Schema.Array(Schema.String),
  isLast: Schema.Boolean,
})
export type Board = typeof Board.Type
/** The boards of a pairing's profile, or none while its Board does not run. */
export const BoardsOf = { pairingId: Schema.String, boards: Schema.NullOr(Schema.Array(Board)) }

const Seeded = { pairingId: Schema.String, seedId: Schema.String }
const Asked = { pairingId: Schema.String, askId: Schema.String }
/** The rows of a terminal around a tap, and the places in them that it may have meant, the likeliest first. */
export const TappedRows = Schema.Struct({
  rows: Schema.Array(Schema.String),
  spots: Schema.Array(Schema.Struct({ row: Schema.Finite, at: Schema.Finite })),
})

const Sessioned = { pairingId: Schema.String, sessionId: Schema.String }
const Surfaced = { pairingId: Schema.String, surfaceId: Schema.String }

export const ShownSurface = Schema.declare((input): input is SurfaceChange => typeof input === 'object')
export const SurfacePlaces = Schema.declare((input): input is Places => typeof input === 'object')
export const StepTo = Schema.declare((input): input is StepMove => typeof input === 'object')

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
    comments: Schema.Array(KeptComment),
    reviews: Schema.Array(KeptReview),
    /** The pairings whose Board this phone can show without a connection. */
    boards: Schema.Array(Schema.String),
    afterSettling: AfterSettling,
  },
  FailedLoadPairings: { message: Schema.String },
  PressedAfterSettling: { choice: AfterSettling },
  /** The user is done with the agent, or the ask without one, that the top page shows, and goes to `next`. */
  FinishedPlace: { next: Schema.NullOr(StopPlace) },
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
    forBots: Schema.optionalKey(Schema.Array(QueueSession)),
    board: Schema.optionalKey(Schema.Boolean),
    queueHoldsAsks: Schema.optionalKey(Schema.Boolean),
    queueOrder: Schema.optionalKey(Schema.NullOr(QueueOrder)),
    queueFolds: Schema.optionalKey(Schema.Boolean),
  },
  ReceivedAsks: { pairingId: Schema.String, asks: Schema.Array(PhoneAsk) },
  ReceivedGarden: { pairingId: Schema.String, seeds: Schema.Array(GardenSeed) },
  ChangedSeed: Seeded,
  ChangedReview: { plan: Planned },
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
  SucceededSendAnswer: {
    pairingId: Schema.String,
    askId: Schema.String,
    submittedIds: Schema.Array(Schema.String),
  },
  FailedSendAnswer: { pairingId: Schema.String, askId: Schema.String, message: Schema.String },
  OpenedAttachSheet: { target: AttachTarget },
  ClosedAttachSheet: {},
  ChosenAttachSource: { source: AttachmentSource },
  PickedAttachments: {
    target: AttachTarget,
    source: AttachmentSource,
    files: Schema.Array(PickedAttachment),
  },
  FailedPickAttachments: { target: AttachTarget, message: Schema.String },
  ProgressedUpload: {
    target: AttachTarget,
    attachmentId: Schema.String,
    sent: Schema.Finite,
    total: Schema.Finite,
  },
  SucceededUpload: {
    target: AttachTarget,
    attachmentId: Schema.String,
    bytes: Schema.Finite,
    mediaType: Schema.String,
    width: Schema.optionalKey(Schema.Finite),
    height: Schema.optionalKey(Schema.Finite),
  },
  FailedUpload: {
    target: AttachTarget,
    attachmentId: Schema.String,
    message: Schema.String,
    refused: Schema.Boolean,
  },
  SucceededBringChatFile: { ...Sessioned, attachmentId: Schema.String, path: Schema.String },
  FailedBringChatFile: {
    ...Sessioned,
    attachmentId: Schema.String,
    message: Schema.String,
    refused: Schema.Boolean,
  },
  RemovedPendingChatPicture: { ...Sessioned, id: Schema.String },
  RetriedChatPicture: { ...Sessioned, id: Schema.String },
  RemovedChatFile: { ...Sessioned, id: Schema.String },
  RetriedChatFile: { ...Sessioned, id: Schema.String },
  RemovedAskAttachment: { ...Asked, questionKey: Schema.NullOr(Schema.String), id: Schema.String },
  RetriedAskAttachment: { ...Asked, questionKey: Schema.NullOr(Schema.String), id: Schema.String },
  AnsweredDiscardAttachment: {
    pairingId: Schema.String,
    attachmentId: Schema.String,
    attempt: Schema.Finite,
    outcome: DiscardOutcome,
  },
  PressedDismiss: Asked,
  SucceededDismissAsk: { pairingId: Schema.String, askId: Schema.String },
  FailedDismissAsk: { pairingId: Schema.String, askId: Schema.String, message: Schema.String },
  PressedSettle: Sessioned,
  SucceededSettle: Sessioned,
  FailedSettle: { ...Sessioned, message: Schema.String },
  PressedAgentChain: Sessioned,
  PressedCloseAgent: Sessioned,
  PressedConfirmCloseAgent: Sessioned,
  PressedResumeAgent: Sessioned,
  SucceededEndAgent: Sessioned,
  FailedEndAgent: { ...Sessioned, message: Schema.String },
  PressedRun: { key: Schema.String },
  PressedChooseFold: {},
  PressedFold: { pairingId: Schema.String, fold: Schema.Boolean },
  SucceededFold: { pairingId: Schema.String },
  FailedFold: { pairingId: Schema.String, message: Schema.String },
  ClosedAgentSheet: {},
  MissedSession: Sessioned,
  SucceededLoadImage: { key: Schema.String, url: Schema.String, still: Schema.String },
  FailedLoadImage: { key: Schema.String, message: Schema.String, retry: Schema.Boolean },
  SawAgentLogos: { pairingId: Schema.String, hashes: Schema.Array(Schema.String) },
  LoadedLogo: { hash: Schema.String, uri: Schema.NullOr(Schema.String) },
  LoadedImageView: { key: Schema.String, width: Schema.Finite, height: Schema.Finite },
  RenderedDiagram: { code: Schema.String, svg: Schema.String, width: Schema.Finite, height: Schema.Finite },
  FailedDiagram: { code: Schema.String, message: Schema.String },
  PressedLink: { url: Schema.String },
  PressedWakeNow: Seeded,
  PressedCancelWait: Seeded,
  PressedKeepWaiting: Seeded,
  PressedConfirmCancelWait: Seeded,
  SucceededEndWait: { key: Schema.String },
  NamedBoard: { pairingId: Schema.String, board: Schema.String, name: Schema.String },
  PressedDeleteBoard: { pairingId: Schema.String, board: Board },
  /** A rename or a deletion ended. `error` says why not all of it was done. */
  EndedBoardChange: { pairingId: Schema.String, error: Schema.String },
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
  SubmittedChatDraft: {
    ...Sessioned,
    requestId: Schema.String,
    afterTurn: Schema.Boolean,
    latest: Schema.NullOr(Schema.Finite),
  },
  DeliveredWords: { ...Sessioned, requestId: Schema.String },
  RefusedWords: {
    ...Sessioned,
    requestId: Schema.String,
    message: Schema.String,
    failure: Schema.optionalKey(SubmitFailure),
  },
  DismissedDraftRefusal: Sessioned,
  DismissedAttachmentFailure: { ...Sessioned, id: Schema.String },
  LostWords: { ...Sessioned, requestId: Schema.String },
  RestedChatDraft: Sessioned,
  AnsweredChatDraftSave: {
    ...Sessioned,
    ...DraftSaveAnswer.fields,
  },
  LookedAt: { ...Sessioned, look: Schema.NullOr(Look) },
  WentOn: Sessioned,
  PressedSummarize: { ...Sessioned, requestId: Schema.String },
  AnsweredSummary: { ...Sessioned, requestId: Schema.String, summary: Summary },
  ChangedSummary: { ...Sessioned, value: Schema.String },
  PressedRemoveSummary: Sessioned,
  AnsweredPlaceFiles: { ...Sessioned, place: Schema.Finite, files: Schema.NullOr(PlaceFiles) },
  PressedRestore: Sessioned,
  RestedAtPlace: Sessioned,
  StoppedChat: { ...Sessioned, requestId: Schema.String },
  RefusedStop: { ...Sessioned, requestId: Schema.String },
  ReturnedWords: {
    ...Sessioned,
    returned: Schema.Array(
      Schema.Struct({
        requestId: Schema.String,
        stayed: Schema.optional(Schema.String),
        messages: Schema.Array(Words),
      }),
    ),
  },
  DraftedSurface: {
    ...Surfaced,
    change: SurfaceDraft,
    /** The form or steps that sends the change, and its surface's title. */
    answers: Schema.NullOr(Schema.Struct({ within: Schema.String, title: Schema.String })),
  },
  RanSurfaceAction: {
    ...Surfaced,
    nodeId: Schema.String,
    action: Schema.String,
    args: Schema.Record(Schema.String, Schema.Unknown),
    takes: SurfaceDraft,
    undo: Schema.NullOr(SurfaceDraft),
    move: Schema.NullOr(SurfaceMove),
    gives: Schema.NullOr(Schema.String),
  },
  SettledSurfaceAction: {
    ...Surfaced,
    nodeId: Schema.String,
    run: Schema.Finite,
    /** Empty when the program took the action. */
    failure: Schema.String,
  },
  /** The program took these nodes away, or, with null, closed the surface. */
  LostSurfaceNodes: { ...Surfaced, ids: Schema.NullOr(Schema.Array(Schema.String)) },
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
  ChoseNotebook: { pairingId: Schema.String },
  ChangedComment: { file: FileNamed, value: Schema.String },
  ChosePassage: { file: FileNamed, passage: Schema.NullOr(Passage) },
  SubmittedComment: { file: FileNamed, id: Schema.String },
  AnsweredComment: {
    id: Schema.String,
    outcome: Schema.Literals(['sent', 'refused', 'lost']),
    said: Schema.String,
  },
  ListedSessionFiles: { ...Sessioned, listing: SessionFilesListing },
  StoredComment: { id: Schema.String, isStored: Schema.Boolean },
  PressedRetryComment: { id: Schema.String },
  PressedDiscardComment: { id: Schema.String },
  EditedMark: { plan: Planned, edit: Schema.NullOr(MarkEdit) },
  PressedKeepMark: { plan: Planned, id: Schema.String },
  PressedDeleteMark: { plan: Planned, id: Schema.String },
  PressedSendReview: {
    plan: Planned,
    id: Schema.String,
    text: Schema.String,
    settles: Schema.Array(Schema.String),
  },
  AnsweredReview: {
    plan: Planned,
    id: Schema.String,
    outcome: Schema.Literals(['sent', 'refused', 'lost']),
    said: Schema.String,
  },
  StoredReview: { plan: Planned, isStored: Schema.Boolean },
  ShowedSeeds: { visuals: Schema.Array(SeedVisuals) },
  SucceededLookUp: { pairingId: Schema.String, answers: Schema.Record(Schema.String, LookedUp) },
  FailedLookUp: { pairingId: Schema.String, ids: Schema.Array(Schema.String) },
  SucceededLookUpWords: {
    pairingId: Schema.String,
    words: Schema.Array(Schema.String),
    round: Schema.Finite,
    ids: Schema.Record(Schema.String, Schema.String),
    seeds: Schema.Record(Schema.String, SeedStatus),
  },
  FailedLookUpWords: {
    pairingId: Schema.String,
    words: Schema.Array(Schema.String),
    round: Schema.Finite,
  },
  HeldReference: { pairingId: Schema.String, target: CopyTarget, at: Schema.NullOr(Anchor) },
  ClosedReferenceMenu: {},
  PressedCopyReference: { target: CopyTarget, at: Schema.NullOr(Anchor) },
  SucceededCopyReference: {
    target: CopyTarget,
    at: Schema.NullOr(Anchor),
    attempt: Schema.Finite,
  },
  FailedCopyReference: {
    target: CopyTarget,
    at: Schema.NullOr(Anchor),
    attempt: Schema.Finite,
  },
  CompletedReferenceFeedback: { attempt: Schema.Finite },
  /** A touch on words that may name a seed or a session, the one that wins first. A tap copies its id, and a hold offers that. */
  TouchedWords: {
    pairingId: Schema.String,
    words: Schema.Array(Schema.String),
    held: Schema.Boolean,
    at: Schema.NullOr(Anchor),
  },
  AnsweredTouchedWords: {
    pairingId: Schema.String,
    words: Schema.Array(Schema.String),
    held: Schema.Boolean,
    at: Schema.NullOr(Anchor),
    attempt: Schema.Finite,
    found: Schema.Record(Schema.String, CopyTarget),
  },
}

const screenCases = {
  PressedQueueTab: {},
  PressedGardenTab: {},
  PressedNotebookTab: {},
  PressedPairingsTab: {},
  PressedBack: {},
  StartedZoomSwipe: {},
  MeasuredZoom: { width: Schema.Finite },
  Mounted: {},
  ChangedOwner: {},
  PressedAsk: Asked,
  PressedSession: { ...Sessioned, ask: Schema.optionalKey(Schema.String) },
  PressedTrackStop: { ...Sessioned, askId: Schema.NullOr(Schema.String) },
  PressedNotifications: { pairingId: Schema.String },
  PressedSeed: Seeded,
  PressedFile: FileNamed.fields,
  PressedSessionFiles: Sessioned,
  PressedBotDetails: {
    pairingId: Schema.String,
    bot: Schema.String,
    tab: Schema.optional(Schema.String),
  },
  PressedBoard: { pairingId: Schema.String, board: Schema.String },
  PressedNewBoard: { pairingId: Schema.String },
  PressedAllBoards: {},
  PressedBoardOptions: { board: Schema.String },
  PressedRenameBoard: { name: Schema.String },
  TypedBoardName: { value: Schema.String },
  PressedSaveBoardName: {},
  ChangedBoards: BoardsOf,
  PressedRetrySessionFiles: {},
  PressedNotebookFolder: { pairingId: Schema.String, folder: Schema.String },
  ListedNotebookFolder: { listing: NotebookListing },
  FoundNotes: { listing: NotebookListing },
  ChangedNoteSearch: { value: Schema.String },
  PressedRetryNotebook: {},
  PressedReview: Planned.fields,
  ReadPlan: { read: PlanRead },
  FailedReadPlan: { message: Schema.String },
  PressedRetryPlan: {},
  PressedPlanPart: { quote: Schema.String, line: Schema.Finite },
  PressedShowChanges: { shows: Schema.Boolean },
  PressedMark: { id: Schema.String },
  PressedGoToMark: { id: Schema.String },
  PressedPassage: { from: Schema.Finite, to: Schema.Finite },
  ReadComments: { comments: FileComments },
  PressedComments: {},
  PressedCloseComments: {},
  PressedSurface: Surfaced,
  ChangedSurface: { change: ShownSurface },
  PressedInSurface: { id: Schema.String },
  ShowedMoreInSurface: { id: Schema.String },
  TypedInSurface: { id: Schema.String, text: Schema.String },
  SubmittedInSurface: { id: Schema.String },
  CheckedInSurface: { id: Schema.String, checked: Schema.Boolean },
  PickedInSurface: { id: Schema.String, option: Schema.String },
  SteppedInSurface: { id: Schema.String, move: StepTo },
  LiftedInSurface: { id: Schema.String },
  LetGoInSurface: {},
  StartedCarry: { id: Schema.String, x: Schema.Finite, y: Schema.Finite },
  MovedCarry: { x: Schema.Finite, y: Schema.Finite },
  EndedCarry: {},
  CancelledCarry: {},
  MeasuredSurface: { places: SurfacePlaces },
  NearedPageEdge: {},
  ReceivedFilePart: { file: OpenedFile, received: Schema.Finite },
  SavedFile: { file: SavedFile },
  FailedFile: { message: Schema.String, refused: Schema.Boolean },
  ReadFileText: { text: Schema.String },
  NotedOnFile: { note: Schema.String },
  PressedRetryFile: {},
  PressedShowFile: {},
  PressedShareFile: {},
  PressedRunCommand: { ...Asked, index: Schema.Finite },
  SucceededGetSeed: { ...Seeded, detail: SeedDetail },
  FailedGetSeed: { ...Seeded, message: Schema.String },
  PressedReloadSeed: {},
  PressedFollows: {},
  PressedOwnWords: {},
  PressedCopy: { text: Schema.String },
  SucceededCopyText: { text: Schema.String },
  FailedCopyText: { text: Schema.String, message: Schema.String },
  PressedImage: { src: Schema.String, key: Schema.String },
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
  TappedTerminal: {
    near: TappedRows,
    named: Schema.NullOr(Schema.Struct({ words: Schema.Array(Schema.String), at: Anchor })),
  },
  TappedTerminalReference: { pairingId: Schema.String, target: CopyTarget },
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
  ReachedLimits: { now: Schema.Finite },
  PressedLimits: {},
  ScrolledChat: { first: Schema.Finite, atEnd: Schema.Boolean, scrolling: Schema.Boolean },
  PressedChatEnd: {},
  PressedReadOlder: {},
  PressedReopenChat: {},
  PressedChatFold: { key: Schema.String },
  PressedReadFold: { rowId: Schema.String },
  MeasuredLongMessage: { rowId: Schema.String },
  TookCardKeyboard: {},
  PressedCopyMessage: { rowId: Schema.String, text: Schema.String },
  DrewPicture: { id: Schema.String },
  PressedPicture: { ids: Schema.Array(Schema.String), id: Schema.String },
  PressedRetryPictures: { ids: Schema.Array(Schema.String) },
  SucceededLoadPicture: { id: Schema.String, url: Schema.String },
  FailedLoadPicture: { id: Schema.String, message: Schema.String, retry: Schema.Boolean },
  DrewMessageImage: { entryId: Schema.String, src: Schema.String },
  PressedRetryMessageImage: { key: Schema.String },
  SucceededLoadMessageImage: {
    key: Schema.String,
    uri: Schema.String,
    path: Schema.String,
    mediaType: Schema.String,
    bytes: Schema.Finite,
  },
  FailedLoadMessageImage: {
    key: Schema.String,
    message: Schema.String,
    retry: Schema.Literals(['none', 'manual', 'auto']),
  },
  OpenedMessageGallery: { pictures: Schema.Array(GalleryPicture), at: Schema.Finite },
  FailedMessageGallery: { message: Schema.String },
  PressedDraftPicture: { id: Schema.String },
  PressedAskAttachmentImage: {
    pairingId: Schema.String,
    askId: Schema.String,
    questionKey: Schema.NullOr(Schema.String),
    id: Schema.String,
  },
  OpenedUploadGallery: { pictures: Schema.Array(GalleryPicture), at: Schema.Finite },
  FailedUploadGallery: { message: Schema.String },
  CompletedCopyMark: {},
  CompletedCopyToast: {},
  PressedStopChat: {},
  PressedKeepWorking: {},
  PressedConfirmStop: { requestId: Schema.String },
  SucceededStopChat: {},
  FailedStopChat: { requestId: Schema.String, refused: Schema.Boolean, message: Schema.String },
  PressedCallAct: { call: Schema.String, act: CallAct, requestId: Schema.String },
  SucceededCallAct: {},
  FailedCallAct: {
    call: Schema.String,
    act: CallAct,
    refused: Schema.Boolean,
    message: Schema.String,
  },
  PressedTree: {},
  FadedTree: {},
  PressedReadTree: {},
  PressedPlace: { entry: Schema.Finite },
  PressedVersion: { entry: Schema.Finite },
  PressedEditMessage: { rowId: Schema.String },
  PressedLatest: {},
  PressedShowFiles: {},
  PressedShowRestored: { entry: Schema.Finite },
  SucceededReadRestored: { entry: Schema.Finite, files: ChangedFiles },
  FailedReadRestored: { entry: Schema.Finite, message: Schema.String },
  PressedShowSummary: {},
  PressedShowSentSummary: { text: Schema.String },
  PressedCloseSheet: {},
  ChangedFileSearch: { value: Schema.String },
  PressedFolder: { path: Schema.String },
  PressedChangedFile: { path: Schema.String },
  SucceededReadFileDiff: { path: Schema.String, diff: FileDiff },
  FailedReadFileDiff: { path: Schema.String, message: Schema.String },
  LearnedReduceMotion: { reduced: Schema.Boolean },
  LearnedScreenReader: { runs: Schema.Boolean },
  MeasuredOverlay: { width: Schema.Finite, height: Schema.Finite },
  PressedShowStart: {},
  PressedContinueChat: {},
  SucceededContinueChat: {},
  FailedContinueChat: { message: Schema.String },
  PressedDismissFailure: {
    requestId: Schema.String,
    target: Schema.optionalKey(Schema.Literals(['run', 'pick'])),
  },
  SucceededDismissFailure: { target: Schema.optionalKey(Schema.Literals(['run', 'pick'])) },
  FailedDismissFailure: {
    message: Schema.String,
    target: Schema.optionalKey(Schema.Literals(['run', 'pick'])),
  },
  PressedModels: {},
  PressedCloseModels: {},
  PressedModelAgent: { agent: Schema.String },
  PressedModel: { model: Schema.String },
  PressedMoreModels: { group: Schema.Finite },
  PressedEffort: { effort: Schema.String },
  PressedReadModels: {},
  SucceededReadModels: { agent: Schema.String, read: Schema.Finite, models: AgentModels },
  FailedReadModels: { agent: Schema.String, read: Schema.Finite, message: Schema.String },
  PlacedModelAgent: { x: Schema.Finite },
  PressedUseModel: { requestId: Schema.String },
  SucceededPickModel: {},
  FailedPickModel: { message: Schema.String },
  PressedCompactChat: { requestId: Schema.String },
  SucceededCompactChat: {},
  FailedCompactChat: { message: Schema.String },
  PressedTogglePressDetails: {},
  PressedDismissPressFailure: {},
  SucceededReadRules: { answers: Schema.Array(Schema.String), rules: Schema.Array(HeldRule) },
  FailedReadRules: { message: Schema.String },
  PressedRevokeRule: { answer: Schema.String, ruleIds: Schema.Array(Schema.String) },
  SucceededRevokeRule: { answer: Schema.String },
  FailedRevokeRule: { answer: Schema.String, message: Schema.String },
  MeasuredChatRoom: { height: Schema.Finite },
  MeasuredScale: { scale: Schema.Finite },
  MeasuredWindow: { width: Schema.Finite, fontScale: Schema.Finite },
  MeasuredPermission: {
    key: Schema.String,
    height: Schema.optionalKey(Schema.Finite),
    lines: Schema.optionalKey(Schema.Finite),
  },
  CompletedPermissionPause: {},
  PressedWaitingCall: { call: Schema.String },
  PressedFindCall: { call: Schema.String },
  PressedGoToQuestion: { ask: Schema.String },
  CompletedCardLight: {},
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
