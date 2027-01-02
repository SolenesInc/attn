import { AccessibilityInfo, AppState, Appearance, Keyboard, Linking, StatusBar } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Command from '@effect/ui/Command'
import * as Subscription from '@effect/ui/Subscription'
import * as UiSchema from '@effect/ui/UiSchema'
import { DeleteBoard, RenameBoard } from './boardChanges'
import {
  answersInOneTap,
  askFrom,
  askKey,
  draftAnswers,
  draftArtifactsSeen,
  draftDismisses,
  draftNoteAttachments,
  draftSendable,
  emptyAnswer,
  emptyDraft,
  fromHomeGatewayAsk,
  recommendedAnswers,
  type Answer,
  type AskAttachment,
  changedByPerson,
  restoreMine,
  takeProposal,
  type Draft,
  type PhoneAsk,
} from 'attn-phone-core/asks/ask'
import { keepParsed, linkedSurfaces, visualsOf } from 'attn-phone-core/asks/markdown'
import {
  chatDraftSendable,
  noWords,
  sameWords,
  withBroughtFile,
  withoutBroughtFile,
  wordsWithFiles,
  type ChatFile,
  type ChatPictureUpload,
  type Words,
} from 'attn-phone-core/chat/draft'
import {
  readChangedFiles,
  restoresFiles,
  summaryFor,
  type Look,
  type PlaceFiles,
  type Summary,
} from 'attn-phone-core/chat/look'
import { boardModule } from 'attn-phone-core/boards'
import { fromBase64, toBase64 } from 'attn-phone-core/bytes'
import { fromHomeGatewaySeed, type GardenSeed, type SeedStatus } from 'attn-phone-core/garden/seed'
import { stillOf } from 'attn-phone-core/gif'
import type {
  HomeGatewayChatDraft,
  HomeGatewayChatFailure,
  HomeGatewaySessionsClosedResult,
} from 'attn-phone-core/homeGateway/generated'
import { WaitAction, waitKey, endedWaitShownMs, type WaitRequest } from 'attn-phone-core/garden/wait'
import {
  homeAgentLogoApi,
  homeAskDismissApi,
  homeAttachmentsApi,
  homeForgetApi,
  homeMentionsApi,
  homeReferencesApi,
  homePushReconcileApi,
  homeTreeApi,
  type LinkEvent,
  type Reply,
} from 'attn-phone-core/link'
import {
  isHexRef,
  mentionOf,
  shortId,
  wordKind,
  writtenIds,
  type MentionedIds,
  type Target,
} from 'attn-phone-core/mentions'
import { cardSurface } from 'attn-phone-core/moduleCards'
import type { Reference } from './Reference'
import { Pairing, linkTarget, pairingId as pairingIdOf, type LinkTarget } from 'attn-phone-core/pairing'
import {
  KnownPushBellScope,
  KnownPushLevel,
  PushRules,
  chatWithCard,
  crewRowKey,
  defaultPushPrefs,
  fromHomeGatewayCrewMemberBetweenSessions,
  fromHomeGatewayPushPrefs,
  fromHomeGatewayQueueOrder,
  fromHomeGatewaySession,
  homeQueueFoldApi,
  laterOrder,
  hasChief,
  sessionOf,
  toHomeGatewayPushRules,
  type CrewMemberBetweenSessions,
  type Home,
} from 'attn-phone-core/queue'
import {
  draftAfter,
  draftUndone,
  draftWithout,
  drafted,
  draftedIds,
  emptyDraft as emptySurfaceDraft,
} from 'attn-phone-core/surface/answers'
import { Clock, Effect, Schema, Stream } from 'effect'
import { validLogoHash } from './savedFiles'
import type { AskRow } from './AskScreen'
import { mentionKey } from './mentions'
import {
  activePendingPictures,
  answeredSave,
  changedDraft,
  composedWords,
  composerKey,
  emptyChatDraft,
  fieldWords,
  heardDraft,
  mergeEditsIntoMain,
  metDrafts,
  orderedPictures,
  pictureOrderFor,
  readyPicturesInOrder,
  restoredDrafts,
  splitPendingPictures,
  typedInto,
  withMessagesAhead,
  withoutDraftPicture,
} from './chatDrafts'
import {
  PickAttachments,
  allAskDraftAttachments,
  askStagedPathsForPairing,
  attachmentSubscriptions,
  chatStagedPathsForPairing,
  discardAttachmentCommand,
  isDiscardedError,
  markExpiredAskAttachments,
  removeUploadCommand,
} from './attachments'
import { AppRoute, askInChat, showRoot, stopRoute } from './routes'
import type { Stop } from 'attn-phone-core/agentQueue'
import {
  AfterSettling,
  Anchor,
  CopyTarget,
  OwnerMessage,
  OwnerModel,
  SeedVisuals,
  ownerTags,
  type ChatDraft,
  type CommentDraft,
  type FileNamed,
  type Composer,
  type DiagramState,
  type HomeChatDraft,
  type ImageState,
  type LookedUp,
  type SubmitFailure,
  type NoteDraft,
  type OpenSession,
  type PendingDiscard,
  type StagedUpload,
  type SurfaceWork,
  type WordLookedUp,
} from './model'
import { ImageRefusedError, Phone, type PushEvent } from './Phone'
import { PushToken, pushHomeKey, type PushHome } from 'attn-phone-core/push'

import {
  answeredComment,
  commentsOn,
  discardedComment,
  emptyComment,
  fileKey,
  retriedComment,
  submittedComment,
  waitingComments,
} from './fileComments'
import {
  answeredReview,
  changedReview,
  deletedMark,
  editedMark,
  keptMark,
  planKey,
  plansOf,
  sentReview,
  waitingReviews,
} from './planReviews'

export const replyFailure = (event: string) => `the home answered ${event}`

const withComment = (
  model: OwnerModel,
  file: FileNamed,
  change: (draft: CommentDraft) => CommentDraft,
): OwnerModel => {
  const key = fileKey(file)
  const answer = model.commentAnswers[key]
  return {
    ...model,
    commentDrafts: { ...model.commentDrafts, [key]: change(model.commentDrafts[key] ?? emptyComment) },
    commentAnswers: answer
      ? { ...model.commentAnswers, [key]: { ...answer, said: '' } }
      : model.commentAnswers,
  }
}

export class LoadPairings extends Command.Service<LoadPairings>()('attn/LoadPairings', {
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return () =>
        phone.loadPairings.pipe(
          Effect.flatMap((pairings) =>
            Effect.all({
              pairings: Effect.succeed(pairings),
              drafts: phone.keptDrafts(pairings),
              comments: phone.keptComments(pairings),
              reviews: phone.keptReviews(pairings),
              boards: Effect.filter(
                pairings.map(({ id }) => id),
                (id) => phone.remembers(id, boardModule),
              ),
              afterSettling: phone.keptAfterSettling,
            }),
          ),
          Effect.match({
            onSuccess: (loaded) => OwnerMessage.SucceededLoadPairings(loaded),
            onFailure: ({ message }) => OwnerMessage.FailedLoadPairings({ message }),
          }),
        )
    }),
  )
}

export class KeepAfterSettling extends Command.Service<KeepAfterSettling>()('attn/KeepAfterSettling', {
  args: { choice: AfterSettling },
  mode: 'queue',
}) {
  static readonly layer = this.toLayer(
    Effect.map(
      Phone,
      (phone) =>
        ({ choice }) =>
          phone.keepAfterSettling(choice),
    ),
  )
}

export class SavePairings extends Command.Service<SavePairings>()('attn/SavePairings', {
  args: { pairings: Schema.Array(Pairing) },
  success: OwnerMessage,
  mode: 'queue',
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairings }) =>
        phone.savePairings(pairings).pipe(
          Effect.match({
            onSuccess: () => OwnerMessage.SucceededSavePairings(),
            onFailure: ({ message }) => OwnerMessage.FailedSavePairings({ message }),
          }),
        )
    }),
  )
}

export class ForgetOldFiles extends Command.Service<ForgetOldFiles>()('attn/ForgetOldFiles', {
  args: { pairings: Schema.Array(Pairing) },
}) {
  static readonly layer = this.toLayer(
    Effect.map(
      Phone,
      (phone) =>
        ({ pairings }) =>
          phone.forgetOldFiles(pairings),
    ),
  )
}

export class ScanCode extends Command.Service<ScanCode>()('attn/ScanCode', { success: OwnerMessage }) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return () =>
        phone.scan.pipe(
          Effect.match({
            onSuccess: (code) =>
              code === null ? OwnerMessage.CancelledScan() : OwnerMessage.ScannedCode({ code }),
            onFailure: ({ message }) =>
              OwnerMessage.FailedPair({ message: `The camera could not scan: ${message}` }),
          }),
        )
    }),
  )
}

export class PairWithCode extends Command.Service<PairWithCode>()('attn/PairWithCode', {
  args: { code: Schema.String },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ code }) =>
        phone.pair(code).pipe(
          Effect.match({
            onSuccess: (pairing) => OwnerMessage.SucceededPair({ pairing }),
            onFailure: ({ message }) => OwnerMessage.FailedPair({ message }),
          }),
        )
    }),
  )
}

export class StartCrewMember extends Command.Service<StartCrewMember>()('attn/StartCrewMember', {
  args: { key: Schema.String, pairingId: Schema.String, crewMember: Schema.String },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ key, pairingId, crewMember }) =>
        phone.request(pairingId, { cmd: 'crew_start', crew_member: crewMember }).pipe(
          Effect.match({
            onSuccess: (reply) =>
              reply.event !== 'crew_start_result'
                ? OwnerMessage.FailedStartCrewMember({ key, message: replyFailure(reply.event) })
                : reply.error
                  ? OwnerMessage.FailedStartCrewMember({ key, message: reply.error })
                  : OwnerMessage.SucceededStartCrewMember({ key }),
            onFailure: ({ message }) => OwnerMessage.FailedStartCrewMember({ key, message }),
          }),
        )
    }),
  )
}

export class RevokePairing extends Command.Service<RevokePairing>()('attn/RevokePairing', {
  args: { pairingId: Schema.String },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId }) =>
        phone.request(pairingId, { cmd: 'pairing_revoke' }).pipe(
          Effect.match({
            onSuccess: (reply) =>
              reply.event !== 'pairing_revoke_result'
                ? OwnerMessage.FailedRevokePairing({ pairingId, message: replyFailure(reply.event) })
                : reply.error
                  ? OwnerMessage.FailedRevokePairing({ pairingId, message: reply.error })
                  : OwnerMessage.SucceededRevokePairing({ pairingId }),
            onFailure: ({ message }) => OwnerMessage.FailedRevokePairing({ pairingId, message }),
          }),
        )
    }),
  )
}

export class SetPushBell extends Command.Service<SetPushBell>()('attn/SetPushBell', {
  args: {
    key: Schema.String,
    pairingId: Schema.String,
    sessionId: Schema.String,
    level: KnownPushLevel,
    scope: KnownPushBellScope,
    durationMs: Schema.NullOr(Schema.Finite),
  },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ key, pairingId, sessionId, level, scope, durationMs }) =>
        Effect.gen(function* () {
          const until =
            durationMs === null
              ? undefined
              : new Date((yield* Clock.currentTimeMillis) + durationMs).toISOString()
          return yield* phone.request(pairingId, {
            cmd: 'push_bell_set',
            session_id: sessionId,
            level,
            scope,
            ...(until ? { until } : {}),
          })
        }).pipe(
          Effect.match({
            onSuccess: (reply) =>
              reply.event !== 'push_bell_set_result'
                ? OwnerMessage.FailedPushBell({ key, message: replyFailure(reply.event) })
                : reply.error
                  ? OwnerMessage.FailedPushBell({ key, message: reply.error })
                  : OwnerMessage.SucceededPushBell({ key }),
            onFailure: ({ message }) => OwnerMessage.FailedPushBell({ key, message }),
          }),
        )
    }),
  )
}

export class ClearPushBell extends Command.Service<ClearPushBell>()('attn/ClearPushBell', {
  args: {
    key: Schema.String,
    pairingId: Schema.String,
    sessionId: Schema.String,
    scope: KnownPushBellScope,
  },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ key, pairingId, sessionId, scope }) =>
        phone.request(pairingId, { cmd: 'push_bell_clear', session_id: sessionId, scope }).pipe(
          Effect.match({
            onSuccess: (reply) =>
              reply.event !== 'push_bell_clear_result'
                ? OwnerMessage.FailedPushBell({ key, message: replyFailure(reply.event) })
                : reply.error
                  ? OwnerMessage.FailedPushBell({ key, message: reply.error })
                  : OwnerMessage.SucceededPushBell({ key }),
            onFailure: ({ message }) => OwnerMessage.FailedPushBell({ key, message }),
          }),
        )
    }),
  )
}

export class SetPushPrefs extends Command.Service<SetPushPrefs>()('attn/SetPushPrefs', {
  args: {
    pairingId: Schema.String,
    defaultLevel: Schema.optionalKey(KnownPushLevel),
    paused: Schema.optionalKey(Schema.Boolean),
    rules: Schema.optionalKey(PushRules),
  },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, defaultLevel, paused, rules }) =>
        phone
          .request(pairingId, {
            cmd: 'push_prefs_set',
            ...(defaultLevel !== undefined ? { default_level: defaultLevel } : {}),
            ...(paused !== undefined ? { paused } : {}),
            ...(rules !== undefined ? { rules: toHomeGatewayPushRules(rules) } : {}),
          })
          .pipe(
            Effect.match({
              onSuccess: (reply) =>
                reply.event !== 'push_prefs_set_result'
                  ? OwnerMessage.FailedPushPrefs({ pairingId, message: replyFailure(reply.event) })
                  : reply.error
                    ? OwnerMessage.FailedPushPrefs({ pairingId, message: reply.error })
                    : OwnerMessage.SucceededPushPrefs({ pairingId }),
              onFailure: ({ message }) => OwnerMessage.FailedPushPrefs({ pairingId, message }),
            }),
          )
    }),
  )
}

export class SendAnswer extends Command.Service<SendAnswer>()('attn/SendAnswer', {
  args: {
    pairingId: Schema.String,
    askId: Schema.String,
    answers: Schema.Array(Schema.Unknown),
    attachments: Schema.Array(Schema.String),
    submittedIds: Schema.Array(Schema.String),
    artifactsSeen: Schema.Array(Schema.Unknown),
    note: Schema.String,
    toChief: Schema.Boolean,
  },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, askId, answers, attachments, submittedIds, artifactsSeen, note, toChief }) =>
        phone
          .request(pairingId, {
            cmd: 'ask_answer',
            ask_id: askId,
            answers,
            note,
            ...(attachments.length > 0 ? { attachments } : {}),
            ...(toChief ? { to_chief: true } : {}),
            ...(artifactsSeen.length > 0 ? { artifacts_seen: artifactsSeen } : {}),
          })
          .pipe(
            Effect.match({
              onSuccess: (reply) =>
                reply.event !== 'ask_answer_result'
                  ? OwnerMessage.FailedSendAnswer({ pairingId, askId, message: replyFailure(reply.event) })
                  : reply.error
                    ? OwnerMessage.FailedSendAnswer({ pairingId, askId, message: reply.error })
                    : OwnerMessage.SucceededSendAnswer({ pairingId, askId, submittedIds }),
              onFailure: ({ message }) => OwnerMessage.FailedSendAnswer({ pairingId, askId, message }),
            }),
          )
    }),
  )
}

export class DismissAsk extends Command.Service<DismissAsk>()('attn/DismissAsk', {
  args: { pairingId: Schema.String, askId: Schema.String },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, askId }) =>
        phone.request(pairingId, { cmd: 'ask_dismiss', ask_id: askId }).pipe(
          Effect.match({
            onSuccess: (reply) =>
              reply.event !== 'ask_dismiss_result'
                ? OwnerMessage.FailedDismissAsk({ pairingId, askId, message: replyFailure(reply.event) })
                : reply.error
                  ? OwnerMessage.FailedDismissAsk({ pairingId, askId, message: reply.error })
                  : OwnerMessage.SucceededDismissAsk({ pairingId, askId }),
            onFailure: ({ message }) => OwnerMessage.FailedDismissAsk({ pairingId, askId, message }),
          }),
        )
    }),
  )
}

export class EndAgent extends Command.Service<EndAgent>()('attn/EndAgent', {
  args: {
    pairingId: Schema.String,
    sessionId: Schema.String,
    how: Schema.Literals(['close', 'reopen']),
  },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ how, ...open }) => {
        const failed = (message: string) =>
          OwnerMessage.FailedEndAgent({
            ...open,
            message: `${how === 'close' ? 'Could not close' : 'Could not resume'}: ${message}`,
          })
        return phone.request(open.pairingId, { cmd: `session_${how}`, session_id: open.sessionId }).pipe(
          Effect.match({
            onSuccess: (reply) =>
              reply.event !== `session_${how}_result`
                ? failed(replyFailure(reply.event))
                : 'error' in reply && reply.error
                  ? failed(reply.error)
                  : OwnerMessage.SucceededEndAgent(open),
            onFailure: ({ message }) => failed(message),
          }),
        )
      }
    }),
  )
}

export class FoldQueue extends Command.Service<FoldQueue>()('attn/FoldQueue', {
  args: { pairingId: Schema.String, fold: Schema.Boolean },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, fold }) => {
        const failed = (message: string) =>
          OwnerMessage.FailedFold({
            pairingId,
            message: `${fold ? 'Could not fold' : 'Could not expand'}: ${message}`,
          })
        return phone.request(pairingId, { cmd: 'queue_fold_set', fold }).pipe(
          Effect.match({
            onSuccess: (reply) =>
              reply.event !== 'queue_fold_set_result'
                ? failed(replyFailure(reply.event))
                : reply.error
                  ? failed(reply.error)
                  : OwnerMessage.SucceededFold({ pairingId }),
            onFailure: ({ message }) => failed(message),
          }),
        )
      }
    }),
  )
}

export class SettleTurn extends Command.Service<SettleTurn>()('attn/SettleTurn', {
  args: { pairingId: Schema.String, sessionId: Schema.String },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return (open) => {
        const failed = (message: string) => OwnerMessage.FailedSettle({ ...open, message })
        return phone.request(open.pairingId, { cmd: 'session_settle', session_id: open.sessionId }).pipe(
          Effect.match({
            onSuccess: (reply) =>
              reply.event !== 'session_settle_result'
                ? failed(replyFailure(reply.event))
                : reply.error
                  ? failed(reply.error)
                  : OwnerMessage.SucceededSettle(open),
            onFailure: ({ message }) => failed(message),
          }),
        )
      }
    }),
  )
}

export class FetchHarnessLogo extends Command.Service<FetchHarnessLogo>()('attn/FetchHarnessLogo', {
  args: { pairingId: Schema.String, hash: Schema.String },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, hash }) =>
        Effect.gen(function* () {
          const cached = yield* phone.cachedLogo(hash)
          if (cached !== null) return OwnerMessage.LoadedLogo({ hash, uri: cached })
          const reply = yield* phone.request(pairingId, { cmd: 'harness_logo', hash })
          if (reply.event === 'harness_logo_result' && reply.png_base64 && !reply.error) {
            const uri = yield* phone.saveLogo(hash, reply.png_base64)
            if (uri !== null) return OwnerMessage.LoadedLogo({ hash, uri })
          }
          return OwnerMessage.LoadedLogo({ hash, uri: null })
        }).pipe(Effect.orElseSucceed(() => OwnerMessage.LoadedLogo({ hash, uri: null })))
    }),
  )
}

export class LookUp extends Command.Service<LookUp>()('attn/LookUp', {
  args: {
    pairingId: Schema.String,
    kind: Schema.Literals(['seeds', 'sessions']),
    ids: Schema.Array(Schema.String),
  },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, kind, ids }) =>
        phone.request(pairingId, { cmd: kind === 'seeds' ? 'seed_lookup' : 'sessions_closed', ids }).pipe(
          Effect.match({
            onSuccess: (reply) => {
              const found = answersOf(reply)
              return found === null
                ? OwnerMessage.FailedLookUp({ pairingId, ids })
                : OwnerMessage.SucceededLookUp({
                    pairingId,
                    answers: Object.fromEntries(ids.map((id) => [id, found.get(id) ?? { found: 'nothing' }])),
                  })
            },
            onFailure: () => OwnerMessage.FailedLookUp({ pairingId, ids }),
          }),
        )
    }),
  )
}

/** What the home names for words: the one seed of a slug, and the one session of a short id. */
type WordsNamed = {
  readonly ids: Readonly<Record<string, string>>
  readonly seeds: Readonly<Record<string, SeedStatus>>
}

const slugsNamedIn = (reply: Reply): WordsNamed | null =>
  reply.event === 'seed_lookup_result' && !reply.error && reply.resolved_slugs !== undefined
    ? {
        ids: Object.fromEntries(reply.resolved_slugs.map(({ slug, seed_id }) => [slug, seed_id])),
        seeds: Object.fromEntries(reply.seeds.map(({ id, status }) => [id, status])),
      }
    : null

const refsNamedIn = (reply: Reply): WordsNamed | null =>
  reply.event === 'sessions_closed_result' && !reply.error && reply.resolved !== undefined
    ? { ids: Object.fromEntries(reply.resolved.map(({ ref, session_id }) => [ref, session_id])), seeds: {} }
    : null

export class LookUpWords extends Command.Service<LookUpWords>()('attn/LookUpWords', {
  args: {
    pairingId: Schema.String,
    kind: Schema.Literals(['slugs', 'refs']),
    words: Schema.Array(Schema.String),
    round: Schema.Finite,
  },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, kind, words, round }) =>
        phone
          .request(
            pairingId,
            kind === 'slugs'
              ? { cmd: 'seed_lookup', ids: [], slugs: words }
              : { cmd: 'sessions_closed', ids: [], refs: words },
          )
          .pipe(
            Effect.match({
              onSuccess: (reply) => {
                const named = kind === 'slugs' ? slugsNamedIn(reply) : refsNamedIn(reply)
                return named === null
                  ? OwnerMessage.FailedLookUpWords({ pairingId, words, round })
                  : OwnerMessage.SucceededLookUpWords({ pairingId, words, round, ...named })
              },
              onFailure: () => OwnerMessage.FailedLookUpWords({ pairingId, words, round }),
            }),
          )
    }),
  )
}

/** Asks the home which seed or session each word under a touch names. */
export class AskTouchedWords extends Command.Service<AskTouchedWords>()('attn/AskTouchedWords', {
  args: {
    pairingId: Schema.String,
    words: Schema.Array(Schema.String),
    held: Schema.Boolean,
    at: Schema.NullOr(Anchor),
    attempt: Schema.Finite,
    namesWords: Schema.Boolean,
  },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      const ask = (
        pairingId: string,
        ids: ReadonlyArray<string>,
        names: ReadonlyArray<string>,
        kind: Target['kind'],
      ): Effect.Effect<ReadonlyArray<readonly [string, Target]>> =>
        ids.length + names.length === 0
          ? Effect.succeed([])
          : phone
              .request(
                pairingId,
                kind === 'seed'
                  ? { cmd: 'seed_lookup', ids, ...(names.length > 0 && { slugs: names }) }
                  : { cmd: 'sessions_closed', ids, ...(names.length > 0 && { refs: names }) },
              )
              .pipe(
                Effect.map((reply) => {
                  const named = (kind === 'seed' ? slugsNamedIn(reply) : refsNamedIn(reply))?.ids ?? {}
                  const exact = Array.from(answersOf(reply)?.keys() ?? []).filter((id) => ids.includes(id))
                  return [...exact.map((id) => [id, id] as const), ...Object.entries(named)].map(
                    ([word, id]) => [word, { kind, id }] as const,
                  )
                }),
                Effect.orElseSucceed(() => []),
              )
      return ({ pairingId, words, held, at, attempt, namesWords }) => {
        const those = (kind: ReturnType<typeof wordKind>) => words.filter((word) => wordKind(word) === kind)
        return Effect.all(
          [
            ask(pairingId, those('seed'), namesWords ? those('slug') : [], 'seed'),
            ask(pairingId, those('session'), namesWords ? those('ref') : [], 'session'),
          ],
          { concurrency: 'unbounded' },
        ).pipe(
          Effect.map((found) =>
            OwnerMessage.AnsweredTouchedWords({
              pairingId,
              words,
              held,
              at,
              attempt,
              found: Object.fromEntries(found.flat()),
            }),
          ),
        )
      }
    }),
  )
}

export class CopyReference extends Command.Service<CopyReference>()('attn/CopyReference', {
  args: {
    text: Schema.String,
    target: CopyTarget,
    at: Schema.NullOr(Anchor),
    attempt: Schema.Finite,
  },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ text, ...copied }) =>
        phone.copy(text).pipe(
          Effect.match({
            onSuccess: () => OwnerMessage.SucceededCopyReference(copied),
            onFailure: () => OwnerMessage.FailedCopyReference(copied),
          }),
        )
    }),
  )
}

export const referenceFeedbackMs = 2000

const WaitBeforeReferenceFeedbackEnds = Command.make(
  'attn/WaitBeforeReferenceFeedbackEnds',
  { args: { attempt: Schema.Finite }, mode: 'switch' },
  ({ attempt }) =>
    Effect.as(Effect.sleep(referenceFeedbackMs), OwnerMessage.CompletedReferenceFeedback({ attempt })),
)

export const workerSeedIn = ({ workers }: HomeGatewaySessionsClosedResult, id: string): string | null =>
  workers?.find((worker) => worker.id === id)?.worker_seed ?? null

export const closedLogoIn = ({ logos }: HomeGatewaySessionsClosedResult, id: string): string | null =>
  logos?.find((entry) => entry.id === id)?.agent_logo ?? null

const answersOf = (reply: Reply): ReadonlyMap<string, LookedUp> | null => {
  if (reply.event === 'seed_lookup_result' && !reply.error)
    return new Map(reply.seeds.map(({ id, status }) => [id, { found: 'seed', status }]))
  if (reply.event === 'sessions_closed_result' && !reply.error)
    return new Map(
      reply.closed.map((id) => [
        id,
        { found: 'closed', workerSeed: workerSeedIn(reply, id), agentLogo: closedLogoIn(reply, id) },
      ]),
    )
  return null
}

const askLogos = (
  homes: OwnerModel['homes'],
  logos: OwnerModel['logos'],
  logosAsked: OwnerModel['logosAsked'],
  pairingId: string,
  hashes: Iterable<string | null>,
): { readonly logosAsked: OwnerModel['logosAsked']; readonly commands: ReadonlyArray<AppCommand> } => {
  const home = homes.find((candidate) => candidate.pairing.id === pairingId)
  if (!home || home.status !== 'online' || home.api < homeAgentLogoApi) {
    return { logosAsked, commands: [] }
  }
  const asked = new Set(logosAsked[pairingId] ?? [])
  const added: Array<string> = []
  for (const hash of hashes) {
    if (hash === null || !validLogoHash(hash) || logos[hash] !== undefined || asked.has(hash)) continue
    asked.add(hash)
    added.push(hash)
  }
  return added.length === 0
    ? { logosAsked, commands: [] }
    : {
        logosAsked: { ...logosAsked, [pairingId]: [...(logosAsked[pairingId] ?? []), ...added] },
        commands: added.map((hash) => FetchHarnessLogo.make({ pairingId, hash })),
      }
}

const imagesOf = (pairingId: string) => `${pairingId}\n`

export const imageKey = (pairingId: string, askId: string, src: string) =>
  `${imagesOf(pairingId)}${askId}\n${src}`

const gifData = 'data:image/gif;base64,'

const stillUrl = (url: string) => {
  if (!url.startsWith(gifData)) return url
  const bytes = fromBase64(url.slice(gifData.length))
  const still = stillOf(bytes)
  return still === bytes ? url : `${gifData}${toBase64(still)}`
}

export class LoadImage extends Command.Service<LoadImage>()('attn/LoadImage', {
  args: { pairingId: Schema.String, askId: Schema.String, src: Schema.String },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, askId, src }) => {
        const key = imageKey(pairingId, askId, src)
        return phone.fetchImage(pairingId, { cmd: 'ask_image', ask_id: askId, src }).pipe(
          Effect.match({
            onSuccess: (url) => OwnerMessage.SucceededLoadImage({ key, url, still: stillUrl(url) }),
            onFailure: (error) =>
              error instanceof ImageRefusedError
                ? OwnerMessage.FailedLoadImage({ key, message: error.message, retry: false })
                : OwnerMessage.FailedLoadImage({
                    key,
                    message: `Could not load ${src}: ${error.message}`,
                    retry: true,
                  }),
          }),
        )
      }
    }),
  )
}

export const SeedResult = Effect.fnUntraced(function* (
  pairingId: string,
  command: { readonly cmd: string; readonly [field: string]: unknown },
) {
  const phone = yield* Phone
  const reply = yield* phone.request(pairingId, command)
  if (reply.event !== 'seed_result') return replyFailure(reply.event)
  return reply.error ?? null
})

export const seedResultMessage = <M>(
  result: Effect.Effect<string | null, { readonly message: string }, Phone>,
  onSuccess: () => M,
  onFailure: (message: string) => M,
) =>
  result.pipe(
    Effect.match({
      onSuccess: (failure) => (failure === null ? onSuccess() : onFailure(failure)),
      onFailure: ({ message }) => onFailure(message),
    }),
  )

export const surfaceKey = (pairingId: string, surfaceId: string) => `${pairingId}/${surfaceId}`

const unanswered = 'No answer came back, so this may not have arrived.'

export class RunSurfaceAction extends Command.Service<RunSurfaceAction>()('attn/RunSurfaceAction', {
  args: {
    pairingId: Schema.String,
    surfaceId: Schema.String,
    nodeId: Schema.String,
    run: Schema.Finite,
    action: Schema.String,
    args: Schema.Record(Schema.String, Schema.Unknown),
  },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, surfaceId, nodeId, run, action, args }) => {
        const settled = (failure: string) =>
          OwnerMessage.SettledSurfaceAction({ pairingId, surfaceId, nodeId, run, failure })
        const run_id = crypto.randomUUID()
        const ofCard = cardSurface(surfaceId)
        return phone
          .request(
            pairingId,
            ofCard === null
              ? { cmd: 'surface_action', run_id, surface: surfaceId, node_id: nodeId, action, args }
              : {
                  cmd: 'module_run',
                  run_id,
                  module: ofCard.module,
                  command: action,
                  args: { id: nodeId, ...args, surface: ofCard.data },
                },
          )
          .pipe(
            Effect.match({
              onSuccess: (reply) => {
                if (reply.event !== 'surface_action_result' && reply.event !== 'module_result')
                  return settled(replyFailure(reply.event))
                if ('error' in reply && reply.error) return settled(reply.error)
                return settled(reply.outcome === 'ok' ? '' : reply.reason || unanswered)
              },
              onFailure: () => settled(unanswered),
            }),
          )
      }
    }),
  )
}

export class AddNote extends Command.Service<AddNote>()('attn/AddNote', {
  args: { key: Schema.String, pairingId: Schema.String, seedId: Schema.String, body: Schema.String },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ key, pairingId, seedId, body }) =>
        seedResultMessage<OwnerMessage>(
          SeedResult(pairingId, { cmd: 'seed_note', seed_id: seedId, body }),
          () => OwnerMessage.SucceededAddNote({ key, text: body }),
          (message) => OwnerMessage.FailedAddNote({ key, message }),
        ).pipe(Effect.provideService(Phone, phone))
    }),
  )
}

export class EndWait extends Command.Service<EndWait>()('attn/EndWait', {
  args: { key: Schema.String, pairingId: Schema.String, seedId: Schema.String, action: WaitAction },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ key, pairingId, seedId, action }) =>
        seedResultMessage<OwnerMessage>(
          SeedResult(pairingId, { cmd: 'seed_wait_end', seed_id: seedId, action }),
          () => OwnerMessage.SucceededEndWait({ key }),
          (message) => OwnerMessage.FailedEndWait({ key, message }),
        ).pipe(Effect.provideService(Phone, phone))
    }),
  )
}

export class RegisterPush extends Command.Service<RegisterPush>()('attn/RegisterPush', {
  args: { cloud: Schema.String, homeId: Schema.String, pushToken: PushToken },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ cloud, homeId, pushToken }) =>
        phone.registerPush({ cloud, homeId }, pushToken).pipe(
          Effect.match({
            onSuccess: () => OwnerMessage.RegisteredPush({ homeKey: pushHomeKey({ cloud, homeId }) }),
            onFailure: ({ message }) =>
              OwnerMessage.FailedPush({ homeKey: pushHomeKey({ cloud, homeId }), message }),
          }),
        )
    }),
  )
}

export class ReconcilePush extends Command.Service<ReconcilePush>()('attn/ReconcilePush', {
  args: {
    homeId: Schema.String,
    profileId: Schema.String,
    activeIds: Schema.Array(Schema.String),
  },
  success: Schema.Void,
  mode: 'queue',
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ homeId, profileId, activeIds }) => phone.reconcilePush(homeId, profileId, activeIds)
    }),
  )
}

const reconcilePush = (homeId: string, profileId: string, activeIds: ReadonlyArray<string>) =>
  ReconcilePush.make({ homeId, profileId, activeIds }).pipe(Command.asNoop)

export const activePushIds = (home: Home): ReadonlyArray<string> => [
  ...home.sessions.filter((session) => session.turnOwed).map((session) => `s:${session.id}`),
  ...home.asks.filter((ask) => ask.reply === null).map((ask) => `a:${ask.id}`),
]

const markPushSync = (
  sync: OwnerModel['pushSync'],
  pairingId: string,
  part: 'sessions' | 'asks',
): { readonly sync: OwnerModel['pushSync']; readonly ready: boolean } => {
  const prev = sync[pairingId] ?? { sessions: false, asks: false }
  const next = { ...prev, [part]: true }
  return { sync: { ...sync, [pairingId]: next }, ready: next.sessions && next.asks }
}

const registerWith = (homes: ReadonlyArray<PushHome>, pushToken: PushToken) =>
  [
    ...new Map(
      homes.map(({ cloud, homeId }) => [pushHomeKey({ cloud, homeId }), { cloud, homeId }]),
    ).values(),
  ].map(({ cloud, homeId }) => RegisterPush.make({ cloud, homeId, pushToken }))

type AppCommand =
  | ReturnType<typeof SavePairings.make>
  | ReturnType<typeof LoadImage.make>
  | ReturnType<typeof SendAnswer.make>
  | ReturnType<typeof DismissAsk.make>
  | ReturnType<typeof SettleTurn.make>
  | ReturnType<typeof EndWait.make>
  | ReturnType<typeof FetchHarnessLogo.make>
  | ReturnType<typeof EndAgent.make>
  | ReturnType<typeof FoldQueue.make>
  | ReturnType<typeof LookUp.make>
  | ReturnType<typeof LookUpWords.make>
  | ReturnType<typeof CopyReference.make>
  | ReturnType<typeof WaitBeforeReferenceFeedbackEnds.make>
  | ReturnType<typeof announceCopy>
  | ReturnType<typeof reconcilePush>
  | ReturnType<typeof discardAttachmentCommand>
  | ReturnType<typeof removeUploadCommand>

type Out = { readonly model: OwnerModel; readonly commands?: ReadonlyArray<AppCommand> }

const newHome = (pairing: Pairing): Home => ({
  pairing,
  api: 0,
  link: 0,
  status: 'connecting',
  reason: '',
  revoked: false,
  sessions: [],
  crewBetweenSessions: [],
  forBots: [],
  board: false,
  queueHoldsAsks: false,
  queueOrder: null,
  queueFolds: false,
  listed: false,
  asks: [],
  garden: null,
  pushPrefs: defaultPushPrefs,
  draftsRead: false,
})

const updateHome = (homes: ReadonlyArray<Home>, pairingId: string, change: (home: Home) => Home) =>
  homes.map((home) => (home.pairing.id === pairingId ? change(home) : home))

const save = (homes: ReadonlyArray<Home>) =>
  SavePairings.make({ pairings: homes.map((home) => home.pairing) })

const withKey = <V>(
  record: Readonly<Record<string, V>>,
  key: string,
  value: NoInfer<V> | null,
): Record<string, V> => {
  const { [key]: _, ...others } = record
  return value === null ? others : { ...others, [key]: value }
}

export class SendPrompt extends Command.Service<SendPrompt>()('attn/SendPrompt', {
  args: { key: Schema.String, pairingId: Schema.String, sessionId: Schema.String, text: Schema.String },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ key, pairingId, sessionId, text }) =>
        phone.request(pairingId, { cmd: 'submit_prompt', session_id: sessionId, text }).pipe(
          Effect.match({
            onSuccess: (reply) =>
              reply.event !== 'submit_result'
                ? OwnerMessage.FailedPrompt({ key, message: replyFailure(reply.event) })
                : reply.delivered
                  ? OwnerMessage.DeliveredPrompt({ key, text })
                  : OwnerMessage.FailedPrompt({ key, message: reply.message || 'Not sent.' }),
            onFailure: ({ message }) => OwnerMessage.FailedPrompt({ key, message }),
          }),
        )
    }),
  )
}

const submitFailureOf = (failure: HomeGatewayChatFailure | undefined): SubmitFailure | undefined =>
  failure === undefined
    ? undefined
    : {
        kind: failure.kind,
        ...(failure.details === undefined ? {} : { details: failure.details }),
        ...(failure.limit === undefined ? {} : { limit: failure.limit }),
        ...(failure.resets_at === undefined ? {} : { resetsAt: failure.resets_at }),
      }

export class SendWords extends Command.Service<SendWords>()('attn/SendWords', {
  args: {
    pairingId: Schema.String,
    sessionId: Schema.String,
    requestId: Schema.String,
    text: Schema.String,
    pictures: Schema.Array(Schema.String),
    afterTurn: Schema.Boolean,
    place: Schema.NullOr(Schema.Finite),
    summary: Schema.NullOr(Schema.String),
    restores: Schema.Boolean,
  },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, sessionId, requestId, text, pictures, afterTurn, place, summary, restores }) => {
        const sent = { pairingId, sessionId, requestId }
        const refused = (message: string, failure?: SubmitFailure) =>
          OwnerMessage.RefusedWords({ ...sent, message, ...(failure === undefined ? {} : { failure }) })
        const command = {
          cmd: 'submit_prompt',
          session_id: sessionId,
          text,
          ...(pictures.length > 0 ? { pictures } : {}),
          ...(afterTurn ? { after_turn: true } : {}),
          ...(place === null ? {} : { place }),
          ...(summary === null ? {} : { note: summary }),
          ...(restores ? { restore_files: true } : {}),
        }
        return phone.request(pairingId, command, requestId).pipe(
          Effect.match({
            onSuccess: (reply) => {
              if (reply.event !== 'submit_result') return refused(replyFailure(reply.event))
              return reply.delivered
                ? OwnerMessage.DeliveredWords(sent)
                : refused(reply.message || 'Not sent.', submitFailureOf(reply.failure))
            },
            onFailure: () => OwnerMessage.LostWords(sent),
          }),
        )
      }
    }),
  )
}

// A home of api 45 requires it, and one that reads `place` does not look at it.
const unreadBesidePlace = 0

export class WriteSummary extends Command.Service<WriteSummary>()('attn/WriteSummary', {
  args: {
    pairingId: Schema.String,
    sessionId: Schema.String,
    requestId: Schema.String,
    place: Schema.Finite,
  },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, sessionId, requestId, place }) => {
        const answered = (summary: Summary) =>
          OwnerMessage.AnsweredSummary({ pairingId, sessionId, requestId, summary })
        const failed = (why: string) => answered({ _tag: 'Failed', why })
        const command = { cmd: 'chat_note', session_id: sessionId, back_to: unreadBesidePlace, place }
        return phone.request(pairingId, command, requestId).pipe(
          Effect.match({
            onSuccess: (reply) => {
              if (reply.event !== 'chat_result') return failed(replyFailure(reply.event))
              if (reply.error !== undefined) return failed(reply.error)
              return reply.note === undefined
                ? failed('the answer was empty')
                : answered({ _tag: 'Written', text: reply.note })
            },
            onFailure: ({ message }) => failed(message),
          }),
        )
      }
    }),
  )
}

/** What the page of a home's answer holds, or the sentence that says why there is none. */
export const pageIn = <A>(
  reply: Reply,
  read: (page: Uint8Array) => A,
): { readonly holds: A } | { readonly why: string } => {
  if (reply.event !== 'chat_rows_page')
    return { why: reply.event === 'chat_rows_result' ? reply.error : replyFailure(reply.event) }
  try {
    return { holds: read(reply.page) }
  } catch (error) {
    return { why: error instanceof Error ? error.message : String(error) }
  }
}

export const placeFilesCommand = (sessionId: string, of: { place: number } | { restored: number }) => ({
  cmd: 'chat_point_files',
  session_id: sessionId,
  back_to: unreadBesidePlace,
  ...of,
})

export class AskPlaceFiles extends Command.Service<AskPlaceFiles>()('attn/AskPlaceFiles', {
  args: { pairingId: Schema.String, sessionId: Schema.String, place: Schema.Finite },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, sessionId, place }) => {
        const answered = (files: PlaceFiles | null) =>
          OwnerMessage.AnsweredPlaceFiles({ pairingId, sessionId, place, files })
        return phone.request(pairingId, placeFilesCommand(sessionId, { place })).pipe(
          Effect.match({
            onSuccess: (reply) => {
              const answer = pageIn(reply, readChangedFiles)
              return answered(
                'why' in answer ? { _tag: 'Stay', why: answer.why } : { _tag: 'Differ', ...answer.holds },
              )
            },
            onFailure: () => answered(null),
          }),
        )
      }
    }),
  )
}

const sendWords = (open: OpenSession, sending: NonNullable<ChatDraft['sending']>) =>
  SendWords.make({
    ...open,
    requestId: sending.requestId,
    text: sending.text,
    pictures: sending.pictures.map(({ id }) => id),
    afterTurn: sending.afterTurn,
    place: sending.place,
    summary: sending.summary,
    restores: sending.restores,
  })

export const hideKeyboard = Keyboard.Dismiss.make().pipe(Command.asNoop)

export const emptyComposer: Composer = { text: '', sending: false, note: '' }

const withComposer = (
  composers: OwnerModel['composers'],
  key: string,
  change: (composer: Composer) => Composer,
): OwnerModel['composers'] => {
  const next = change(composers[key] ?? emptyComposer)
  return withKey(composers, key, next.text === '' && !next.sending && next.note === '' ? null : next)
}

export const saysSomething = ({ text, pictures }: Pick<ChatDraft, 'text' | 'pictures'>): boolean =>
  text.trim() !== '' || pictures.length > 0

const withLook = (draft: ChatDraft, change: (look: Look) => Look): ChatDraft =>
  draft.look === null ? draft : { ...draft, look: change(draft.look) }

/** Changes the words of a new version, when the field holds those. */
const withVersion = (draft: ChatDraft, change: (words: Words) => Words): ChatDraft =>
  withLook(draft, (look) => {
    if (look.edits === null) return look
    const words = change(look.edits.words)
    return sameWords(look.edits.words, words)
      ? look
      : { ...look, edits: { ...look.edits, words, changed: true } }
  })

const withSummary = (draft: ChatDraft, change: (summary: Summary | null) => Summary | null): ChatDraft =>
  withLook(draft, (look) => ({ ...look, summary: change(look.summary) }))

/** Gives messages back that did not go. One sent from another place stands in the field, and the user looks there again. */
const stayedAt = (draft: ChatDraft, requestId: string, messages: ReadonlyArray<Words>): ChatDraft => {
  const [first, ...rest] = messages
  if (first === undefined || draft.departed?.requestId !== requestId)
    return withMessagesAhead(draft, messages)
  const { text, pictures } = first
  const { look } = draft.departed
  const again = { ...look, files: null }
  return look.edits === null
    ? { ...withMessagesAhead(draft, messages), look: again, departed: null }
    : {
        ...withMessagesAhead(draft, rest),
        look: { ...again, edits: { ...look.edits, words: { text, pictures }, changed: true } },
        departed: null,
      }
}

type Returned = Extract<OwnerMessage, { readonly _tag: 'ReturnedWords' }>['returned'][number]

const givenBack = (draft: ChatDraft, { requestId, messages, stayed }: Returned): ChatDraft => {
  const back =
    stayed === undefined
      ? withMessagesAhead(draft, messages)
      : {
          ...stayedAt(draft, requestId, messages),
          refused: { kind: 'go_back' as const, message: stayed },
          departed: null,
        }
  const inDraft = messages.length - (back.look !== draft.look && back.look?.edits ? 1 : 0)
  return { ...back, returned: draft.returned + inDraft }
}

/** Asks how the files differ from how they were at a place looked at, unless that is known. */
const askingFiles = (homes: OwnerModel['homes'], chatDrafts: OwnerModel['chatDrafts'], pairingId: string) => {
  const home = homes.find(({ pairing }) => pairing.id === pairingId)
  const prefix = composerKey({ pairingId, sessionId: '' })
  const unknown = Object.entries(chatDrafts).flatMap(([key, { look }]) =>
    home?.status === 'online' && home.api >= homeTreeApi && key.startsWith(prefix) && look?.files === null
      ? [{ key, sessionId: key.slice(prefix.length), place: look.place }]
      : [],
  )
  return {
    chatDrafts: unknown.reduce(
      (drafts, { key }) =>
        withKey(
          drafts,
          key,
          withLook(drafts[key]!, (look) => ({ ...look, files: { _tag: 'Coming' } })),
        ),
      chatDrafts,
    ),
    asks: unknown.map(({ sessionId, place }) => AskPlaceFiles.make({ pairingId, sessionId, place })),
  }
}

const boardError = ({ boardErrors }: OwnerModel, pairingId: string, error: string) => ({
  boardErrors: { ...boardErrors, [pairingId]: error },
})

const unconfirmedIn = (drafts: OwnerModel['chatDrafts'], pairingId: string) => {
  const prefix = composerKey({ pairingId, sessionId: '' })
  return Object.entries(drafts).flatMap(([key, { sending }]) =>
    key.startsWith(prefix) && sending?.unconfirmed
      ? [{ open: { pairingId, sessionId: key.slice(prefix.length) }, sending }]
      : [],
  )
}

export const notConnected = (homeName: string) => `Not sent: ${homeName} is not connected.`

const withoutPrefix = <V>(record: Readonly<Record<string, V>>, prefix: string): Record<string, V> =>
  Object.fromEntries(Object.entries(record).filter(([key]) => !key.startsWith(prefix)))

const forgotten = (model: OwnerModel, pairingId: string) => {
  const homes = model.homes.filter((home) => home.pairing.id !== pairingId)
  const pushHomes = new Set(homes.map((home) => pushHomeKey(home.pairing)))
  const droppedAskIds = new Set(askStagedPathsForPairing(model.drafts, model.askUploads, pairingId).ids)
  return {
    homes,
    attachSheet: model.attachSheet?.pairingId === pairingId ? null : model.attachSheet,
    agentSheet: null,
    askUploads: Object.fromEntries(Object.entries(model.askUploads).filter(([id]) => !droppedAskIds.has(id))),
    askAttachNotes: withoutPrefix(model.askAttachNotes, askKey(pairingId, '')),
    pendingDiscards: withKey(model.pendingDiscards, pairingId, null),
    pushRefusals: Object.fromEntries(
      Object.entries(model.pushRefusals).filter(([key]) => pushHomes.has(key)),
    ),
    pushSync: withKey(model.pushSync, pairingId, null),
    pushBellRequests: withoutPrefix(model.pushBellRequests, composerKey({ pairingId, sessionId: '' })),
    pushPrefsRequests: withKey(model.pushPrefsRequests, pairingId, null),
    forgets: withKey(model.forgets, pairingId, null),
    crewStarts: withoutPrefix(model.crewStarts, crewRowKey(pairingId, '')),
    lookedUp: withoutPrefix(model.lookedUp, mentionKey(pairingId, '')),
    words: withoutPrefix(model.words, mentionKey(pairingId, '')),
    reference:
      model.reference?.shown === 'menu' && model.reference.pairingId === pairingId ? null : model.reference,
    images: withoutPrefix(model.images, imagesOf(pairingId)),
    logosAsked: withKey(model.logosAsked, pairingId, null),
    waitRequests: withoutPrefix(model.waitRequests, waitKey(pairingId, '')),
    seedNotes: withoutPrefix(model.seedNotes, seedKey(pairingId, '')),
    seedChanges: withoutPrefix(model.seedChanges, seedKey(pairingId, '')),
    composers: withoutPrefix(model.composers, composerKey({ pairingId, sessionId: '' })),
    chatDrafts: withoutPrefix(model.chatDrafts, composerKey({ pairingId, sessionId: '' })),
    commentDrafts: withoutPrefix(model.commentDrafts, commentsOn(pairingId)),
    comments: model.comments.filter(({ file }) => file.pairingId !== pairingId),
    commentAnswers: withoutPrefix(model.commentAnswers, commentsOn(pairingId)),
    reviews: withoutPrefix(model.reviews, plansOf(pairingId)),
    unstoredReviews: model.unstoredReviews.filter((key) => !key.startsWith(plansOf(pairingId))),
    reviewChanges: withoutPrefix(model.reviewChanges, plansOf(pairingId)),
    sessionFiles: withoutPrefix(model.sessionFiles, composerKey({ pairingId, sessionId: '' })),
    drafts: withoutPrefix(model.drafts, askKey(pairingId, '')),
    answering: withoutPrefix(model.answering, askKey(pairingId, '')),
    settling: withoutPrefix(model.settling, composerKey({ pairingId, sessionId: '' })),
  }
}

const forgetCommands = (model: OwnerModel, { homes }: Pick<OwnerModel, 'homes'>, pairingId: string) => {
  const removed = model.homes.find((home) => home.pairing.id === pairingId)
  const paths = [
    ...chatStagedPathsForPairing(model.chatDrafts, pairingId),
    ...askStagedPathsForPairing(model.drafts, model.askUploads, pairingId).paths,
  ]
  return [
    save(homes),
    ...(removed ? [reconcilePush(removed.pairing.homeId, removed.pairing.profileId, [])] : []),
    ...paths.map(removeUploadCommand),
  ]
}

const keepsNotifying = (home: Home) =>
  `Its notifications keep arriving until you revoke this phone in attn → Settings → Phones on ${home.pairing.homeName}.`

const whyUnrevoked = (home: Home) =>
  home.status === 'online'
    ? `attn on ${home.pairing.homeName} is too old to revoke this phone from here. ${keepsNotifying(home)}`
    : `${home.pairing.homeName} is not connected, so it cannot revoke this phone now. ${keepsNotifying(home)}`

const startsStillBetweenSessions = (
  starts: OwnerModel['crewStarts'],
  pairingId: string,
  betweenSessions: ReadonlyArray<CrewMemberBetweenSessions>,
): OwnerModel['crewStarts'] => {
  const prefix = crewRowKey(pairingId, '')
  const still = new Set(betweenSessions.map((member) => crewRowKey(pairingId, member.crewMember)))
  return Object.fromEntries(
    Object.entries(starts).filter(([key]) => !key.startsWith(prefix) || still.has(key)),
  )
}

const askRowsOf = (home: Home): ReadonlyArray<AskRow> =>
  home.asks.map((ask) => {
    const chat = chatWithCard(home, ask)
    const asker = sessionOf(home, ask.sessionId)?.title
    return {
      key: askKey(home.pairing.id, ask.id),
      ask,
      pairing: home.pairing,
      from:
        chat === undefined
          ? askFrom(ask, asker)
          : [ask.seedTitle ?? ask.routine, chat.title].filter(Boolean).join(' · '),
      botChat: chat?.id ?? null,
      live: home.status === 'online',
      toChief: ask.stranded && hasChief(home),
      dismisses: home.api >= homeAskDismissApi,
      canAttach: home.api >= homeAttachmentsApi,
    }
  })

export const askRows = (homes: ReadonlyArray<Home>): ReadonlyArray<AskRow> =>
  homes
    .flatMap(askRowsOf)
    .filter((row) => row.ask.reply === null)
    .toSorted((a, b) => a.ask.createdAt - b.ask.createdAt || a.key.localeCompare(b.key))

export const askRowOf = (model: OwnerModel, pairingId: string, askId: string): AskRow | undefined => {
  const home = model.homes.find((candidate) => candidate.pairing.id === pairingId)
  return home ? askRowsOf(home).find((row) => row.ask.id === askId) : undefined
}

export const draftOf = (model: OwnerModel, key: string): Draft => model.drafts[key] ?? emptyDraft

export const answeringOf = (model: OwnerModel, key: string) => model.answering[key]

const withDraft = (model: OwnerModel, key: string, change: (draft: Draft) => Draft): OwnerModel => {
  if (answeringOf(model, key)?.status === 'sending') return model
  return {
    ...model,
    drafts: { ...model.drafts, [key]: change(draftOf(model, key)) },
    answering: withKey(model.answering, key, null),
  }
}

const withAnswer = (
  model: OwnerModel,
  key: string,
  questionKey: string,
  change: (answer: Answer) => Answer,
): OwnerModel =>
  withDraft(model, key, (draft) => ({
    ...draft,
    answers: {
      ...draft.answers,
      [questionKey]: change(draft.answers[questionKey] ?? emptyAnswer(questionKey)),
    },
  }))

const withoutDraft = (model: OwnerModel, key: string): OwnerModel => ({
  ...model,
  answering: withKey(model.answering, key, null),
  drafts: withKey(model.drafts, key, null),
  askAttachNotes: withKey(model.askAttachNotes, key, null),
})

const queueDiscards = (
  model: Pick<OwnerModel, 'homes' | 'pendingDiscards'>,
  pairingId: string,
  ids: ReadonlyArray<string>,
): {
  readonly pendingDiscards: OwnerModel['pendingDiscards']
  readonly commands: ReadonlyArray<ReturnType<typeof discardAttachmentCommand>>
} => {
  if (ids.length === 0) return { pendingDiscards: model.pendingDiscards, commands: [] }
  const home = model.homes.find((candidate) => candidate.pairing.id === pairingId)
  if (!home || home.api < homeAttachmentsApi || (home.status === 'closed' && home.revoked)) {
    return { pendingDiscards: model.pendingDiscards, commands: [] }
  }
  const online = home.status === 'online'
  const existing = model.pendingDiscards[pairingId] ?? {}
  const nextForPairing: Record<string, PendingDiscard> = { ...existing }
  const commands: Array<ReturnType<typeof discardAttachmentCommand>> = []
  let changed = false
  for (const attachmentId of ids) {
    const current = nextForPairing[attachmentId]
    if (current !== undefined) {
      if (online && !current.sending) {
        const attempt = current.attempt + 1
        nextForPairing[attachmentId] = { attempt, sending: true }
        commands.push(discardAttachmentCommand(pairingId, attachmentId, attempt))
        changed = true
      }
      continue
    }
    changed = true
    if (online) {
      nextForPairing[attachmentId] = { attempt: 1, sending: true }
      commands.push(discardAttachmentCommand(pairingId, attachmentId, 1))
    } else {
      nextForPairing[attachmentId] = { attempt: 0, sending: false }
    }
  }
  return {
    pendingDiscards: changed
      ? { ...model.pendingDiscards, [pairingId]: nextForPairing }
      : model.pendingDiscards,
    commands,
  }
}

const flushPendingDiscards = (
  pendingDiscards: OwnerModel['pendingDiscards'],
  pairingId: string,
  api: number,
): {
  readonly pendingDiscards: OwnerModel['pendingDiscards']
  readonly commands: ReadonlyArray<ReturnType<typeof discardAttachmentCommand>>
} => {
  const existing = pendingDiscards[pairingId]
  if (!existing) return { pendingDiscards, commands: [] }
  if (api < homeAttachmentsApi) {
    return { pendingDiscards: withKey(pendingDiscards, pairingId, null), commands: [] }
  }
  const nextForPairing: Record<string, PendingDiscard> = {}
  const commands: Array<ReturnType<typeof discardAttachmentCommand>> = []
  for (const [attachmentId, entry] of Object.entries(existing)) {
    const attempt = entry.attempt + 1
    nextForPairing[attachmentId] = { attempt, sending: true }
    commands.push(discardAttachmentCommand(pairingId, attachmentId, attempt))
  }
  return {
    pendingDiscards:
      Object.keys(nextForPairing).length === 0
        ? withKey(pendingDiscards, pairingId, null)
        : { ...pendingDiscards, [pairingId]: nextForPairing },
    commands,
  }
}

const cleanAskDraft = (
  model: OwnerModel,
  pairingId: string,
  askId: string,
  submittedIds: ReadonlySet<string>,
): Out => {
  const key = askKey(pairingId, askId)
  const draft = model.drafts[key]
  if (draft === undefined) return { model: withoutDraft(model, key) }
  const items = allAskDraftAttachments(draft)
  const dropIds = new Set(items.map((item) => item.id))
  const commands: Array<AppCommand> = []
  const discardIds: Array<string> = []
  for (const item of items) {
    const staged = model.askUploads[item.id]
    if (staged === undefined) continue
    commands.push(removeUploadCommand(staged.path))
    if (!submittedIds.has(item.id) && staged.unsent) discardIds.push(item.id)
  }
  const queued = queueDiscards(model, pairingId, discardIds)
  commands.push(...queued.commands)
  const askUploads = Object.fromEntries(Object.entries(model.askUploads).filter(([id]) => !dropIds.has(id)))
  return {
    model: { ...withoutDraft(model, key), askUploads, pendingDiscards: queued.pendingDiscards },
    commands,
  }
}

const withFailure = (model: OwnerModel, key: string, message: string): OwnerModel => ({
  ...model,
  answering: { ...model.answering, [key]: { status: 'failed', message } },
})

const dismissAsk = (model: OwnerModel, pairingId: string, askId: string): Out => {
  const row = askRowOf(model, pairingId, askId)
  const key = askKey(pairingId, askId)
  if (!row || answeringOf(model, key)?.status === 'sending') return { model }
  if (!row.dismisses || !draftDismisses(row.ask, draftOf(model, key))) return { model }
  return {
    model: { ...model, answering: { ...model.answering, [key]: { status: 'sending' } } },
    commands: [DismissAsk.make({ pairingId, askId })],
  }
}

const sendDraft = (model: OwnerModel, pairingId: string, askId: string): Out => {
  const row = askRowOf(model, pairingId, askId)
  const key = askKey(pairingId, askId)
  if (!row || answeringOf(model, key)?.status === 'sending') return { model }
  const draft = draftOf(model, key)
  if (!draftSendable(row.ask, draft)) return { model }
  const answers = draftAnswers(row.ask, draft)
  const attachments = draftNoteAttachments(draft)
  const submittedIds = [...answers.flatMap((answer) => answer.attachments ?? []), ...attachments]
  return {
    model: { ...model, answering: { ...model.answering, [key]: { status: 'sending' } } },
    commands: [
      SendAnswer.make({
        pairingId: row.pairing.id,
        askId: row.ask.id,
        answers,
        attachments,
        submittedIds,
        artifactsSeen: draftArtifactsSeen(draft),
        note: draft.note.trim(),
        toChief: row.toChief,
      }),
    ],
  }
}

export const askMarkdowns = (ask: PhoneAsk): ReadonlyArray<string> =>
  ask.parts.flatMap((part) => [part.markdown ?? '', part.question?.context ?? ''].filter(Boolean))

export const seedKey = (pairingId: string, seedId: string) => `${pairingId}/${seedId}`

const wantDiagrams = (diagrams: OwnerModel['diagrams'], wanted: Iterable<string>): OwnerModel['diagrams'] => {
  const kept: Record<string, DiagramState> = {}
  for (const code of wanted) kept[code] = diagrams[code] ?? { status: 'loading' }
  return kept
}

const shownMarkdowns = (homes: ReadonlyArray<Home>, seedVisuals: ReadonlyArray<SeedVisuals>) => [
  ...homes.flatMap((home) => home.asks.flatMap(askMarkdowns)),
  ...seedVisuals.flatMap((shown) => shown.markdowns),
]

const shownSeedDiagrams = (seedVisuals: ReadonlyArray<SeedVisuals>): ReadonlyArray<string> =>
  seedVisuals.flatMap((shown) => shown.diagrams)

export const emptyNote: NoteDraft = { text: '', sending: false, error: '' }

const withNote = (model: OwnerModel, key: string, change: (note: NoteDraft) => NoteDraft): OwnerModel => {
  const next = change(model.seedNotes[key] ?? emptyNote)
  return {
    ...model,
    seedNotes: withKey(
      model.seedNotes,
      key,
      next.text === '' && !next.sending && next.error === '' ? null : next,
    ),
  }
}

const entriesWhere = <A>(record: Readonly<Record<string, A>>, keep: (id: string, value: A) => boolean) =>
  Object.fromEntries(Object.entries(record).filter(([id, value]) => keep(id, value)))

export const noSurfaceWork: SurfaceWork = { draft: emptySurfaceDraft, runs: {}, unsent: {} }

const withSurface = (
  model: OwnerModel,
  key: string,
  change: (work: SurfaceWork) => SurfaceWork,
): OwnerModel['surfaces'] => {
  const next = change(model.surfaces[key] ?? noSurfaceWork)
  const held = new Set(draftedIds(next.draft))
  const holds = held.size > 0 || Object.keys(next.runs).length > 0
  const unsent = entriesWhere(next.unsent, (id) => held.has(id))
  return withKey(model.surfaces, key, holds ? { ...next, unsent } : null)
}

/** The titles of the surfaces that an ask links and that hold answers the person has not sent. */
export const unsentIn = (model: OwnerModel, pairingId: string, ask: PhoneAsk): ReadonlyArray<string> => [
  ...new Set(
    [ask.subject, ...askMarkdowns(ask)]
      .flatMap((markdown) => linkedSurfaces(markdown))
      .flatMap((id) => Object.values(model.surfaces[surfaceKey(pairingId, id)]?.unsent ?? {}))
      .map(({ title }) => title),
  ),
]

const settledSurface = (
  { draft, runs, unsent }: SurfaceWork,
  nodeId: string,
  settled: number,
  failure: string,
): SurfaceWork => {
  const run = runs[nodeId]
  if (run?.status !== 'busy' || run.run !== settled) return { draft, runs, unsent }
  return {
    draft:
      failure === ''
        ? draftAfter(draft, run.takes)
        : run.undo === null
          ? draft
          : draftUndone(draft, nodeId, run.undo),
    runs: withKey(
      runs,
      nodeId,
      failure !== ''
        ? { status: 'failed', reason: failure }
        : run.gives === nodeId
          ? { status: 'sent' }
          : null,
    ),
    unsent: failure === '' ? unsent : { ...run.sending, ...unsent },
  }
}

const bump = (counts: Readonly<Record<string, number>>, key: string) => ({
  ...counts,
  [key]: (counts[key] ?? 0) + 1,
})

const requestsStillWaiting = (
  requests: OwnerModel['waitRequests'],
  pairingId: string,
  seeds: ReadonlyArray<GardenSeed>,
): OwnerModel['waitRequests'] => {
  const prefix = waitKey(pairingId, '')
  const stillOpen = new Set(
    seeds.flatMap((seed) => (seed.wait && seed.wait.ended === null ? [waitKey(pairingId, seed.id)] : [])),
  )
  return Object.fromEntries(
    Object.entries(requests).filter(([key]) => !key.startsWith(prefix) || stillOpen.has(key)),
  )
}

const askIds = new WeakMap<PhoneAsk, MentionedIds>()

const askText = (ask: PhoneAsk): string =>
  [
    ask.subject,
    ask.re?.answer ?? '',
    ...ask.parts.flatMap((part) => [
      part.markdown ?? '',
      part.question?.prompt ?? '',
      part.question?.context ?? '',
      ...(part.question?.choices.flatMap((choice) => [choice.label, choice.description ?? '']) ?? []),
    ]),
  ].join('\n')

const idsInAsk = (ask: PhoneAsk): MentionedIds => {
  const known = askIds.get(ask)
  if (known) return known
  const ids = writtenIds(askText(ask), false)
  askIds.set(ask, ids)
  return ids
}

// The home answers at most 200 ids or slugs a request (`MaxGardenLookupIDs`).
const idsInOneLookUp = 200

const inLookUps = (words: ReadonlyArray<string>): ReadonlyArray<ReadonlyArray<string>> =>
  Array.from({ length: Math.ceil(words.length / idsInOneLookUp) }, (_, at) =>
    words.slice(at * idsInOneLookUp, (at + 1) * idsInOneLookUp),
  )

const lookUpMentions = (model: OwnerModel): Out => {
  const lookedUp: Record<string, LookedUp> = { ...model.lookedUp }
  const words: Record<string, WordLookedUp> = { ...model.words }
  const round = model.lookUpRound + 1
  const commands: Array<AppCommand> = []
  for (const home of model.homes) {
    if (home.status !== 'online' || home.api < homeMentionsApi) continue
    const pairingId = home.pairing.id
    const shownAsks = new Set(
      model.seedVisuals.flatMap((shown) =>
        (shown.asks ?? []).filter((ask) => ask.pairingId === pairingId).map((ask) => ask.askId),
      ),
    )
    const mentioned = [
      ...model.seedVisuals.flatMap((shown) => shown.mentioned.filter((ids) => ids.pairingId === pairingId)),
      ...home.asks.filter((ask) => shownAsks.has(ask.id)).map(idsInAsk),
    ]
    const written = (kind: keyof MentionedIds) => new Set(mentioned.flatMap((ids) => ids[kind]))
    const slugs = [...written('slugs')]
    const refs = [...written('refs')]
    const namedBy = (some: ReadonlyArray<string>) =>
      some.flatMap((word) => words[mentionKey(pairingId, word)]?.id ?? [])
    const ask = (
      kind: 'seeds' | 'sessions',
      held: ReadonlyArray<{ readonly id: string }>,
      named: ReadonlyArray<string>,
    ) => {
      const known = new Set(held.map(({ id }) => id))
      const lacking: Array<string> = []
      for (const id of new Set([...written(kind), ...named])) {
        const key = mentionKey(pairingId, id)
        if (known.has(id)) delete lookedUp[key]
        else if (lookedUp[key] === undefined) {
          lacking.push(id)
          lookedUp[key] = { found: 'asking' }
        }
      }
      for (const ids of inLookUps(lacking)) commands.push(LookUp.make({ pairingId, kind, ids }))
    }
    const askWords = (kind: 'slugs' | 'refs', some: ReadonlyArray<string>) => {
      const unasked = some.filter((word) => (words[mentionKey(pairingId, word)]?.round ?? null) === null)
      for (const word of unasked) {
        const key = mentionKey(pairingId, word)
        words[key] = { id: words[key]?.id ?? null, round }
      }
      for (const asked of inLookUps(unasked))
        commands.push(LookUpWords.make({ pairingId, kind, words: asked, round }))
    }
    if (home.garden !== null) ask('seeds', home.garden, namedBy(slugs))
    if (home.listed) ask('sessions', [...home.sessions, ...home.forBots], namedBy(refs))
    if (home.api < homeReferencesApi) continue
    if (home.garden !== null) askWords('slugs', slugs)
    if (home.listed) {
      const starts = new Set(
        [
          ...home.sessions.map(({ id }) => id),
          ...home.forBots.map(({ id }) => id),
          ...written('sessions'),
        ].map((id) => id.slice(0, 8)),
      )
      askWords(
        'refs',
        refs.filter((ref) => !isHexRef(ref) || starts.has(ref)),
      )
    }
  }
  return { model: { ...model, lookedUp, words, lookUpRound: round }, commands }
}

const withoutLookUps = (
  lookedUp: OwnerModel['lookedUp'],
  pairingId: string,
  drops: (key: string, answer: LookedUp) => boolean,
): OwnerModel['lookedUp'] => {
  const prefix = mentionKey(pairingId, '')
  return Object.fromEntries(
    Object.entries(lookedUp).filter(([key, answer]) => !key.startsWith(prefix) || !drops(key, answer)),
  )
}

const wordsToAskAgain = (
  words: OwnerModel['words'],
  pairingId: string,
  asksAgain: (word: string, known: WordLookedUp) => boolean,
): OwnerModel['words'] => {
  const prefix = mentionKey(pairingId, '')
  return Object.fromEntries(
    Object.entries(words).map(([key, known]) =>
      key.startsWith(prefix) && asksAgain(key.slice(prefix.length), known)
        ? [key, { ...known, round: null }]
        : [key, known],
    ),
  )
}

const isRef = (word: string) => wordKind(word) === 'ref'

const sessionIdsOf = (home: OwnerModel['homes'][number] | undefined) =>
  new Set([...(home?.sessions ?? []), ...(home?.forBots ?? [])].map(({ id }) => id))

const isSameSet = (a: ReadonlySet<string>, b: ReadonlySet<string>) =>
  a.size === b.size && [...a].every((one) => b.has(one))

const copyReference = (model: OwnerModel, target: Target, at: Anchor | null): Out => {
  const text = shortId(target)
  if (text === null) return { model }
  const attempt = model.referenceAttempt + 1
  return {
    model: { ...model, reference: null, referenceAttempt: attempt },
    commands: [CopyReference.make({ text, target, at, attempt })],
  }
}

const holdReference = (model: OwnerModel, held: Reference & { readonly at: Anchor | null }): Out =>
  shortId(held.target) === null
    ? { model }
    : {
        model: {
          ...model,
          reference: { shown: 'menu', ...held },
          referenceAttempt: model.referenceAttempt + 1,
        },
      }

const touchReference = (
  model: OwnerModel,
  touched: Reference & { readonly at: Anchor | null },
  held: boolean,
): Out => (held ? holdReference(model, touched) : copyReference(model, touched.target, touched.at))

const copiedText: Record<Target['kind'], string> = {
  seed: 'Seed id copied',
  session: 'Session id copied',
}

export const copyFeedbackText = (shown: 'copied' | 'failed', { kind }: Target) =>
  shown === 'copied' ? copiedText[kind] : 'Couldn’t copy'

const announceCopy = (announcement: string) =>
  AccessibilityInfo.Announce.make({ announcement }).pipe(Command.asNoop)

const answerCopy = (
  model: OwnerModel,
  shown: 'copied' | 'failed',
  { target, at, attempt }: { readonly target: Target; readonly at: Anchor | null; readonly attempt: number },
): Out => {
  if (attempt !== model.referenceAttempt) return { model }
  const said = copyFeedbackText(shown, target)
  return {
    model: { ...model, reference: { shown, target, at, attempt } },
    commands: [
      announceCopy(`${said}${shown === 'copied' ? ',' : ''} ${shortId(target)}`),
      WaitBeforeReferenceFeedbackEnds.make({ attempt }),
    ],
  }
}

/** The seed or session of this exact id, when the phone holds it. */
const heldTarget = (home: OwnerModel['homes'][number] | undefined, word: string): Target | null => {
  const kind = wordKind(word)
  if (kind === 'seed' && home?.garden?.some(({ id }) => id === word)) return { kind, id: word }
  return kind === 'session' && sessionIdsOf(home).has(word) ? { kind, id: word } : null
}

const receiveGarden = (
  model: OwnerModel,
  pairingId: string,
  seeds: ReadonlyArray<GardenSeed>,
): OwnerModel => ({
  ...model,
  homes: updateHome(model.homes, pairingId, (home) => ({ ...home, garden: seeds })),
  waitRequests: requestsStillWaiting(model.waitRequests, pairingId, seeds),
  words: wordsToAskAgain(model.words, pairingId, (word) => !isRef(word)),
})

const receiveAsks = (model: OwnerModel, pairingId: string, asks: ReadonlyArray<PhoneAsk>): Out => {
  const homes = updateHome(model.homes, pairingId, (home) => ({ ...home, asks }))
  const markdowns = shownMarkdowns(homes, model.seedVisuals)
  keepParsed(markdowns)
  const openAsks = new Set(
    homes.flatMap((home) =>
      home.asks.filter((ask) => ask.reply === null).map((ask) => askKey(home.pairing.id, ask.id)),
    ),
  )
  const listed = new Set(homes.flatMap((home) => home.asks.map((ask) => askKey(home.pairing.id, ask.id))))
  const ofListed = <V>(record: Readonly<Record<string, V>>) =>
    Object.fromEntries(Object.entries(record).filter(([key]) => listed.has(key)))
  const ofOpen = <V>(record: Readonly<Record<string, V>>) =>
    Object.fromEntries(Object.entries(record).filter(([key]) => openAsks.has(key)))
  const droppedAskIds = new Set<string>()
  const cleanupCommands: Array<AppCommand> = []
  for (const [key, draft] of Object.entries(model.drafts)) {
    if (openAsks.has(key)) continue
    for (const item of allAskDraftAttachments(draft)) {
      droppedAskIds.add(item.id)
      const staged = model.askUploads[item.id]
      if (staged !== undefined) cleanupCommands.push(removeUploadCommand(staged.path))
    }
  }
  const askUploads =
    droppedAskIds.size === 0
      ? model.askUploads
      : Object.fromEntries(Object.entries(model.askUploads).filter(([id]) => !droppedAskIds.has(id)))
  const images: Record<string, ImageState> = {}
  const loads: Array<{ pairingId: string; askId: string; src: string }> = []
  for (const home of homes) {
    for (const ask of home.asks) {
      for (const src of visualsOf(askMarkdowns(ask)).images) {
        const key = imageKey(home.pairing.id, ask.id, src)
        const shown = model.images[key]
        const needed = !shown || (shown.status === 'failed' && shown.retry)
        if (home.pairing.id === pairingId && ask.reply === null && needed) {
          loads.push({ pairingId, askId: ask.id, src })
          images[key] = { status: 'loading' }
        } else if (shown) images[key] = shown
      }
    }
  }
  const synced = markPushSync(model.pushSync, pairingId, 'asks')
  const updatedHome = synced.ready
    ? homes.find((home) => home.pairing.id === pairingId && home.api >= homePushReconcileApi)
    : undefined
  const commands: Array<AppCommand> = [...loads.map((load) => LoadImage.make(load)), ...cleanupCommands]
  if (updatedHome) {
    commands.push(
      reconcilePush(updatedHome.pairing.homeId, updatedHome.pairing.profileId, activePushIds(updatedHome)),
    )
  }
  return {
    model: {
      ...model,
      homes,
      pushSync: synced.sync,
      images,
      diagrams: wantDiagrams(model.diagrams, [
        ...visualsOf(markdowns).diagrams,
        ...shownSeedDiagrams(model.seedVisuals),
      ]),
      drafts: ofOpen(model.drafts),
      answering: ofListed(model.answering),
      askUploads,
      askAttachNotes: ofOpen(model.askAttachNotes),
    },
    commands,
  }
}

const withWaitRequest = (model: OwnerModel, key: string, request: WaitRequest | null): OwnerModel => ({
  ...model,
  waitRequests: withKey(model.waitRequests, key, request),
})

const sendWaitEnd = (model: OwnerModel, pairingId: string, seedId: string, action: WaitAction): Out => {
  const key = waitKey(pairingId, seedId)
  return model.waitRequests[key]?.status === 'sending'
    ? { model }
    : {
        model: withWaitRequest(model, key, { status: 'sending', action }),
        commands: [EndWait.make({ key, pairingId, seedId, action })],
      }
}

const homeChatDraft = ({ session_id, generation, text, pictures }: HomeGatewayChatDraft): HomeChatDraft => ({
  sessionId: session_id,
  generation,
  words: { text, pictures },
})

/** The homes whose queue the user can fold. */
export const foldingHomes = (owner: OwnerModel): ReadonlyArray<Home> =>
  owner.homes.filter((home) => home.queueOrder !== null && home.api >= homeQueueFoldApi)

const linkMessage = (pairingId: string, event: LinkEvent): OwnerMessage | null => {
  switch (event._tag) {
    case 'Welcomed':
      return OwnerMessage.WelcomedByHome({
        pairingId,
        api: event.api,
        homeName: event.homeName,
        profileName: event.profileName,
        ...(event.pushPrefs ? { pushPrefs: fromHomeGatewayPushPrefs(event.pushPrefs) } : {}),
      })
    case 'PushPrefs':
      return OwnerMessage.ReceivedPushPrefs({
        pairingId,
        pushPrefs: fromHomeGatewayPushPrefs(event.pushPrefs),
      })
    case 'Sessions':
      return OwnerMessage.ReceivedSessions({
        pairingId,
        sessions: event.sessions.map(fromHomeGatewaySession),
        crewBetweenSessions: event.crewBetweenSessions.map(fromHomeGatewayCrewMemberBetweenSessions),
        forBots: event.forBots.map(fromHomeGatewaySession),
        board: event.board,
        queueHoldsAsks: event.queueHoldsAsks,
        queueOrder: event.queueOrder === null ? null : fromHomeGatewayQueueOrder(event.queueOrder),
        queueFolds: event.queueFolds,
      })
    case 'Asks':
      return OwnerMessage.ReceivedAsks({ pairingId, asks: event.asks.map(fromHomeGatewayAsk) })
    case 'Garden':
      return OwnerMessage.ReceivedGarden({ pairingId, seeds: event.seeds.map(fromHomeGatewaySeed) })
    case 'SeedChanged':
      return OwnerMessage.ChangedSeed({ pairingId, seedId: event.seedId })
    case 'PlanReviewChanged': {
      const { seed_id: seedId, note } = event.plan
      return OwnerMessage.ChangedReview({
        plan: {
          pairingId,
          ...(seedId === undefined ? {} : { seedId }),
          ...(note === undefined ? {} : { note }),
        },
      })
    }
    case 'ChatDrafts':
      return OwnerMessage.ReceivedChatDrafts({ pairingId, drafts: event.drafts.map(homeChatDraft) })
    case 'ChatDraftChanged':
      return OwnerMessage.ReceivedChatDraft({ pairingId, draft: homeChatDraft(event.draft) })
    case 'HomeOffline':
      return OwnerMessage.WentOffline({ pairingId })
    case 'Lost':
      return OwnerMessage.LostHome({ pairingId, reason: event.reason })
    case 'Closed':
      return OwnerMessage.ClosedByHome({ pairingId, reason: event.reason, revoked: event.revoked })
    default:
      return null
  }
}

export const linkTo = (target: LinkTarget) =>
  Subscription.make(
    'link',
    [
      target.id,
      target.cloud,
      target.homeId,
      target.homeNoisePub,
      target.homeName,
      target.profileId,
      target.pairedAt,
    ],
    () =>
      Stream.unwrap(
        Effect.gen(function* () {
          const phone = yield* Phone
          return phone.link(target)
        }),
      ).pipe(
        Stream.map((event) => linkMessage(target.id, event)),
        Stream.filter((message): message is OwnerMessage => message !== null),
      ),
  )

const pushMessage = (event: PushEvent): OwnerMessage =>
  event._tag === 'Token'
    ? OwnerMessage.ReceivedPushToken({ pushToken: event.token })
    : OwnerMessage.RefusedPush({ message: event.message })

export const pushTokens = Subscription.make(
  'push-tokens',
  Stream.unwrap(Effect.map(Phone, (phone) => phone.pushTokens)).pipe(Stream.map(pushMessage)),
)

export const notificationTaps = Subscription.make(
  'notification-taps',
  Stream.unwrap(Effect.map(Phone, (phone) => phone.notificationTaps)).pipe(
    Stream.map(({ homeId, profileId, sessionId, askId, call }) =>
      OwnerMessage.TappedNotification({ pairingId: pairingIdOf(homeId, profileId), sessionId, askId, call }),
    ),
  ),
)

const clock = Subscription.make(
  'clock',
  Stream.tick('30 seconds').pipe(
    Stream.mapEffect(() => Clock.currentTimeMillis),
    Stream.map((now) => OwnerMessage.Ticked({ now })),
  ),
)

const ticks = (model: OwnerModel) =>
  model.seedVisuals.some((shown) => shown.ages) ||
  model.homes.some(
    (home) =>
      home.asks.length > 0 ||
      (home.pushPrefs.pausedUntil !== null && (model.now <= 0 || home.pushPrefs.pausedUntil > model.now)) ||
      home.sessions.some(
        (session) =>
          session.waitingSince !== null ||
          session.lastLineAt !== null ||
          (session.pushBell !== null &&
            session.pushBell.until !== null &&
            (model.now <= 0 || session.pushBell.until > model.now)),
      ) ||
      (home.garden ?? []).some(
        (seed) =>
          seed.wait !== null &&
          (seed.wait.ended === null || model.now - seed.wait.ended.at < endedWaitShownMs),
      ),
  )

const detectPlatform = Command.make('attn/DetectPlatform', {}, () =>
  Effect.map(Native.Device, (device) => OwnerMessage.DetectedPlatform({ os: device.os })),
).make({})

export const initialModel: OwnerModel = {
  afterSettling: 'next',
  composers: {},
  chatDrafts: {},
  dark: false,
  os: 'unknown',
  loaded: false,
  unreadablePairings: '',
  foreground: true,
  homes: [],
  crewStarts: {},
  forgets: {},
  pairingFlow: 'idle',
  pairingMessage: '',
  typedCode: '',
  now: 0,
  attachSheet: null,
  agentSheet: null,
  ending: {},
  folding: {},
  openRuns: [],
  askUploads: {},
  askAttachNotes: {},
  pendingDiscards: {},
  drafts: {},
  answering: {},
  settling: {},
  images: {},
  logos: {},
  logosAsked: {},
  diagrams: {},
  notebookOf: null,
  boardErrors: {},
  commentDrafts: {},
  comments: [],
  unstoredComments: [],
  commentAnswers: {},
  reviews: {},
  unstoredReviews: [],
  reviewChanges: {},
  sessionFiles: {},
  surfaces: {},
  surfaceRuns: 0,
  seedNotes: {},
  seedChanges: {},
  seedVisuals: [],
  lookedUp: {},
  words: {},
  lookUpRound: 0,
  reference: null,
  referenceAttempt: 0,
  waitRequests: {},
  pushToken: null,
  pushNote: '',
  pushRefusals: {},
  pushSync: {},
  pushBellRequests: {},
  pushPrefsRequests: {},
}

const resumePairingUploads = (
  chatDrafts: OwnerModel['chatDrafts'],
  drafts: OwnerModel['drafts'],
  askUploads: OwnerModel['askUploads'],
  pairingId: string,
): {
  readonly chatDrafts: OwnerModel['chatDrafts']
  readonly drafts: OwnerModel['drafts']
  readonly askUploads: OwnerModel['askUploads']
} => {
  const chatPrefix = composerKey({ pairingId, sessionId: '' })
  const nextChatDrafts: Record<string, ChatDraft> = { ...chatDrafts }
  for (const [key, draft] of Object.entries(chatDrafts)) {
    if (!key.startsWith(chatPrefix)) continue
    if (draft.pendingPictures.length === 0 && draft.files.length === 0) continue
    const nextPhoneUploads: Record<string, StagedUpload> = { ...draft.phoneUploads }
    let changed = false
    const pendingPictures = draft.pendingPictures.map((picture): ChatPictureUpload => {
      const staged = nextPhoneUploads[picture.id]
      if (staged === undefined) return picture
      if (
        picture.status === 'uploading' ||
        (picture.status === 'failed' && !staged.refused && !staged.needsFreshId)
      ) {
        changed = true
        nextPhoneUploads[picture.id] = { ...staged, attempt: staged.attempt + 1 }
        return { ...picture, status: 'uploading', error: null, errorDismissed: false }
      }
      return picture
    })
    const files = draft.files.map((file): ChatFile => {
      const staged = nextPhoneUploads[file.id]
      if (staged === undefined) return file
      if (
        file.status === 'uploading' ||
        (file.status === 'failed' && !file.uploaded && !staged.refused && !staged.needsFreshId)
      ) {
        changed = true
        nextPhoneUploads[file.id] = { ...staged, attempt: staged.attempt + 1 }
        return { ...file, status: 'uploading', error: null, errorDismissed: false }
      }
      if (
        file.status === 'bringing' ||
        (file.status === 'failed' && file.uploaded && !staged.refused && !staged.needsFreshId)
      ) {
        changed = true
        nextPhoneUploads[file.id] = { ...staged, attempt: staged.attempt + 1 }
        return { ...file, status: 'bringing', error: null, errorDismissed: false }
      }
      return file
    })
    if (changed) nextChatDrafts[key] = { ...draft, pendingPictures, files, phoneUploads: nextPhoneUploads }
  }

  const askPrefix = askKey(pairingId, '')
  const nextDrafts: Record<string, Draft> = { ...drafts }
  const nextAskUploads: Record<string, StagedUpload> = { ...askUploads }
  for (const [key, draft] of Object.entries(drafts)) {
    if (!key.startsWith(askPrefix)) continue
    let changed = false
    const resumeItem = (item: AskAttachment): AskAttachment => {
      const staged = nextAskUploads[item.id]
      if (staged === undefined) return item
      if (
        item.status === 'uploading' ||
        (item.status === 'failed' && !staged.refused && !staged.needsFreshId)
      ) {
        changed = true
        nextAskUploads[item.id] = { ...staged, attempt: staged.attempt + 1 }
        return { ...item, status: 'uploading', error: null }
      }
      return item
    }
    const answers = Object.fromEntries(
      Object.entries(draft.answers).map(([qKey, answer]) => [
        qKey,
        answer.attachments.length === 0
          ? answer
          : { ...answer, attachments: answer.attachments.map(resumeItem) },
      ]),
    )
    const attachments = draft.attachments.map(resumeItem)
    if (changed) nextDrafts[key] = { ...draft, answers, attachments }
  }
  return { chatDrafts: nextChatDrafts, drafts: nextDrafts, askUploads: nextAskUploads }
}

const mapAskAttachments = (
  draft: Draft,
  questionKey: string | null,
  change: (items: ReadonlyArray<AskAttachment>) => ReadonlyArray<AskAttachment>,
): Draft => {
  if (questionKey === null) return { ...draft, attachments: change(draft.attachments) }
  const answer = draft.answers[questionKey] ?? emptyAnswer(questionKey)
  return {
    ...draft,
    answers: {
      ...draft.answers,
      [questionKey]: { ...answer, attachments: change(answer.attachments) },
    },
  }
}

const askAttachmentsAt = (draft: Draft, questionKey: string | null): ReadonlyArray<AskAttachment> =>
  questionKey === null ? draft.attachments : (draft.answers[questionKey]?.attachments ?? [])

const newStagedUpload = (picked: {
  readonly path: string
  readonly uri: string
  readonly size: number
  readonly mediaType: string
}): StagedUpload => ({
  path: picked.path,
  uri: picked.uri,
  size: picked.size,
  mediaType: picked.mediaType,
  unsent: true,
  needsFreshId: false,
  refused: false,
  attempt: 0,
})

const progressOf = (sent: number, total: number): number =>
  total > 0 ? Math.min(1, Math.max(0, sent / total)) : 1

/** The page that shows the stop: an ask of a bot is a card in the bot's chat. */
export const shownAt = (owner: OwnerModel, stop: Stop): AppRoute => {
  const { pairingId, askId } = stop
  const botChat = askId === null ? null : (askRowOf(owner, pairingId, askId)?.botChat ?? null)
  return askId !== null && botChat !== null ? askInChat(pairingId, botChat, askId) : stopRoute(stop)
}

const OwnerEvents = UiSchema.TaggedEnum({ FinishedPlace: { top: Schema.NullOr(AppRoute) } })

export const Owner = Native.component({
  name: 'Owner',
  model: OwnerModel,
  message: OwnerMessage,
  events: OwnerEvents,
  shares: {
    value: ({ model }) => model,
    receives: ownerTags,
    collects: {
      schema: SeedVisuals,
      onChange: (shown) => OwnerMessage.ShowedSeeds({ visuals: shown }),
    },
  },
}).make({
  init: ($) => $.set(initialModel).run(LoadPairings.make(), detectPlatform),
  update: {
    SucceededLoadPairings: ($, { pairings, drafts, comments, reviews, boards, afterSettling }) =>
      $.evolve({
        loaded: true,
        afterSettling,
        homes: pairings.map((pairing) => ({ ...newHome(pairing), board: boards.includes(pairing.id) })),
        chatDrafts: restoredDrafts(drafts),
        comments,
        reviews: Object.fromEntries(reviews.map((review) => [planKey(review.plan), review])),
      }),
    FailedLoadPairings: ($, { message }) =>
      $.evolve({ loaded: true, unreadablePairings: `attn could not read this phone’s pairings: ${message}` }),
    PressedAfterSettling: ($, { choice }) =>
      $.evolve({ afterSettling: choice }).run(KeepAfterSettling.make({ choice })),
    FinishedPlace: ($, { next }) =>
      $.emit(OwnerEvents.FinishedPlace({ top: next && shownAt($.model, next) })),
    SucceededSavePairings: ($) => $.model,
    FailedSavePairings: ($, { message }) =>
      $.evolve({ pairingFlow: 'failed', pairingMessage: `Could not save this phone’s pairings: ${message}` }),
    ChangedAppState: ($, { state }) => {
      const foreground = state === 'active'
      return foreground === $.model.foreground
        ? $.model
        : $.evolve({
            foreground,
            pushSync: (sync) => (foreground ? {} : sync),
            homes: (homes) =>
              foreground
                ? homes.map((home) => ({
                    ...home,
                    status: 'connecting' as const,
                    reason: '',
                    revoked: false,
                    listed: false,
                  }))
                : homes,
          }).run(
            ...(foreground && $.model.loaded && $.model.unreadablePairings === ''
              ? [ForgetOldFiles.make({ pairings: $.model.homes.map((home) => home.pairing) })]
              : []),
          )
    },
    ChangedColorScheme: ($, { scheme }) => $.evolve({ dark: scheme === 'dark' }),
    DetectedPlatform: ($, { os }) => $.evolve({ os }),
    Ticked: ($, { now }) => $.evolve({ now }),
    WelcomedByHome: ($, { pairingId, api, homeName, profileName, pushPrefs }) => {
      const renamed = $.model.homes.some(
        (home) =>
          home.pairing.id === pairingId &&
          (home.pairing.homeName !== homeName || home.pairing.profileName !== profileName),
      )
      const homes = updateHome($.model.homes, pairingId, (home) => ({
        ...home,
        api,
        status: 'online',
        reason: '',
        revoked: false,
        pairing: { ...home.pairing, homeName, profileName },
        pushPrefs: pushPrefs ?? defaultPushPrefs,
        draftsRead: false,
      }))
      const home = homes.find((candidate) => candidate.pairing.id === pairingId)
      const unconfirmed = unconfirmedIn($.model.chatDrafts, pairingId)
      const files = askingFiles(homes, $.model.chatDrafts, pairingId)
      const sentDrafts = unconfirmed.reduce(
        (sent, { open, sending }) =>
          withKey(sent, composerKey(open), {
            ...(sent[composerKey(open)] ?? emptyChatDraft),
            sending: { ...sending, unconfirmed: false },
          }),
        files.chatDrafts,
      )
      const resumed = resumePairingUploads(sentDrafts, $.model.drafts, $.model.askUploads, pairingId)
      const discards = flushPendingDiscards($.model.pendingDiscards, pairingId, api)
      return $.evolve({
        homes,
        chatDrafts: () => resumed.chatDrafts,
        drafts: () => resumed.drafts,
        askUploads: () => resumed.askUploads,
        pendingDiscards: () => discards.pendingDiscards,
        forgets: (forgets) => withKey(forgets, pairingId, null),
        lookedUp: (lookedUp) =>
          withoutLookUps(
            lookedUp,
            pairingId,
            (_, entry) =>
              entry.found === 'asking' ||
              entry.found === 'nothing' ||
              (entry.found === 'closed' &&
                entry.agentLogo !== null &&
                $.model.logos[entry.agentLogo] === undefined),
          ),
        words: (words) => wordsToAskAgain(words, pairingId, isRef),
        logosAsked: (asked) => withKey(asked, pairingId, null),
        pushSync: (sync) => withKey(sync, pairingId, null),
        pushPrefsRequests: (requests) => withKey(requests, pairingId, null),
      }).run(
        ...(renamed ? [save(homes)] : []),
        ...(home && $.model.pushToken ? registerWith([home.pairing], $.model.pushToken) : []),
        ...unconfirmed.map(({ open, sending }) => sendWords(open, sending)),
        ...files.asks,
        ...discards.commands,
        ...waitingComments({ ...$.model, homes }, pairingId),
        ...waitingReviews({ ...$.model, homes }, pairingId),
      )
    },
    ReceivedPushPrefs: ($, { pairingId, pushPrefs }) =>
      $.evolve({
        homes: (homes) => updateHome(homes, pairingId, (home) => ({ ...home, pushPrefs })),
      }),
    ReceivedSessions: (
      $,
      {
        pairingId,
        sessions,
        crewBetweenSessions = [],
        forBots = [],
        board = false,
        queueHoldsAsks = false,
        queueOrder = null,
        queueFolds = false,
      },
    ) => {
      const homes = updateHome($.model.homes, pairingId, (home) => ({
        ...home,
        status: 'online',
        reason: '',
        revoked: false,
        sessions,
        crewBetweenSessions,
        forBots,
        board,
        queueHoldsAsks,
        queueOrder: laterOrder(home.queueOrder, queueOrder),
        queueFolds,
        listed: true,
      }))
      const synced = markPushSync($.model.pushSync, pairingId, 'sessions')
      const updatedHome = synced.ready
        ? homes.find((home) => home.pairing.id === pairingId && home.api >= homePushReconcileApi)
        : undefined
      const before = sessionIdsOf($.model.homes.find((home) => home.pairing.id === pairingId))
      const out = lookUpMentions({
        ...$.model,
        homes,
        words: isSameSet(before, new Set([...sessions, ...forBots].map(({ id }) => id)))
          ? $.model.words
          : wordsToAskAgain($.model.words, pairingId, isRef),
        pushSync: synced.sync,
        crewStarts: startsStillBetweenSessions($.model.crewStarts, pairingId, crewBetweenSessions),
      })
      const fetched = askLogos(
        homes,
        out.model.logos,
        out.model.logosAsked,
        pairingId,
        [...sessions, ...forBots].map((session) => (session.bot === null ? session.agentLogo : null)),
      )
      return $.set(
        fetched.logosAsked === out.model.logosAsked
          ? out.model
          : { ...out.model, logosAsked: fetched.logosAsked },
      ).run(
        ...(out.commands ?? []),
        ...fetched.commands,
        ...(updatedHome
          ? [
              reconcilePush(
                updatedHome.pairing.homeId,
                updatedHome.pairing.profileId,
                activePushIds(updatedHome),
              ),
            ]
          : []),
      )
    },
    ReceivedAsks: ($, { pairingId, asks }) => {
      const out = receiveAsks($.model, pairingId, asks)
      const mentions = lookUpMentions(out.model)
      return $.set(mentions.model).run(...(out.commands ?? []), ...(mentions.commands ?? []))
    },
    ReceivedGarden: ($, { pairingId, seeds }) => {
      const out = lookUpMentions(receiveGarden($.model, pairingId, seeds))
      return $.set(out.model).run(...(out.commands ?? []))
    },
    ChangedSeed: ($, { pairingId, seedId }) =>
      $.evolve({
        seedChanges: (changes) => bump(changes, seedKey(pairingId, seedId)),
      }),
    ChangedReview: ($, { plan }) => changedReview($.model, plan),
    WentOffline: ($, { pairingId }) =>
      $.evolve({
        homes: (homes) =>
          updateHome(homes, pairingId, (home) => ({
            ...home,
            status: 'home_offline',
            reason: `${home.pairing.homeName} is offline`,
            revoked: false,
          })),
      }),
    LostHome: ($, { pairingId, reason }) =>
      $.evolve({
        homes: (homes) =>
          updateHome(homes, pairingId, (home) => ({
            ...home,
            status: 'unreachable',
            reason,
            revoked: false,
          })),
      }),
    ClosedByHome: ($, { pairingId, reason, revoked }) =>
      $.evolve({
        homes: (homes) =>
          updateHome(homes, pairingId, (home) => ({ ...home, status: 'closed', reason, revoked })),
        forgets: (forgets) => withKey(forgets, pairingId, null),
        ...(revoked ? { pendingDiscards: (discards) => withKey(discards, pairingId, null) } : {}),
      }),
    PressedScan: ($) => $.evolve({ pairingFlow: 'scanning', pairingMessage: '' }).run(ScanCode.make()),
    ScannedCode: ($, { code }) => $.evolve({ pairingFlow: 'pairing' }).run(PairWithCode.make({ code })),
    CancelledScan: ($) => $.evolve({ pairingFlow: 'idle' }),
    UpdatedTypedCode: ($, { value }) => $.evolve({ typedCode: value }),
    SubmittedTypedCode: ($) =>
      $.model.pairingFlow === 'pairing' || $.model.typedCode.trim() === ''
        ? $.model
        : $.evolve({ pairingFlow: 'pairing', pairingMessage: '' }).run(
            PairWithCode.make({ code: $.model.typedCode.trim() }),
          ),
    SucceededPair: ($, { pairing }) => {
      const homes = [...$.model.homes.filter((home) => home.pairing.id !== pairing.id), newHome(pairing)]
      return $.evolve({
        homes,
        pendingDiscards: (discards) => withKey(discards, pairing.id, null),
        forgets: (forgets) => withKey(forgets, pairing.id, null),
        pushSync: (sync) => withKey(sync, pairing.id, null),
        pairingFlow: 'idle',
        pairingMessage: `Paired with ${pairing.homeName} · ${pairing.profileName}`,
        typedCode: '',
      }).run(save(homes), showRoot(AppRoute.Queue()))
    },
    FailedPair: ($, { message }) => $.evolve({ pairingFlow: 'failed', pairingMessage: message }),
    PressedForget: ($, { pairingId }) => {
      const home = $.model.homes.find((candidate) => candidate.pairing.id === pairingId)
      if (!home || (home.status === 'closed' && home.revoked)) {
        const fields = forgotten($.model, pairingId)
        return $.evolve(fields).run(...forgetCommands($.model, fields, pairingId))
      }
      if ($.model.forgets[pairingId]?.status === 'revoking') return $.model
      return home.status === 'online' && home.api >= homeForgetApi
        ? $.evolve({ forgets: (forgets) => withKey(forgets, pairingId, { status: 'revoking' }) }).run(
            RevokePairing.make({ pairingId }),
          )
        : $.evolve({
            forgets: (forgets) =>
              withKey(forgets, pairingId, { status: 'unrevoked', message: whyUnrevoked(home) }),
          })
    },
    PressedForgetAnyway: ($, { pairingId }) => {
      const fields = forgotten($.model, pairingId)
      return $.evolve(fields).run(...forgetCommands($.model, fields, pairingId))
    },
    PressedKeepPairing: ($, { pairingId }) =>
      $.evolve({ forgets: (forgets) => withKey(forgets, pairingId, null) }),
    SucceededRevokePairing: ($, { pairingId }) => {
      const fields = forgotten($.model, pairingId)
      return $.evolve(fields).run(...forgetCommands($.model, fields, pairingId))
    },
    FailedRevokePairing: ($, { pairingId, message }) => {
      const home = $.model.homes.find((candidate) => candidate.pairing.id === pairingId)
      return home && $.model.forgets[pairingId]
        ? $.evolve({
            forgets: (forgets) =>
              withKey(forgets, pairingId, {
                status: 'unrevoked',
                message: `${home.pairing.homeName} did not revoke this phone: ${message}. ${keepsNotifying(home)}`,
              }),
          })
        : $.model
    },
    PressedMemberBetweenSessions: ($, { pairingId, crewMember }) => {
      const key = crewRowKey(pairingId, crewMember)
      return $.model.crewStarts[key]?.status === 'starting'
        ? $.model
        : $.evolve({ crewStarts: (starts) => ({ ...starts, [key]: { status: 'starting' as const } }) }).run(
            StartCrewMember.make({ key, pairingId, crewMember }),
          )
    },
    SucceededStartCrewMember: ($, { key }) =>
      $.evolve({ crewStarts: (starts) => withKey(starts, key, null) }),
    FailedStartCrewMember: ($, { key, message }) =>
      $.evolve({ crewStarts: (starts) => ({ ...starts, [key]: { status: 'refused' as const, message } }) }),
    PressedChoice: ($, { pairingId, askId, key, label }) => {
      const ask = askRowOf($.model, pairingId, askId)?.ask
      const question = ask?.parts.find((part) => part.question?.key === key)?.question
      if (!ask || !question || answeringOf($.model, askKey(pairingId, askId))?.status === 'sending')
        return $.model
      const picked = withAnswer($.model, askKey(pairingId, askId), key, (answer) =>
        changedByPerson(
          question.kind === 'one'
            ? { ...answer, picked: [label], other: '' }
            : {
                ...answer,
                picked: answer.picked.includes(label)
                  ? answer.picked.filter((value) => value !== label)
                  : [...answer.picked, label],
              },
        ),
      )
      if (!answersInOneTap(ask) || unsentIn($.model, pairingId, ask).length > 0) return picked
      const out = sendDraft(picked, pairingId, askId)
      return $.set(out.model).run(...(out.commands ?? []))
    },
    UpdatedOther: ($, { pairingId, askId, key, value }) => {
      const question = askRowOf($.model, pairingId, askId)?.ask.parts.find(
        (part) => part.question?.key === key,
      )?.question
      return withAnswer($.model, askKey(pairingId, askId), key, (answer) =>
        changedByPerson(
          question?.kind === 'one' && value.trim() !== ''
            ? { ...answer, other: value, picked: [] }
            : { ...answer, other: value },
        ),
      )
    },
    UpdatedText: ($, { pairingId, askId, key, value }) =>
      withAnswer($.model, askKey(pairingId, askId), key, (answer) =>
        changedByPerson({ ...answer, text: value }),
      ),
    TookProposal: ($, { pairingId, askId, key, proposal }) =>
      withAnswer($.model, askKey(pairingId, askId), key, (answer) => takeProposal(answer, proposal)),
    RestoredAnswer: ($, { pairingId, askId, key }) =>
      withAnswer($.model, askKey(pairingId, askId), key, restoreMine),
    ShowedArtifactVersion: ($, { pairingId, askId, artifactId, version }) => {
      const key = askKey(pairingId, askId)
      const draft = draftOf($.model, key)
      if (askRowOf($.model, pairingId, askId)?.ask.reply !== null) return $.model
      return $.evolve({
        drafts: (drafts) => ({
          ...drafts,
          [key]: { ...draft, artifactsSeen: { ...draft.artifactsSeen, [artifactId]: version } },
        }),
      })
    },
    UpdatedAnswerNote: ($, { pairingId, askId, value }) =>
      withDraft($.model, askKey(pairingId, askId), (draft) => ({ ...draft, note: value })),
    PressedAcceptRecommended: ($, { pairingId, askId }) => {
      const ask = askRowOf($.model, pairingId, askId)?.ask
      if (!ask || answeringOf($.model, askKey(pairingId, askId))?.status === 'sending') return $.model
      return withDraft($.model, askKey(pairingId, askId), (draft) => ({
        ...draft,
        answers: {
          ...draft.answers,
          ...Object.fromEntries(recommendedAnswers(ask, draft).map((answer) => [answer.key, answer])),
        },
      }))
    },
    PressedSend: ($, { pairingId, askId }) => {
      const out = sendDraft($.model, pairingId, askId)
      return $.set(out.model).run(...(out.commands ?? []))
    },
    SucceededSendAnswer: ($, { pairingId, askId, submittedIds }) => {
      const out = cleanAskDraft($.model, pairingId, askId, new Set(submittedIds))
      return $.set(out.model).run(...(out.commands ?? []))
    },
    FailedSendAnswer: ($, { pairingId, askId, message }) => {
      const key = askKey(pairingId, askId)
      const row = askRowOf($.model, pairingId, askId)
      if (!row) return withFailure($.model, key, `Not sent: ${message}`)
      const marked = markExpiredAskAttachments(row.ask, draftOf($.model, key), $.model.askUploads, message)
      return {
        ...withFailure($.model, key, `Not sent: ${message}`),
        drafts: { ...$.model.drafts, [key]: marked.draft },
        askUploads: marked.uploads,
      }
    },
    PressedDismiss: ($, { pairingId, askId }) => {
      const out = dismissAsk($.model, pairingId, askId)
      return $.set(out.model).run(...(out.commands ?? []))
    },
    SucceededDismissAsk: ($, { pairingId, askId }) => {
      const out = cleanAskDraft($.model, pairingId, askId, new Set())
      return $.set(out.model).run(...(out.commands ?? []))
    },
    FailedDismissAsk: ($, { pairingId, askId, message }) =>
      withFailure($.model, askKey(pairingId, askId), `Not dismissed: ${message}`),
    PressedSettle: ($, open) => {
      const key = composerKey(open)
      return $.model.settling[key]?.status === 'sending'
        ? $.model
        : $.evolve({ settling: (settling) => ({ ...settling, [key]: { status: 'sending' } }) }).run(
            SettleTurn.make({ pairingId: open.pairingId, sessionId: open.sessionId }),
          )
    },
    SucceededSettle: ($, open) =>
      $.evolve({ settling: (settling) => withKey(settling, composerKey(open), null) }),
    FailedSettle: ($, { message, ...open }) =>
      $.evolve({
        settling: (settling) => ({
          ...settling,
          [composerKey(open)]: { status: 'failed', message: `Not settled: ${message}` },
        }),
      }),
    PressedAgentChain: ($, open) => $.evolve({ agentSheet: { shows: 'chain', ...open } }).run(hideKeyboard),
    PressedCloseAgent: ($, open) =>
      $.evolve({
        agentSheet: { shows: 'close', ...open },
        ending: (ending) => withKey(ending, composerKey(open), null),
      }),
    PressedConfirmCloseAgent: ($, open) =>
      $.model.ending[composerKey(open)]?.status === 'sending'
        ? $.model
        : $.evolve({
            ending: (ending) => ({ ...ending, [composerKey(open)]: { status: 'sending' } }),
          }).run(EndAgent.make({ pairingId: open.pairingId, sessionId: open.sessionId, how: 'close' })),
    PressedResumeAgent: ($, open) =>
      $.model.ending[composerKey(open)]?.status === 'sending'
        ? $.model
        : $.evolve({
            ending: (ending) => ({ ...ending, [composerKey(open)]: { status: 'sending' } }),
          }).run(EndAgent.make({ pairingId: open.pairingId, sessionId: open.sessionId, how: 'reopen' })),
    SucceededEndAgent: ($, open) => {
      const sheet = $.model.agentSheet
      const isHere =
        sheet !== null &&
        sheet.shows !== 'fold' &&
        sheet.pairingId === open.pairingId &&
        sheet.sessionId === open.sessionId
      return $.evolve({
        ending: (ending) => withKey(ending, composerKey(open), null),
        agentSheet: isHere ? null : sheet,
      })
    },
    FailedEndAgent: ($, { message, ...open }) =>
      $.evolve({
        ending: (ending) => ({ ...ending, [composerKey(open)]: { status: 'failed', message } }),
      }),
    PressedRun: ($, { key }) =>
      $.evolve({
        openRuns: (open) => (open.includes(key) ? open.filter((each) => each !== key) : [...open, key]),
      }),
    PressedChooseFold: ($) => $.evolve({ agentSheet: { shows: 'fold' } }),
    PressedFold: ($, { pairingId, fold }) =>
      $.model.folding[pairingId]?.status === 'sending'
        ? $.model
        : $.evolve({
            agentSheet: null,
            folding: (folding) => ({ ...folding, [pairingId]: { status: 'sending' } }),
          }).run(FoldQueue.make({ pairingId, fold })),
    SucceededFold: ($, { pairingId }) =>
      $.evolve({ folding: (folding) => withKey(folding, pairingId, null) }),
    FailedFold: ($, { pairingId, message }) =>
      $.evolve({ folding: (folding) => ({ ...folding, [pairingId]: { status: 'failed', message } }) }),
    ClosedAgentSheet: ($) => $.evolve({ agentSheet: null }),
    MissedSession: ($, { pairingId, sessionId }) => {
      const key = mentionKey(pairingId, sessionId)
      return $.model.lookedUp[key] === undefined
        ? $.evolve({ lookedUp: (lookedUp) => ({ ...lookedUp, [key]: { found: 'asking' } }) }).run(
            LookUp.make({ pairingId, kind: 'sessions', ids: [sessionId] }),
          )
        : $.model
    },
    OpenedAttachSheet: ($, { target }) => {
      const home = $.model.homes.find((candidate) => candidate.pairing.id === target.pairingId)
      if (!home || home.api < homeAttachmentsApi) return $.model
      if (target.kind === 'chat') {
        const open = { pairingId: target.pairingId, sessionId: target.sessionId }
        const { chatDrafts } = changedDraft($.model, open, (draft) => ({ ...draft, refused: null }))
        return $.evolve({ attachSheet: target, chatDrafts }).run(hideKeyboard)
      }
      const key = askKey(target.pairingId, target.askId)
      return $.evolve({
        attachSheet: target,
        askAttachNotes: (notes) => withKey(notes, key, null),
      }).run(hideKeyboard)
    },
    ClosedAttachSheet: ($) => $.evolve({ attachSheet: null }),
    ChosenAttachSource: ($, { source }) => {
      const target = $.model.attachSheet
      if (target === null) return $.model
      return $.evolve({ attachSheet: null }).run(PickAttachments.make({ target, source }))
    },
    FailedPickAttachments: ($, { target, message }) => {
      if (target.kind === 'chat') {
        const open = { pairingId: target.pairingId, sessionId: target.sessionId }
        const { chatDrafts } = changedDraft($.model, open, (draft) => ({
          ...draft,
          refused: { kind: 'attach' as const, message },
        }))
        return $.evolve({ chatDrafts })
      }
      const key = askKey(target.pairingId, target.askId)
      return $.evolve({ askAttachNotes: (notes) => ({ ...notes, [key]: message }) })
    },
    PickedAttachments: ($, { target, source, files }) => {
      const home = $.model.homes.find((candidate) => candidate.pairing.id === target.pairingId)
      const valid =
        home !== undefined &&
        home.api >= homeAttachmentsApi &&
        (target.kind === 'chat' || askRowOf($.model, target.pairingId, target.askId)?.ask.reply === null)
      if (!valid) return $.set($.model).run(...files.map((file) => removeUploadCommand(file.path)))
      if (files.length === 0) {
        if (source !== 'paste') return $.model
        const emptyNote = 'No image on the clipboard.'
        if (target.kind === 'chat') {
          const open = { pairingId: target.pairingId, sessionId: target.sessionId }
          const { chatDrafts } = changedDraft($.model, open, (draft) => ({
            ...draft,
            refused: { kind: 'clipboard' as const, message: emptyNote },
          }))
          return $.evolve({ chatDrafts })
        }
        const key = askKey(target.pairingId, target.askId)
        return $.evolve({ askAttachNotes: (notes) => ({ ...notes, [key]: emptyNote }) })
      }
      if (target.kind === 'chat') {
        const open = { pairingId: target.pairingId, sessionId: target.sessionId }
        const { chatDrafts, commands } = changedDraft($.model, open, (draft) => {
          const pendingPictures = [...draft.pendingPictures]
          const { editPending, mainPending } = splitPendingPictures(draft)
          const editing = draft.look?.edits != null
          const activeOrder = orderedPictures(
            editing ? draft.look!.edits!.words.pictures : draft.pictures,
            editing ? editPending : mainPending,
            editing ? draft.editPictureOrder : draft.pictureOrder,
          ).map((slot) => (slot.kind === 'ready' ? slot.picture.id : slot.pending.id))
          let addedImage = false
          const nextFiles = [...draft.files]
          const phoneUploads: Record<string, StagedUpload> = { ...draft.phoneUploads }
          for (const picked of files) {
            const id = crypto.randomUUID().toLowerCase()
            phoneUploads[id] = newStagedUpload(picked)
            if (picked.isImage) {
              addedImage = true
              activeOrder.push(id)
              pendingPictures.push({
                id,
                name: picked.name,
                size: picked.size,
                mediaType: picked.mediaType,
                localUri: picked.uri,
                width: picked.width ?? null,
                height: picked.height ?? null,
                status: 'uploading',
                progress: 0,
                error: null,
              })
            } else {
              nextFiles.push({
                id,
                name: picked.name,
                size: picked.size,
                mediaType: picked.mediaType,
                localUri: picked.uri,
                status: 'uploading',
                progress: 0,
                path: null,
                uploaded: false,
                error: null,
              })
            }
          }
          return {
            ...draft,
            refused: null,
            pendingPictures,
            ...(addedImage
              ? editing
                ? { editPictureOrder: activeOrder }
                : { pictureOrder: activeOrder }
              : {}),
            files: nextFiles,
            phoneUploads,
          }
        })
        return $.evolve({ chatDrafts }).run(...commands)
      }
      const key = askKey(target.pairingId, target.askId)
      const questionKey = target.kind === 'askQuestion' ? target.questionKey : null
      const addedUploads: Record<string, StagedUpload> = {}
      const addedItems: Array<AskAttachment> = files.map((picked) => {
        const id = crypto.randomUUID().toLowerCase()
        addedUploads[id] = newStagedUpload(picked)
        return {
          id,
          name: picked.name,
          size: picked.size,
          mediaType: picked.mediaType,
          isImage: picked.isImage,
          localUri: picked.uri,
          status: 'uploading',
          progress: 0,
          error: null,
        }
      })
      const next = withDraft($.model, key, (draft) =>
        mapAskAttachments(draft, questionKey, (items) => [...items, ...addedItems]),
      )
      return $.set({
        ...next,
        askUploads: { ...next.askUploads, ...addedUploads },
        askAttachNotes: withKey(next.askAttachNotes, key, null),
      })
    },
    ProgressedUpload: ($, { target, attachmentId, sent, total }) => {
      const progress = progressOf(sent, total)
      if (target.kind === 'chat') {
        const open = { pairingId: target.pairingId, sessionId: target.sessionId }
        const draft = $.model.chatDrafts[composerKey(open)]
        if (!draft) return $.model
        const hasPending = draft.pendingPictures.some(
          (pic) => pic.id === attachmentId && pic.status === 'uploading',
        )
        const hasFile = draft.files.some((file) => file.id === attachmentId && file.status === 'uploading')
        if (!hasPending && !hasFile) return $.model
        const { chatDrafts } = changedDraft($.model, open, (current) => ({
          ...current,
          pendingPictures: hasPending
            ? current.pendingPictures.map((pic) =>
                pic.id === attachmentId && pic.status === 'uploading' ? { ...pic, progress } : pic,
              )
            : current.pendingPictures,
          files: hasFile
            ? current.files.map((file) =>
                file.id === attachmentId && file.status === 'uploading' ? { ...file, progress } : file,
              )
            : current.files,
        }))
        return $.evolve({ chatDrafts })
      }
      const key = askKey(target.pairingId, target.askId)
      const draft = $.model.drafts[key]
      if (!draft) return $.model
      const questionKey = target.kind === 'askQuestion' ? target.questionKey : null
      if (
        !askAttachmentsAt(draft, questionKey).some(
          (item) => item.id === attachmentId && item.status === 'uploading',
        )
      )
        return $.model
      return $.evolve({
        drafts: (drafts) => ({
          ...drafts,
          [key]: mapAskAttachments(draft, questionKey, (items) =>
            items.map((item) =>
              item.id === attachmentId && item.status === 'uploading' ? { ...item, progress } : item,
            ),
          ),
        }),
      })
    },
    SucceededUpload: ($, { target, attachmentId, bytes, mediaType, width, height }) => {
      if (target.kind === 'chat') {
        const open = { pairingId: target.pairingId, sessionId: target.sessionId }
        const draft = $.model.chatDrafts[composerKey(open)]
        const pending = draft?.pendingPictures.find(
          (pic) => pic.id === attachmentId && pic.status === 'uploading',
        )
        if (pending !== undefined) {
          const ready = {
            id: attachmentId,
            width: width ?? pending.width ?? 1,
            height: height ?? pending.height ?? 1,
          }
          const { chatDrafts, commands } = changedDraft(
            $.model,
            open,
            (current) => {
              const staged = current.phoneUploads[attachmentId]
              const phoneUploads =
                staged === undefined
                  ? current.phoneUploads
                  : { ...current.phoneUploads, [attachmentId]: { ...staged, size: bytes, mediaType } }
              const nextPending = current.pendingPictures.filter((pic) => pic.id !== attachmentId)
              const inEdits = current.look?.edits != null && current.editPictureOrder.includes(attachmentId)
              const { editPending, mainPending } = splitPendingPictures({
                pendingPictures: nextPending,
                editPictureOrder: current.editPictureOrder,
              })
              if (inEdits) {
                const nextPictures = readyPicturesInOrder(
                  [...current.look!.edits!.words.pictures, ready],
                  editPending,
                  current.editPictureOrder,
                )
                return {
                  ...withVersion(current, (words) => ({
                    ...words,
                    pictures: nextPictures,
                  })),
                  pendingPictures: nextPending,
                  editPictureOrder: pictureOrderFor(nextPictures, editPending, current.editPictureOrder),
                  phoneUploads,
                }
              }
              const nextPictures = readyPicturesInOrder(
                [...current.pictures, ready],
                mainPending,
                current.pictureOrder,
              )
              return {
                ...current,
                pictures: nextPictures,
                pendingPictures: nextPending,
                pictureOrder: pictureOrderFor(nextPictures, mainPending, current.pictureOrder),
                phoneUploads,
              }
            },
            'now',
          )
          return $.evolve({ chatDrafts }).run(...commands)
        }
        const file = draft?.files.find((item) => item.id === attachmentId && item.status === 'uploading')
        if (file !== undefined) {
          const { chatDrafts } = changedDraft($.model, open, (current) => {
            const staged = current.phoneUploads[attachmentId]
            const phoneUploads =
              staged === undefined
                ? current.phoneUploads
                : { ...current.phoneUploads, [attachmentId]: { ...staged, size: bytes, mediaType } }
            return {
              ...current,
              phoneUploads,
              files: current.files.map((item) =>
                item.id === attachmentId
                  ? { ...item, status: 'bringing', uploaded: true, progress: 1, error: null }
                  : item,
              ),
            }
          })
          return $.evolve({ chatDrafts })
        }
        const queued = queueDiscards($.model, target.pairingId, [attachmentId])
        return $.evolve({ pendingDiscards: queued.pendingDiscards }).run(...queued.commands)
      }
      const key = askKey(target.pairingId, target.askId)
      const draft = $.model.drafts[key]
      const questionKey = target.kind === 'askQuestion' ? target.questionKey : null
      const found =
        draft !== undefined &&
        askAttachmentsAt(draft, questionKey).some(
          (item) => item.id === attachmentId && item.status === 'uploading',
        )
      if (!found) {
        const queued = queueDiscards($.model, target.pairingId, [attachmentId])
        return $.evolve({ pendingDiscards: queued.pendingDiscards }).run(...queued.commands)
      }
      const staged = $.model.askUploads[attachmentId]
      return $.evolve({
        drafts: (drafts) => ({
          ...drafts,
          [key]: mapAskAttachments(draft, questionKey, (items) =>
            items.map((item) =>
              item.id === attachmentId
                ? { ...item, size: bytes, mediaType, status: 'ready', progress: 1, error: null }
                : item,
            ),
          ),
        }),
        ...(staged === undefined
          ? {}
          : {
              askUploads: (uploads) => ({
                ...uploads,
                [attachmentId]: { ...staged, size: bytes, mediaType },
              }),
            }),
      })
    },
    FailedUpload: ($, { target, attachmentId, message, refused }) => {
      const discarded = isDiscardedError(message)
      if (target.kind === 'chat') {
        const open = { pairingId: target.pairingId, sessionId: target.sessionId }
        const draft = $.model.chatDrafts[composerKey(open)]
        if (!draft) return $.model
        const hasPending = draft.pendingPictures.some(
          (pic) => pic.id === attachmentId && pic.status === 'uploading',
        )
        const hasFile = draft.files.some((file) => file.id === attachmentId && file.status === 'uploading')
        if (!hasPending && !hasFile) return $.model
        const { chatDrafts } = changedDraft($.model, open, (current) => {
          const staged = current.phoneUploads[attachmentId]
          const phoneUploads =
            staged === undefined
              ? current.phoneUploads
              : {
                  ...current.phoneUploads,
                  [attachmentId]: {
                    ...staged,
                    refused: refused || discarded,
                    needsFreshId: staged.needsFreshId || discarded,
                  },
                }
          return {
            ...current,
            phoneUploads,
            pendingPictures: hasPending
              ? current.pendingPictures.map((pic) =>
                  pic.id === attachmentId
                    ? { ...pic, status: 'failed', error: message, errorDismissed: false }
                    : pic,
                )
              : current.pendingPictures,
            files: hasFile
              ? current.files.map((file) =>
                  file.id === attachmentId
                    ? { ...file, status: 'failed', error: message, errorDismissed: false }
                    : file,
                )
              : current.files,
          }
        })
        return $.evolve({ chatDrafts })
      }
      const key = askKey(target.pairingId, target.askId)
      const draft = $.model.drafts[key]
      if (!draft) return $.model
      const questionKey = target.kind === 'askQuestion' ? target.questionKey : null
      if (
        !askAttachmentsAt(draft, questionKey).some(
          (item) => item.id === attachmentId && item.status === 'uploading',
        )
      )
        return $.model
      const staged = $.model.askUploads[attachmentId]
      return $.evolve({
        drafts: (drafts) => ({
          ...drafts,
          [key]: mapAskAttachments(draft, questionKey, (items) =>
            items.map((item) =>
              item.id === attachmentId ? { ...item, status: 'failed', error: message } : item,
            ),
          ),
        }),
        ...(staged === undefined
          ? {}
          : {
              askUploads: (uploads) => ({
                ...uploads,
                [attachmentId]: {
                  ...staged,
                  refused: refused || discarded,
                  needsFreshId: staged.needsFreshId || discarded,
                },
              }),
            }),
      })
    },
    SucceededBringChatFile: ($, { pairingId, sessionId, attachmentId, path }) => {
      const open = { pairingId, sessionId }
      const before = $.model.chatDrafts[composerKey(open)]
      const file = before?.files.find((item) => item.id === attachmentId && item.status === 'bringing')
      if (file === undefined) return $.model
      const staged = before?.phoneUploads[attachmentId]
      const { chatDrafts, commands } = changedDraft(
        $.model,
        open,
        (current) => {
          const phoneUploads = withKey(current.phoneUploads, attachmentId, null)
          if (current.look?.edits) {
            return {
              ...withVersion(current, (words) => withBroughtFile(words, path)),
              files: current.files.filter((item) => item.id !== attachmentId),
              phoneUploads,
            }
          }
          return {
            ...current,
            phoneUploads,
            files: current.files.map((item) =>
              item.id === attachmentId
                ? { ...item, status: 'ready', path, progress: 1, uploaded: true, error: null }
                : item,
            ),
          }
        },
        'now',
      )
      return $.evolve({ chatDrafts }).run(
        ...commands,
        ...(staged === undefined ? [] : [removeUploadCommand(staged.path)]),
      )
    },
    FailedBringChatFile: ($, { pairingId, sessionId, attachmentId, message, refused }) => {
      const open = { pairingId, sessionId }
      const before = $.model.chatDrafts[composerKey(open)]
      if (!before?.files.some((item) => item.id === attachmentId && item.status === 'bringing'))
        return $.model
      const discarded = isDiscardedError(message)
      const { chatDrafts } = changedDraft($.model, open, (current) => {
        const staged = current.phoneUploads[attachmentId]
        const phoneUploads =
          staged === undefined
            ? current.phoneUploads
            : {
                ...current.phoneUploads,
                [attachmentId]: {
                  ...staged,
                  refused: refused || discarded,
                  needsFreshId: staged.needsFreshId || discarded,
                },
              }
        return {
          ...current,
          phoneUploads,
          files: current.files.map((item) =>
            item.id === attachmentId
              ? {
                  ...item,
                  status: 'failed',
                  uploaded: discarded ? false : item.uploaded,
                  error: message,
                  errorDismissed: false,
                }
              : item,
          ),
        }
      })
      return $.evolve({ chatDrafts })
    },
    RemovedPendingChatPicture: ($, { id, ...open }) => {
      const before = $.model.chatDrafts[composerKey(open)]
      if (!before?.pendingPictures.some((pic) => pic.id === id)) return $.model
      const staged = before.phoneUploads[id]
      const { chatDrafts, commands } = changedDraft($.model, open, (draft) => {
        const phoneUploads = withKey(draft.phoneUploads, id, null)
        const { editPending, mainPending } = splitPendingPictures(draft)
        const inEdits = draft.look?.edits != null && draft.editPictureOrder.includes(id)
        if (inEdits) {
          const removed = withoutDraftPicture(
            draft.look!.edits!.words,
            editPending,
            draft.editPictureOrder,
            id,
          )
          return {
            ...withVersion(draft, () => removed.words),
            pendingPictures: draft.pendingPictures.filter((pic) => pic.id !== id),
            editPictureOrder: removed.pictureOrder,
            phoneUploads,
          }
        }
        const removed = withoutDraftPicture(draft, mainPending, draft.pictureOrder, id)
        return {
          ...draft,
          ...removed.words,
          pendingPictures: draft.pendingPictures.filter((pic) => pic.id !== id),
          pictureOrder: removed.pictureOrder,
          phoneUploads,
          ...(removed.words.text !== draft.text ? { returned: 0, putAhead: null } : {}),
        }
      })
      const queued = queueDiscards($.model, open.pairingId, staged?.unsent ? [id] : [])
      return $.evolve({ chatDrafts, pendingDiscards: queued.pendingDiscards }).run(
        ...commands,
        ...(staged === undefined ? [] : [removeUploadCommand(staged.path)]),
        ...queued.commands,
      )
    },
    RetriedChatPicture: ($, { id, ...open }) => {
      const before = $.model.chatDrafts[composerKey(open)]
      const pic = before?.pendingPictures.find((item) => item.id === id && item.status === 'failed')
      const staged = before?.phoneUploads[id]
      if (!pic || !staged) return $.model
      const nextId = staged.needsFreshId ? crypto.randomUUID().toLowerCase() : id
      const nextStaged: StagedUpload = {
        ...staged,
        needsFreshId: false,
        refused: false,
        attempt: staged.needsFreshId ? 0 : staged.attempt + 1,
      }
      const { chatDrafts } = changedDraft($.model, open, (draft) => ({
        ...draft,
        refused: null,
        pendingPictures: draft.pendingPictures.map((item) =>
          item.id === id
            ? { ...item, id: nextId, status: 'uploading', progress: 0, error: null, errorDismissed: false }
            : item,
        ),
        pictureOrder: draft.pictureOrder.map((entry) => (entry === id ? nextId : entry)),
        editPictureOrder: draft.editPictureOrder.map((entry) => (entry === id ? nextId : entry)),
        phoneUploads: { ...withKey(draft.phoneUploads, id, null), [nextId]: nextStaged },
      }))
      return $.evolve({ chatDrafts })
    },
    RemovedChatFile: ($, { id, ...open }) => {
      const before = $.model.chatDrafts[composerKey(open)]
      const file = before?.files.find((item) => item.id === id)
      const staged = before?.phoneUploads[id]
      if (!file) return $.model
      const path = file.path
      const { chatDrafts, commands } = changedDraft(
        $.model,
        open,
        (draft) => {
          const nextFiles = draft.files.filter((item) => item.id !== id)
          const phoneUploads = withKey(draft.phoneUploads, id, null)
          const stripped =
            path === null ? { text: draft.text, pictures: draft.pictures } : withoutBroughtFile(draft, path)
          return {
            ...draft,
            text: stripped.text,
            files: nextFiles,
            phoneUploads,
          }
        },
        file.status === 'ready' ? 'now' : 'edited',
      )
      const queued = queueDiscards($.model, open.pairingId, staged?.unsent ? [id] : [])
      return $.evolve({ chatDrafts, pendingDiscards: queued.pendingDiscards }).run(
        ...commands,
        ...(staged === undefined ? [] : [removeUploadCommand(staged.path)]),
        ...queued.commands,
      )
    },
    RetriedChatFile: ($, { id, ...open }) => {
      const before = $.model.chatDrafts[composerKey(open)]
      const file = before?.files.find((item) => item.id === id && item.status === 'failed')
      const staged = before?.phoneUploads[id]
      if (!file || !staged) return $.model
      const reupload = !file.uploaded || staged.needsFreshId
      const nextId = staged.needsFreshId ? crypto.randomUUID().toLowerCase() : id
      const nextStaged: StagedUpload = {
        ...staged,
        needsFreshId: false,
        refused: false,
        attempt: staged.needsFreshId ? 0 : staged.attempt + 1,
      }
      const { chatDrafts } = changedDraft($.model, open, (draft) => ({
        ...draft,
        refused: null,
        files: draft.files.map((item) =>
          item.id === id
            ? {
                ...item,
                id: nextId,
                status: reupload ? 'uploading' : 'bringing',
                uploaded: reupload ? false : item.uploaded,
                progress: reupload ? 0 : 1,
                error: null,
                errorDismissed: false,
              }
            : item,
        ),
        phoneUploads: { ...withKey(draft.phoneUploads, id, null), [nextId]: nextStaged },
      }))
      return $.evolve({ chatDrafts })
    },
    RemovedAskAttachment: ($, { pairingId, askId, questionKey, id }) => {
      const key = askKey(pairingId, askId)
      const draft = $.model.drafts[key]
      if (!draft || !askAttachmentsAt(draft, questionKey).some((item) => item.id === id)) return $.model
      const staged = $.model.askUploads[id]
      const next = withDraft($.model, key, (current) =>
        mapAskAttachments(current, questionKey, (items) => items.filter((item) => item.id !== id)),
      )
      const queued = queueDiscards(next, pairingId, staged?.unsent ? [id] : [])
      return $.set({
        ...next,
        askUploads: withKey(next.askUploads, id, null),
        pendingDiscards: queued.pendingDiscards,
      }).run(...(staged === undefined ? [] : [removeUploadCommand(staged.path)]), ...queued.commands)
    },
    AnsweredDiscardAttachment: ($, { pairingId, attachmentId, attempt, outcome }) => {
      const forPairing = $.model.pendingDiscards[pairingId]
      const current = forPairing?.[attachmentId]
      if (current === undefined || current.attempt !== attempt) return $.model
      if (outcome === 'lost') {
        return $.evolve({
          pendingDiscards: (all) => ({
            ...all,
            [pairingId]: { ...forPairing, [attachmentId]: { ...current, sending: false } },
          }),
        })
      }
      const remaining = withKey(forPairing, attachmentId, null)
      return $.evolve({
        pendingDiscards: (all) =>
          withKey(all, pairingId, Object.keys(remaining).length === 0 ? null : remaining),
      })
    },
    RetriedAskAttachment: ($, { pairingId, askId, questionKey, id }) => {
      const key = askKey(pairingId, askId)
      const draft = $.model.drafts[key]
      const item = draft
        ? askAttachmentsAt(draft, questionKey).find((entry) => entry.id === id && entry.status === 'failed')
        : undefined
      const staged = $.model.askUploads[id]
      if (!draft || !item || !staged) return $.model
      const nextId = staged.needsFreshId ? crypto.randomUUID().toLowerCase() : id
      const nextStaged: StagedUpload = {
        ...staged,
        needsFreshId: false,
        refused: false,
        attempt: staged.needsFreshId ? 0 : staged.attempt + 1,
      }
      const next = withDraft($.model, key, (current) =>
        mapAskAttachments(current, questionKey, (items) =>
          items.map((entry) =>
            entry.id === id ? { ...entry, id: nextId, status: 'uploading', progress: 0, error: null } : entry,
          ),
        ),
      )
      return $.set({
        ...next,
        askUploads: { ...withKey(next.askUploads, id, null), [nextId]: nextStaged },
        askAttachNotes: withKey(next.askAttachNotes, key, null),
      })
    },
    SucceededLoadImage: ($, { key, url, still }) =>
      $.model.images[key]
        ? $.evolve({
            images: (images) => ({
              ...images,
              [key]: { status: 'loaded' as const, url, still, width: 0, height: 0 },
            }),
          })
        : $.model,
    FailedLoadImage: ($, { key, message, retry }) =>
      $.model.images[key]
        ? $.evolve({
            images: (images) => ({ ...images, [key]: { status: 'failed' as const, message, retry } }),
          })
        : $.model,
    LoadedImageView: ($, { key, width, height }) => {
      const shown = $.model.images[key]
      return shown?.status === 'loaded' && (shown.width !== width || shown.height !== height)
        ? $.evolve({ images: (images) => ({ ...images, [key]: { ...shown, width, height } }) })
        : $.model
    },
    RenderedDiagram: ($, { code, svg, width, height }) =>
      $.model.diagrams[code]
        ? $.evolve({
            diagrams: (diagrams) => ({
              ...diagrams,
              [code]: { status: 'rendered' as const, svg, width, height },
            }),
          })
        : $.model,
    FailedDiagram: ($, { code, message }) =>
      $.model.diagrams[code]
        ? $.evolve({
            diagrams: (diagrams) => ({ ...diagrams, [code]: { status: 'failed' as const, message } }),
          })
        : $.model,
    PressedLink: ($, { url }) =>
      mentionOf(url) === null ? $.set($.model).run(Linking.Open.make({ url }).pipe(Command.asNoop)) : $.model,
    UpdatedSeedNote: ($, { pairingId, seedId, value }) =>
      withNote($.model, seedKey(pairingId, seedId), (note) => ({ ...note, text: value, error: '' })),
    DraftedSurface: ($, { pairingId, surfaceId, change, answers }) => {
      const changed = new Set(draftedIds(change))
      return $.evolve({
        surfaces: withSurface($.model, surfaceKey(pairingId, surfaceId), ({ draft, runs, unsent }) => ({
          draft: drafted(draft, change),
          runs: entriesWhere(
            runs,
            (id, run) => run.status === 'busy' || (run.status === 'failed' && !changed.has(id)),
          ),
          unsent:
            answers === null
              ? unsent
              : { ...unsent, ...Object.fromEntries([...changed].map((id) => [id, answers])) },
        })),
      })
    },
    RanSurfaceAction: ($, { pairingId, surfaceId, nodeId, action, args, takes, undo, move, gives }) => {
      const key = surfaceKey(pairingId, surfaceId)
      if ($.model.surfaces[key]?.runs[nodeId]?.status === 'busy') return $.model
      const run = $.model.surfaceRuns + 1
      return $.evolve({
        surfaceRuns: run,
        surfaces: withSurface($.model, key, ({ draft, runs, unsent }) => ({
          draft: drafted(draft, takes),
          runs: {
            ...runs,
            [nodeId]: {
              status: 'busy',
              run,
              takes,
              undo,
              move,
              gives,
              sending: entriesWhere(unsent, (_, { within }) => within === gives),
            },
          },
          unsent: entriesWhere(unsent, (_, { within }) => within !== gives),
        })),
      }).run(RunSurfaceAction.make({ pairingId, surfaceId, nodeId, run, action, args }))
    },
    SettledSurfaceAction: ($, { pairingId, surfaceId, nodeId, run, failure }) =>
      $.evolve({
        surfaces: withSurface($.model, surfaceKey(pairingId, surfaceId), (work) =>
          settledSurface(work, nodeId, run, failure),
        ),
      }),
    LostSurfaceNodes: ($, { pairingId, surfaceId, ids }) => {
      const key = surfaceKey(pairingId, surfaceId)
      if (ids === null) return $.evolve({ surfaces: withKey($.model.surfaces, key, null) })
      const lost = new Set(ids)
      return $.evolve({
        surfaces: withSurface($.model, key, ({ draft, runs, unsent }) => ({
          draft: draftWithout(draft, lost),
          runs: entriesWhere(runs, (id) => !lost.has(id)),
          unsent,
        })),
      })
    },
    PressedAddNote: ($, { pairingId, seedId }) => {
      const key = seedKey(pairingId, seedId)
      const note = $.model.seedNotes[key] ?? emptyNote
      if (note.sending || note.text.trim() === '') return $.model
      return $.set(withNote($.model, key, () => ({ ...note, sending: true, error: '' }))).run(
        AddNote.make({ key, pairingId, seedId, body: note.text.trim() }),
      )
    },
    SucceededAddNote: ($, { key, text }) => {
      const noted = withNote($.model, key, (note) =>
        note.text.trim() === text ? emptyNote : { ...note, sending: false },
      )
      return { ...noted, seedChanges: bump(noted.seedChanges, key) }
    },
    FailedAddNote: ($, { key, message }) =>
      withNote($.model, key, (note) => ({ ...note, sending: false, error: `Not added: ${message}` })),
    NamedBoard: ($, renamed) =>
      $.evolve(boardError($.model, renamed.pairingId, '')).run(RenameBoard.make(renamed)),
    PressedDeleteBoard: ($, deleted) =>
      $.evolve(boardError($.model, deleted.pairingId, '')).run(DeleteBoard.make(deleted)),
    EndedBoardChange: ($, { pairingId, error }) =>
      error === '' ? $.model : $.evolve(boardError($.model, pairingId, error)),
    ChoseNotebook: ($, { pairingId }) => $.evolve({ notebookOf: pairingId }),
    ChangedComment: ($, { file, value }) =>
      withComment($.model, file, (draft) => ({ ...draft, text: value })),
    ChosePassage: ($, { file, passage }) => withComment($.model, file, (draft) => ({ ...draft, passage })),
    SubmittedComment: ($, { file, id }) => {
      const out = submittedComment($.model, file, id)
      return $.set(out.model).run(...out.commands)
    },
    AnsweredComment: ($, answer) => {
      const out = answeredComment($.model, answer)
      return $.set(out.model).run(...out.commands)
    },
    ListedSessionFiles: ($, { listing, ...session }) =>
      $.evolve({
        sessionFiles: (listings) => {
          const key = composerKey(session)
          const before = listings[key]
          return {
            ...listings,
            [key]: listing.error !== '' && before ? { ...before, error: listing.error } : listing,
          }
        },
      }),
    StoredComment: ($, { id, isStored }) =>
      $.evolve({
        unstoredComments: (ids) => [...ids.filter((other) => other !== id), ...(isStored ? [] : [id])],
      }),
    PressedRetryComment: ($, { id }) => {
      const out = retriedComment($.model, id)
      return $.set(out.model).run(...out.commands)
    },
    PressedDiscardComment: ($, { id }) => {
      const out = discardedComment($.model, id)
      return $.set(out.model).run(...out.commands)
    },
    EditedMark: ($, { plan, edit }) => {
      const out = editedMark($.model, plan, edit)
      return $.set(out.model).run(...out.commands)
    },
    PressedKeepMark: ($, { plan, id }) => {
      const out = keptMark($.model, plan, id)
      return $.set(out.model).run(...out.commands)
    },
    PressedDeleteMark: ($, { plan, id }) => {
      const out = deletedMark($.model, plan, id)
      return $.set(out.model).run(...out.commands)
    },
    PressedSendReview: ($, { plan, id, text, settles }) => {
      const out = sentReview($.model, plan, { id, text, settles })
      return $.set(out.model).run(...out.commands)
    },
    AnsweredReview: ($, answer) => {
      const out = answeredReview($.model, answer)
      return $.set(out.model).run(...out.commands)
    },
    StoredReview: ($, { plan, isStored }) =>
      $.evolve({
        unstoredReviews: (keys) => [
          ...keys.filter((key) => key !== planKey(plan)),
          ...(isStored ? [] : [planKey(plan)]),
        ],
      }),
    ShowedSeeds: ($, { visuals }) => {
      const markdowns = shownMarkdowns($.model.homes, visuals)
      keepParsed(markdowns)
      const out = lookUpMentions({
        ...$.model,
        seedVisuals: visuals,
        diagrams: wantDiagrams($.model.diagrams, [
          ...visualsOf(markdowns).diagrams,
          ...shownSeedDiagrams(visuals),
        ]),
      })
      return $.set(out.model).run(...(out.commands ?? []))
    },
    SawAgentLogos: ($, { pairingId, hashes }) => {
      const { homes, logos, logosAsked } = $.model
      const fetched = askLogos(homes, logos, logosAsked, pairingId, hashes)
      return fetched.commands.length === 0
        ? $.model
        : $.evolve({ logosAsked: fetched.logosAsked }).run(...fetched.commands)
    },
    LoadedLogo: ($, { hash, uri }) =>
      uri === null ? $.model : $.evolve({ logos: (logos) => ({ ...logos, [hash]: uri }) }),
    SucceededLookUp: ($, { pairingId, answers }) => {
      const lookedUp = {
        ...$.model.lookedUp,
        ...Object.fromEntries(
          Object.entries(answers)
            .map(([id, answer]) => [mentionKey(pairingId, id), answer] as const)
            .filter(([key]) => $.model.lookedUp[key]?.found === 'asking'),
        ),
      }
      const fetched = askLogos(
        $.model.homes,
        $.model.logos,
        $.model.logosAsked,
        pairingId,
        Object.values(answers).map((answer) => (answer.found === 'closed' ? answer.agentLogo : null)),
      )
      return $.set({ ...$.model, lookedUp, logosAsked: fetched.logosAsked }).run(...fetched.commands)
    },
    FailedLookUp: ($, { pairingId, ids }) => {
      const failed = new Set(ids.map((id) => mentionKey(pairingId, id)))
      return $.evolve({
        lookedUp: (lookedUp) => withoutLookUps(lookedUp, pairingId, (key) => failed.has(key)),
      })
    },
    SucceededLookUpWords: ($, { pairingId, words, round, ids, seeds }) => {
      const current = words.filter((word) => $.model.words[mentionKey(pairingId, word)]?.round === round)
      if (current.length === 0) return $.model
      const garden = $.model.homes.find((home) => home.pairing.id === pairingId)?.garden ?? []
      const held = new Set(garden.map(({ id }) => id))
      const named = new Set(current.flatMap((word) => ids[word] ?? []))
      const out = lookUpMentions({
        ...$.model,
        words: {
          ...$.model.words,
          ...Object.fromEntries(
            current.map((word) => [mentionKey(pairingId, word), { id: ids[word] ?? null, round }]),
          ),
        },
        lookedUp: {
          ...$.model.lookedUp,
          ...Object.fromEntries(
            Object.entries(seeds)
              .filter(([id]) => named.has(id) && !held.has(id))
              .map(([id, status]) => [mentionKey(pairingId, id), { found: 'seed' as const, status }]),
          ),
        },
      })
      return $.set(out.model).run(...(out.commands ?? []))
    },
    FailedLookUpWords: ($, { pairingId, words, round }) => {
      const failed = new Set(words)
      return $.evolve({
        words: (known) =>
          wordsToAskAgain(known, pairingId, (word, { round: asked }) => asked === round && failed.has(word)),
      })
    },
    HeldReference: ($, { pairingId, target, at }) =>
      $.set(holdReference($.model, { pairingId, target, at }).model),
    ClosedReferenceMenu: ($) =>
      $.model.reference?.shown === 'menu' ? $.evolve({ reference: () => null }) : $.model,
    PressedCopyReference: ($, { target, at }) => {
      const out = copyReference($.model, target, at)
      return $.set(out.model).run(...(out.commands ?? []))
    },
    SucceededCopyReference: ($, copy) => {
      const out = answerCopy($.model, 'copied', copy)
      return $.set(out.model).run(...(out.commands ?? []))
    },
    FailedCopyReference: ($, copy) => {
      const out = answerCopy($.model, 'failed', copy)
      return $.set(out.model).run(...(out.commands ?? []))
    },
    TouchedWords: ($, { pairingId, words, held, at }) => {
      const home = $.model.homes.find((candidate) => candidate.pairing.id === pairingId)
      const [first] = words
      const target = first === undefined ? null : heldTarget(home, first)
      if (target !== null) {
        const out = touchReference($.model, { pairingId, target, at }, held)
        return $.set(out.model).run(...(out.commands ?? []))
      }
      if (home?.status !== 'online' || home.api < homeMentionsApi) return $.run(hideKeyboard)
      const attempt = $.model.referenceAttempt + 1
      return $.evolve({ referenceAttempt: attempt }).run(
        AskTouchedWords.make({
          pairingId,
          words,
          held,
          at,
          attempt,
          namesWords: home.api >= homeReferencesApi,
        }),
      )
    },
    AnsweredTouchedWords: ($, { pairingId, words, held, at, attempt, found }) => {
      if (attempt !== $.model.referenceAttempt) return $.model
      const home = $.model.homes.find((candidate) => candidate.pairing.id === pairingId)
      const target = words.map((word) => heldTarget(home, word) ?? found[word]).find(Boolean)
      if (target === undefined) return $.run(hideKeyboard)
      const out = touchReference($.model, { pairingId, target, at }, held)
      return $.set(out.model).run(...(out.commands ?? []))
    },
    CompletedReferenceFeedback: ($, { attempt }) => {
      const { reference } = $.model
      return reference !== null && reference.shown !== 'menu' && reference.attempt === attempt
        ? $.evolve({ reference: () => null })
        : $.model
    },
    PressedWakeNow: ($, { pairingId, seedId }) => {
      const out = sendWaitEnd($.model, pairingId, seedId, 'wake_now')
      return $.set(out.model).run(...(out.commands ?? []))
    },
    PressedCancelWait: ($, { pairingId, seedId }) =>
      $.model.waitRequests[waitKey(pairingId, seedId)]?.status === 'sending'
        ? $.model
        : withWaitRequest($.model, waitKey(pairingId, seedId), { status: 'confirming_cancel' }),
    PressedKeepWaiting: ($, { pairingId, seedId }) =>
      withWaitRequest($.model, waitKey(pairingId, seedId), null),
    PressedConfirmCancelWait: ($, { pairingId, seedId }) => {
      const out = sendWaitEnd($.model, pairingId, seedId, 'cancel')
      return $.set(out.model).run(...(out.commands ?? []))
    },
    SucceededEndWait: ($, { key }) => withWaitRequest($.model, key, null),
    FailedEndWait: ($, { key, message }) => withWaitRequest($.model, key, { status: 'refused', message }),
    ReceivedPushToken: ($, { pushToken }) =>
      $.evolve({ pushToken, pushNote: '' }).run(
        ...registerWith(
          $.model.homes.filter((home) => home.status === 'online').map((home) => home.pairing),
          pushToken,
        ),
      ),
    RefusedPush: ($, { message }) => $.evolve({ pushNote: message }),
    RegisteredPush: ($, { homeKey }) =>
      $.evolve({ pushRefusals: (refusals) => withKey(refusals, homeKey, null) }),
    FailedPush: ($, { homeKey, message }) =>
      $.evolve({ pushRefusals: (refusals) => ({ ...refusals, [homeKey]: message }) }),
    TappedNotification: ($, { pairingId, sessionId, askId, call }) => {
      const botChat = askRowOf($.model, pairingId, askId)?.botChat ?? null
      return $.run(
        showRoot(
          AppRoute.Queue(),
          botChat !== null
            ? askInChat(pairingId, botChat, askId)
            : askId !== ''
              ? AppRoute.Ask({ params: { pairingId, askId } })
              : sessionId !== ''
                ? AppRoute.Session({ params: { pairingId, sessionId }, search: call === '' ? {} : { call } })
                : null,
        ),
      )
    },
    ChangedComposer: ($, { pairingId, sessionId, value }) =>
      $.evolve({
        composers: (composers) =>
          withComposer(composers, composerKey({ pairingId, sessionId }), (composer) => ({
            ...composer,
            text: value,
          })),
      }),
    SubmittedComposer: ($, { pairingId, sessionId }) => {
      const open = { pairingId, sessionId }
      const key = composerKey(open)
      const composer = $.model.composers[key] ?? emptyComposer
      if (composer.sending || composer.text.trim() === '') return $.model
      return $.evolve({
        composers: (composers) =>
          withComposer(composers, key, () => ({ ...composer, sending: true, note: '' })),
      }).run(SendPrompt.make({ key, ...open, text: composer.text }))
    },
    DeliveredPrompt: ($, { key, text }) =>
      $.evolve({
        composers: (composers) =>
          withComposer(composers, key, (composer) =>
            composer.text === text ? emptyComposer : { ...composer, sending: false, note: '' },
          ),
      }),
    FailedPrompt: ($, { key, message }) =>
      $.evolve({
        composers: (composers) =>
          withComposer(composers, key, (composer) => ({ ...composer, sending: false, note: message })),
      }),
    ReceivedChatDrafts: ($, { pairingId, drafts }) => {
      const homes = updateHome($.model.homes, pairingId, (home) => ({ ...home, draftsRead: true }))
      const { chatDrafts, commands } = metDrafts({ ...$.model, homes }, pairingId, drafts)
      const prefix = composerKey({ pairingId, sessionId: '' })
      const prunedPaths = Object.entries($.model.chatDrafts)
        .filter(([key]) => key.startsWith(prefix))
        .flatMap(([key, before]) => {
          const afterUploads = chatDrafts[key]?.phoneUploads ?? {}
          return Object.entries(before.phoneUploads)
            .filter(([id]) => !(id in afterUploads))
            .map(([, staged]) => staged.path)
        })
      return $.evolve({ homes, chatDrafts }).run(...commands, ...prunedPaths.map(removeUploadCommand))
    },
    ReceivedChatDraft: ($, { pairingId, draft }) => {
      const key = composerKey({ pairingId, sessionId: draft.sessionId })
      const beforeUploads = $.model.chatDrafts[key]?.phoneUploads ?? {}
      const { chatDrafts, commands } = heardDraft($.model, pairingId, draft)
      const afterUploads = chatDrafts[key]?.phoneUploads ?? {}
      const prunedPaths = Object.entries(beforeUploads)
        .filter(([id]) => !(id in afterUploads))
        .map(([, staged]) => staged.path)
      return $.evolve({ chatDrafts }).run(...commands, ...prunedPaths.map(removeUploadCommand))
    },
    RestedChatDraft: ($, open) => {
      const { chatDrafts, commands } = changedDraft($.model, open, (draft) => draft, 'now')
      return $.evolve({ chatDrafts }).run(...commands)
    },
    AnsweredChatDraftSave: ($, { pairingId, sessionId, ...answer }) => {
      const open = { pairingId, sessionId }
      const closedPaths =
        answer.outcome === 'closed'
          ? Object.values($.model.chatDrafts[composerKey(open)]?.phoneUploads ?? {}).map(
              (staged) => staged.path,
            )
          : []
      const { chatDrafts, commands } = answeredSave($.model, open, answer)
      return $.evolve({ chatDrafts }).run(...commands, ...closedPaths.map(removeUploadCommand))
    },
    ChangedChatDraft: ($, { value, ...open }) => {
      const { chatDrafts, commands } = changedDraft($.model, open, (draft) =>
        draft.look?.edits
          ? withVersion(draft, (words) => ({ ...words, text: value }))
          : typedInto(draft, value),
      )
      return $.evolve({ chatDrafts }).run(...commands)
    },
    SelectedInChatDraft: ($, { start, end, ...open }) => {
      const { chatDrafts } = changedDraft($.model, open, (draft) =>
        start !== end || end === draft.text.length ? { ...draft, putAhead: null } : draft,
      )
      return $.evolve({ chatDrafts })
    },
    RemovedDraftPicture: ($, { id, ...open }) => {
      const before = $.model.chatDrafts[composerKey(open)]
      const staged = before?.phoneUploads[id]
      const { chatDrafts, commands } = changedDraft($.model, open, (draft) => {
        const phoneUploads = withKey(draft.phoneUploads, id, null)
        const { editPending, mainPending } = splitPendingPictures(draft)
        if (draft.look?.edits) {
          const removed = withoutDraftPicture(draft.look.edits.words, editPending, draft.editPictureOrder, id)
          return {
            ...withVersion(draft, () => removed.words),
            editPictureOrder: removed.pictureOrder,
            phoneUploads,
          }
        }
        const removed = withoutDraftPicture(draft, mainPending, draft.pictureOrder, id)
        return {
          ...draft,
          ...removed.words,
          pictureOrder: removed.pictureOrder,
          phoneUploads,
          returned: 0,
          putAhead: null,
        }
      })
      const queued = queueDiscards($.model, open.pairingId, staged?.unsent ? [id] : [])
      return $.evolve({ chatDrafts, pendingDiscards: queued.pendingDiscards }).run(
        ...commands,
        ...(staged === undefined ? [] : [removeUploadCommand(staged.path)]),
        ...queued.commands,
      )
    },
    SubmittedChatDraft: ($, { pairingId, sessionId, requestId, afterTurn, latest }) => {
      const open = { pairingId, sessionId }
      const draft = $.model.chatDrafts[composerKey(open)] ?? emptyChatDraft
      const baseWords = fieldWords(draft)
      const activePending = activePendingPictures(draft)
      const activeFiles = draft.look?.edits
        ? draft.files.filter((file) => file.status !== 'ready')
        : draft.files
      if (
        draft.sending !== null ||
        draft.look?.summary?._tag === 'Coming' ||
        !chatDraftSendable(baseWords, activeFiles, activePending)
      )
        return $.model
      const words = draft.look?.edits
        ? wordsWithFiles(draft.look.edits.words, activeFiles)
        : composedWords(draft)
      const sentIds = new Set(words.pictures.map(({ id }) => id))
      const phoneUploads = Object.fromEntries(
        Object.entries(draft.phoneUploads).map(([id, staged]) => [
          id,
          sentIds.has(id) ? { ...staged, unsent: false } : staged,
        ]),
      )
      const { look } = draft
      const sending = {
        ...words,
        requestId,
        afterTurn: afterTurn && look === null,
        place: look && look.place,
        summary: look && summaryFor(look),
        restores: look !== null && restoresFiles(look),
        unconfirmed: false,
      }
      const { chatDrafts, commands } = changedDraft($.model, open, () => ({
        ...draft,
        ...(look?.edits
          ? { editPictureOrder: [] }
          : {
              ...noWords,
              files: [],
              pendingPictures: [],
              pictureOrder: [],
              editPictureOrder: [],
              returned: 0,
              putAhead: null,
            }),
        phoneUploads,
        ...(look === null
          ? {}
          : {
              look: null,
              departed: { requestId, look, latest },
              departures: [...draft.departures, requestId],
            }),
        refused: null,
        sending,
      }))
      return $.evolve({ chatDrafts }).run(sendWords(open, sending), ...commands)
    },
    LookedAt: ($, { look, ...open }) => {
      const { chatDrafts, commands } = changedDraft($.model, open, (draft) => {
        if (draft.sending !== null || draft.departed !== null) return draft
        const merged = mergeEditsIntoMain(draft)
        return { ...merged, look, refused: null }
      })
      const files = askingFiles($.model.homes, chatDrafts, open.pairingId)
      return $.evolve({ chatDrafts: files.chatDrafts }).run(...commands, ...files.asks)
    },
    WentOn: ($, open) => {
      const { chatDrafts } = changedDraft($.model, open, (draft) => ({ ...draft, departed: null }))
      return $.evolve({ chatDrafts })
    },
    AnsweredPlaceFiles: ($, { place, files, ...open }) => {
      const { chatDrafts } = changedDraft($.model, open, (draft) =>
        withLook(draft, (look) => (look.place === place ? { ...look, files } : look)),
      )
      return $.evolve({ chatDrafts })
    },
    RestedAtPlace: ($, open) => {
      const look = $.model.chatDrafts[composerKey(open)]?.look
      return look?.files ? $.run(AskPlaceFiles.make({ ...open, place: look.place })) : $.model
    },
    PressedRestore: ($, open) => {
      const { chatDrafts } = changedDraft($.model, open, (draft) =>
        withLook(draft, (look) => ({ ...look, restores: !look.restores })),
      )
      return $.evolve({ chatDrafts })
    },
    PressedSummarize: ($, { requestId, ...open }) => {
      const look = $.model.chatDrafts[composerKey(open)]?.look ?? null
      if (look === null || look.summary?._tag === 'Coming' || look.summary?._tag === 'Written') return $.model
      const { chatDrafts } = changedDraft($.model, open, (draft) =>
        withSummary(draft, () => ({ _tag: 'Coming', requestId })),
      )
      return $.evolve({ chatDrafts }).run(WriteSummary.make({ ...open, requestId, place: look.place }))
    },
    AnsweredSummary: ($, { requestId, summary, ...open }) => {
      const { chatDrafts } = changedDraft($.model, open, (draft) =>
        withSummary(draft, (now) => (now?._tag === 'Coming' && now.requestId === requestId ? summary : now)),
      )
      return $.evolve({ chatDrafts })
    },
    ChangedSummary: ($, { value, ...open }) => {
      const { chatDrafts } = changedDraft($.model, open, (draft) =>
        withSummary(draft, (now) => (now?._tag === 'Written' ? { _tag: 'Written', text: value } : now)),
      )
      return $.evolve({ chatDrafts })
    },
    PressedRemoveSummary: ($, open) => {
      const { chatDrafts } = changedDraft($.model, open, (draft) => withSummary(draft, () => null))
      return $.evolve({ chatDrafts })
    },
    DeliveredWords: ($, { requestId, ...open }) => {
      const cleanupPaths: Array<string> = []
      const { chatDrafts, commands } = changedDraft($.model, open, (draft) => {
        if (draft.sending?.requestId !== requestId) return draft
        const sentIds = new Set(draft.sending.pictures.map(({ id }) => id))
        const keptIds = new Set([
          ...draft.pictures.map(({ id }) => id),
          ...draft.pendingPictures.map(({ id }) => id),
          ...draft.files.map(({ id }) => id),
          ...(draft.look?.edits?.words.pictures.map(({ id }) => id) ?? []),
        ])
        const phoneUploads = Object.fromEntries(
          Object.entries(draft.phoneUploads).filter(([id, staged]) => {
            if (sentIds.has(id) && !keptIds.has(id)) {
              cleanupPaths.push(staged.path)
              return false
            }
            return true
          }),
        )
        return { ...draft, sending: null, phoneUploads }
      })
      return $.evolve({ chatDrafts }).run(...commands, ...cleanupPaths.map(removeUploadCommand))
    },
    RefusedWords: ($, { requestId, message, failure, ...open }) => {
      const { chatDrafts, commands } = changedDraft($.model, open, (draft) => {
        if (draft.sending?.requestId !== requestId) return draft
        const kind = draft.departed?.requestId === requestId ? ('go_back' as const) : ('send' as const)
        return {
          ...stayedAt(draft, requestId, [draft.sending]),
          refused: { kind, message, ...(failure === undefined ? {} : { failure }) },
          sending: null,
          departures: draft.departures.filter((asked) => asked !== requestId),
        }
      })
      const files = askingFiles($.model.homes, chatDrafts, open.pairingId)
      return $.evolve({ chatDrafts: files.chatDrafts }).run(...commands, ...files.asks)
    },
    DismissedDraftRefusal: ($, open) => {
      const { chatDrafts, commands } = changedDraft($.model, open, (draft) =>
        draft.refused === null ? draft : { ...draft, refused: null },
      )
      return $.evolve({ chatDrafts }).run(...commands)
    },
    DismissedAttachmentFailure: ($, { id, ...open }) => {
      const { chatDrafts } = changedDraft($.model, open, (draft) => ({
        ...draft,
        pendingPictures: draft.pendingPictures.map((item) =>
          item.id === id ? { ...item, errorDismissed: true } : item,
        ),
        files: draft.files.map((item) => (item.id === id ? { ...item, errorDismissed: true } : item)),
      }))
      return $.evolve({ chatDrafts })
    },
    LostWords: ($, { requestId, ...open }) => {
      const { chatDrafts, commands } = changedDraft($.model, open, (draft) =>
        draft.sending?.requestId === requestId
          ? { ...draft, sending: { ...draft.sending, unconfirmed: true } }
          : draft,
      )
      return $.evolve({ chatDrafts }).run(...commands)
    },
    StoppedChat: ($, { requestId, ...open }) => {
      const { chatDrafts } = changedDraft($.model, open, (draft) => ({
        ...draft,
        stops: [...draft.stops, requestId],
      }))
      return $.evolve({ chatDrafts })
    },
    RefusedStop: ($, { requestId, ...open }) => {
      const { chatDrafts } = changedDraft($.model, open, (draft) => ({
        ...draft,
        stops: draft.stops.filter((stop) => stop !== requestId),
      }))
      return $.evolve({ chatDrafts })
    },
    ReturnedWords: ($, { returned, ...open }) => {
      const { chatDrafts, commands } = changedDraft($.model, open, (draft) => {
        const asked = [...draft.stops, ...draft.departures]
        const mine = returned.filter(({ requestId }) => asked.includes(requestId))
        const open = (requestId: string) => !mine.some((back) => back.requestId === requestId)
        const back = mine.reduce(givenBack, draft)
        return { ...back, stops: draft.stops.filter(open), departures: draft.departures.filter(open) }
      })
      const files = askingFiles($.model.homes, chatDrafts, open.pairingId)
      return $.evolve({ chatDrafts: files.chatDrafts }).run(...commands, ...files.asks)
    },
    PressedSetPushBell: ($, { pairingId, sessionId, level, scope, durationMs }) => {
      const key = composerKey({ pairingId, sessionId })
      if ($.model.pushBellRequests[key]?.status === 'sending') return $.model
      return $.evolve({
        pushBellRequests: (requests) => ({ ...requests, [key]: { status: 'sending' as const } }),
      }).run(SetPushBell.make({ key, pairingId, sessionId, level, scope, durationMs }))
    },
    PressedClearPushBell: ($, { pairingId, sessionId, scope }) => {
      const key = composerKey({ pairingId, sessionId })
      if ($.model.pushBellRequests[key]?.status === 'sending') return $.model
      return $.evolve({
        pushBellRequests: (requests) => ({ ...requests, [key]: { status: 'sending' as const } }),
      }).run(ClearPushBell.make({ key, pairingId, sessionId, scope }))
    },
    SucceededPushBell: ($, { key }) =>
      $.evolve({ pushBellRequests: (requests) => withKey(requests, key, null) }),
    FailedPushBell: ($, { key, message }) =>
      $.evolve({
        pushBellRequests: (requests) => ({ ...requests, [key]: { status: 'failed' as const, message } }),
      }),
    PressedSetPushPrefs: ($, { pairingId, defaultLevel, paused, rules }) => {
      if ($.model.pushPrefsRequests[pairingId]?.status === 'sending') return $.model
      return $.evolve({
        pushPrefsRequests: (requests) => ({ ...requests, [pairingId]: { status: 'sending' as const } }),
      }).run(
        SetPushPrefs.make({
          pairingId,
          ...(defaultLevel !== undefined ? { defaultLevel } : {}),
          ...(paused !== undefined ? { paused } : {}),
          ...(rules !== undefined ? { rules } : {}),
        }),
      )
    },
    SucceededPushPrefs: ($, { pairingId }) =>
      $.evolve({ pushPrefsRequests: (requests) => withKey(requests, pairingId, null) }),
    FailedPushPrefs: ($, { pairingId, message }) =>
      $.evolve({
        pushPrefsRequests: (requests) => ({
          ...requests,
          [pairingId]: { status: 'failed' as const, message },
        }),
      }),
  },
  subscriptions: ({ model }) => [
    AppState.onChange((state) => OwnerMessage.ChangedAppState({ state })),
    Appearance.onChange((scheme) => OwnerMessage.ChangedColorScheme({ scheme })),
    StatusBar.configure({ style: model.dark ? 'light-content' : 'dark-content' }),
    ...(model.foreground ? model.homes.map((home) => linkTo(linkTarget(home.pairing))) : []),
    ...attachmentSubscriptions(model),
    model.foreground && ticks(model) && clock,
    pushTokens,
    notificationTaps,
  ],
  parts: (_, model) => ({
    homes: model.homes,
    dark: model.dark,
    attachOpen: model.attachSheet !== null,
    agentSheetOpen: model.agentSheet !== null,
    menuOpen: model.reference?.shown === 'menu',
  }),
})
