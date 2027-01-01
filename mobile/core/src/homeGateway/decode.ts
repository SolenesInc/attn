import { concatBytes } from '@noble/hashes/utils.js'
import {
  Convert,
  HomeGatewayApprovalRuleScope,
  HomeGatewayAskCommandRunState,
  HomeGatewayAskQuestionKind,
  HomeGatewayAskWhenOp,
  HomeGatewayChatAgentStatus,
  HomeGatewayChatFailureKind,
  HomeGatewayChatFailureStep,
  HomeGatewayCheckState,
  HomeGatewayFileKind,
  HomeGatewayPushBellScope,
  HomeGatewayPushLevel,
  HomeGatewaySeedStatus,
  HomeGatewaySessionFileUse,
  HomeGatewaySessionKind,
  HomeGatewaySessionState,
  HomeGatewayWaitConditionKind,
  HomeGatewayWaitEndCause,
  HomeGatewayWaitWakes,
  HomeGatewayWakeCheckState,
  type HomeGatewayArtifactChanged,
  type HomeGatewayArtifactChunk,
  type HomeGatewayArtifactCommentResult,
  type HomeGatewayArtifactError,
  type HomeGatewayAskAnswerResult,
  type HomeGatewayAskDismissResult,
  type HomeGatewayQueueFoldSetResult,
  type HomeGatewaySessionCloseResult,
  type HomeGatewaySessionReopenResult,
  type HomeGatewaySessionSettleResult,
  type HomeGatewayAskCommandOpenResult,
  type HomeGatewayAskEvent,
  type HomeGatewayAskImageChunk,
  type HomeGatewayAskImageError,
  type HomeGatewayChatPictureChunk,
  type HomeGatewayChatPictureError,
  type HomeGatewayAttachmentDiscardResult,
  type HomeGatewayAttachmentPutResult,
  type HomeGatewayChatDraftChanged,
  type HomeGatewayChatDrafts,
  type HomeGatewayChatDraftSaveResult,
  type HomeGatewayAsks,
  type HomeGatewayChatApproveResult,
  type HomeGatewayChatFileBringResult,
  type HomeGatewayChatResult,
  type HomeGatewayChatRowsResult,
  type HomeGatewayCourierEnded,
  type HomeGatewayCrewStartResult,
  type HomeGatewayFileCommentResult,
  type HomeGatewayFileCommentsResult,
  type HomeGatewayPlanRead,
  type HomeGatewayPlanReviewChanged,
  type HomeGatewayPlanReviewSendResult,
  type HomeGatewayFileError,
  type HomeGatewayFileOpened,
  type HomeGatewayGarden,
  type HomeGatewayGardenSearchResult,
  type HomeGatewayGardenSeeds,
  type HomeGatewayChatModelsResult,
  type HomeGatewayHarnessLogoResult,
  type HomeGatewayNotebookResult,
  type HomeGatewayPairingRevokeResult,
  type HomeGatewayPong,
  type HomeGatewayPushBellClearResult,
  type HomeGatewayPushBellSetResult,
  type HomeGatewayPushPrefsEvent,
  type HomeGatewayPushPrefsSetResult,
  type HomeGatewayRefused,
  type HomeGatewaySeedBodyChunk,
  type HomeGatewaySeedBodyMismatch,
  type HomeGatewaySeedDetail,
  type HomeGatewaySeedChanged,
  type HomeGatewaySessionFilesResult,
  type HomeGatewayShareDiscardResult,
  type HomeGatewayShareFileResult,
  type HomeGatewayShareSendResult,
  type HomeGatewaySeedError,
  type HomeGatewaySeedLookupResult,
  type HomeGatewaySeedResult,
  type HomeGatewaySessions,
  type HomeGatewaySessionsClosedResult,
  type HomeGatewayModuleChanged,
  type HomeGatewayModuleResult,
  type HomeGatewaySurfaceActionResult,
  type HomeGatewaySurfaceChanged,
  type HomeGatewayUnserved,
  type HomeGatewayWelcome,
  type SubmitResult,
  type TerminalEnded,
  type TerminalError,
  type TerminalResized,
  type TerminalScreen,
} from './generated'

export type HomeGatewayEvent =
  | HomeGatewayWelcome
  | HomeGatewayRefused
  | HomeGatewaySessions
  | HomeGatewayPong
  | HomeGatewayAskEvent
  | HomeGatewayAsks
  | HomeGatewayAskAnswerResult
  | HomeGatewayAskDismissResult
  | HomeGatewayQueueFoldSetResult
  | HomeGatewaySessionCloseResult
  | HomeGatewaySessionReopenResult
  | HomeGatewaySessionSettleResult
  | HomeGatewayAskImageChunk
  | HomeGatewayAskImageError
  | HomeGatewayChatPictureChunk
  | HomeGatewayChatPictureError
  | HomeGatewayChatDraftChanged
  | HomeGatewayChatDrafts
  | HomeGatewayChatDraftSaveResult
  | HomeGatewayAskCommandOpenResult
  | HomeGatewayFileOpened
  | HomeGatewayFileError
  | HomeGatewayNotebookResult
  | HomeGatewayFileCommentResult
  | HomeGatewayFileCommentsResult
  | HomeGatewayPlanRead
  | HomeGatewayPlanReviewChanged
  | HomeGatewayPlanReviewSendResult
  | HomeGatewaySessionFilesResult
  | HomeGatewayShareDiscardResult
  | HomeGatewayShareFileResult
  | HomeGatewayShareSendResult
  | HomeGatewayAttachmentPutResult
  | HomeGatewayAttachmentDiscardResult
  | HomeGatewayChatFileBringResult
  | HomeGatewayArtifactChunk
  | HomeGatewayArtifactError
  | HomeGatewayArtifactChanged
  | HomeGatewayArtifactCommentResult
  | HomeGatewaySurfaceChanged
  | HomeGatewayModuleChanged
  | HomeGatewayModuleResult
  | HomeGatewaySurfaceActionResult
  | TerminalScreen
  | TerminalResized
  | TerminalError
  | TerminalEnded
  | SubmitResult
  | HomeGatewayChatApproveResult
  | HomeGatewayChatResult
  | HomeGatewayChatRowsResult
  | HomeGatewayCourierEnded
  | HomeGatewayGardenSeeds
  | HomeGatewayGarden
  | HomeGatewayGardenSearchResult
  | HomeGatewaySeedBodyChunk
  | HomeGatewaySeedBodyMismatch
  | HomeGatewaySeedDetail
  | HomeGatewaySeedChanged
  | HomeGatewaySeedError
  | HomeGatewaySeedLookupResult
  | HomeGatewaySeedResult
  | HomeGatewaySessionsClosedResult
  | HomeGatewayCrewStartResult
  | HomeGatewayPairingRevokeResult
  | HomeGatewayPushPrefsEvent
  | HomeGatewayPushBellSetResult
  | HomeGatewayPushBellClearResult
  | HomeGatewayPushPrefsSetResult
  | HomeGatewayHarnessLogoResult
  | HomeGatewayChatModelsResult
  | HomeGatewayUnserved

const sessionStates = new Set<string>(Object.values(HomeGatewaySessionState))

const sessionKinds = new Set<string>(Object.values(HomeGatewaySessionKind))

const questionKinds = new Set<string>(Object.values(HomeGatewayAskQuestionKind))

const whenOps = new Set<string>(Object.values(HomeGatewayAskWhenOp))

const runStates = new Set<string>(Object.values(HomeGatewayAskCommandRunState))

const seedStatuses = new Set<string>(Object.values(HomeGatewaySeedStatus))

const checkStates = new Set<string>(Object.values(HomeGatewayCheckState))

const waitWakes = new Set<string>(Object.values(HomeGatewayWaitWakes))

const wakeCheckStates = new Set<string>(Object.values(HomeGatewayWakeCheckState))

const waitEndCauses = new Set<string>(Object.values(HomeGatewayWaitEndCause))

const waitConditionKinds = new Set<string>(Object.values(HomeGatewayWaitConditionKind))

const pushLevels = new Set<string>(Object.values(HomeGatewayPushLevel))

const fileKinds = new Set<string>(Object.values(HomeGatewayFileKind))

const sessionFileUses = new Set<string>(Object.values(HomeGatewaySessionFileUse))

const approvalRuleScopes = new Set<string>(Object.values(HomeGatewayApprovalRuleScope))

const chatFailureKinds = new Set<string>(Object.values(HomeGatewayChatFailureKind))

const chatAgentStatuses = new Set<string>(Object.values(HomeGatewayChatAgentStatus))

const chatFailureSteps = new Set<string>(Object.values(HomeGatewayChatFailureStep))

const pushBellScopes = new Set<string>(Object.values(HomeGatewayPushBellScope))

function withKnownPushBell(bell: unknown): unknown {
  const fields = bell as Fields | undefined
  if (!fields) return bell
  return {
    ...fields,
    level: known(pushLevels, HomeGatewayPushLevel.Unknown, fields.level),
    scope: known(pushBellScopes, HomeGatewayPushBellScope.Unknown, fields.scope),
  }
}

function withKnownPushPrefs(prefs: unknown): unknown {
  return withKnown(prefs, 'default_level', pushLevels, HomeGatewayPushLevel.Unknown)
}

function known(members: Set<string>, unknown: string, value: unknown): unknown {
  return typeof value === 'string' && !members.has(value) ? unknown : value
}

function knownSessionState(state: unknown): unknown {
  return known(sessionStates, HomeGatewaySessionState.Unknown, state)
}

function withKnownQuestionKinds(ask: Record<string, unknown>): unknown {
  if (!Array.isArray(ask?.parts)) return ask
  const parts = ask.parts.map((part: Record<string, unknown>) => {
    const question = part?.question as Record<string, unknown> | undefined
    return question
      ? {
          ...part,
          question: {
            ...question,
            kind: known(questionKinds, HomeGatewayAskQuestionKind.Unknown, question.kind),
            when: Array.isArray(question.when)
              ? question.when.map((cond) => withKnown(cond, 'op', whenOps, HomeGatewayAskWhenOp.Unknown))
              : question.when,
          },
        }
      : part
  })
  return { ...ask, parts }
}

type Fields = Record<string, unknown>

function withKnownRunStates(ask: Fields): unknown {
  if (!Array.isArray(ask?.command_blocks)) return ask
  const blocks = ask.command_blocks.map((block: Fields) =>
    Array.isArray(block?.runs)
      ? {
          ...block,
          runs: block.runs.map((run) =>
            withKnown(run, 'state', runStates, HomeGatewayAskCommandRunState.Unknown),
          ),
        }
      : block,
  )
  return { ...ask, command_blocks: blocks }
}

function withKnown(record: unknown, field: string, members: Set<string>, unknown: string): unknown {
  const fields = record as Fields | undefined
  return fields ? { ...fields, [field]: known(members, unknown, fields[field]) } : record
}

function withKnownWait(wait: Fields): unknown {
  return {
    ...wait,
    wakes: known(waitWakes, HomeGatewayWaitWakes.Unknown, wait.wakes),
    conditions: Array.isArray(wait.conditions)
      ? wait.conditions.map((condition) =>
          withKnown(condition, 'kind', waitConditionKinds, HomeGatewayWaitConditionKind.Unknown),
        )
      : wait.conditions,
    check: withKnown(wait.check, 'state', wakeCheckStates, HomeGatewayWakeCheckState.Unknown),
    ended: withKnown(wait.ended, 'cause', waitEndCauses, HomeGatewayWaitEndCause.Unknown),
  }
}

function withKnownStatus(seed: Fields): unknown {
  if (!seed) return seed
  const withStatus = { ...seed, status: known(seedStatuses, HomeGatewaySeedStatus.Unknown, seed.status) }
  return seed.wait ? { ...withStatus, wait: withKnownWait(seed.wait as Fields) } : withStatus
}

function withKnownStatuses(seeds: unknown): unknown {
  return Array.isArray(seeds) ? seeds.map(withKnownStatus) : seeds
}

function withKnownCheckStates(checks: unknown): unknown {
  return Array.isArray(checks)
    ? checks.map((check: Record<string, unknown>) => ({
        ...check,
        state: known(checkStates, HomeGatewayCheckState.Unknown, check?.state),
      }))
    : checks
}

const withKnownFailure = (failure: unknown): unknown => {
  const fields = failure as Fields | undefined
  if (!fields) return failure
  return {
    ...fields,
    kind: known(chatFailureKinds, HomeGatewayChatFailureKind.Unknown, fields.kind),
    steps: Array.isArray(fields.steps)
      ? fields.steps.map((step) => known(chatFailureSteps, HomeGatewayChatFailureStep.Unknown, step))
      : fields.steps,
  }
}

const withKnownSessions = (sessions: unknown) =>
  Array.isArray(sessions)
    ? sessions.map((session: Record<string, unknown>) => ({
        ...session,
        state: knownSessionState(session?.state),
        ...(session?.kind ? { kind: known(sessionKinds, HomeGatewaySessionKind.Unknown, session.kind) } : {}),
        ...(session?.push_bell ? { push_bell: withKnownPushBell(session.push_bell) } : {}),
        ...(session?.failure
          ? { failure: known(chatFailureKinds, HomeGatewayChatFailureKind.Unknown, session.failure) }
          : {}),
        ...(session?.pick_failure
          ? {
              pick_failure: known(chatFailureKinds, HomeGatewayChatFailureKind.Unknown, session.pick_failure),
            }
          : {}),
      }))
    : sessions

// A home on a newer api may send enum members and events this build does not know: an unknown member decodes as
// unknown, and an unknown event decodes as null so the caller skips it.
export function decodeHomeGatewayEvent(frame: string): HomeGatewayEvent | null {
  const message = JSON.parse(frame)
  switch (message?.event) {
    case 'welcome':
      return message.push_prefs
        ? Convert.toHomeGatewayWelcome(
            JSON.stringify({ ...message, push_prefs: withKnownPushPrefs(message.push_prefs) }),
          )
        : Convert.toHomeGatewayWelcome(frame)
    case 'refused':
      return Convert.toHomeGatewayRefused(frame)
    case 'pong':
      return Convert.toHomeGatewayPong(frame)
    case 'terminal_screen':
      return Convert.toTerminalScreen(frame)
    case 'terminal_resized':
      return Convert.toTerminalResized(frame)
    case 'terminal_error':
      return Convert.toTerminalError(frame)
    case 'terminal_ended':
      return Convert.toTerminalEnded(frame)
    case 'submit_result':
      return message.failure
        ? Convert.toSubmitResult(JSON.stringify({ ...message, failure: withKnownFailure(message.failure) }))
        : Convert.toSubmitResult(frame)
    case 'sessions':
      return Convert.toHomeGatewaySessions(
        JSON.stringify({
          ...message,
          sessions: withKnownSessions(message.sessions),
          for_bots: withKnownSessions(message.for_bots),
        }),
      )
    case 'ask':
      return Convert.toHomeGatewayAskEvent(
        JSON.stringify({
          ...message,
          ask: withKnownRunStates(withKnownQuestionKinds(message.ask) as Fields),
        }),
      )
    case 'asks':
      return Convert.toHomeGatewayAsks(frame)
    case 'ask_answer_result':
      return Convert.toHomeGatewayAskAnswerResult(frame)
    case 'ask_dismiss_result':
      return Convert.toHomeGatewayAskDismissResult(frame)
    case 'queue_fold_set_result':
      return Convert.toHomeGatewayQueueFoldSetResult(frame)
    case 'session_close_result':
      return Convert.toHomeGatewaySessionCloseResult(frame)
    case 'session_reopen_result':
      return Convert.toHomeGatewaySessionReopenResult(frame)
    case 'session_settle_result':
      return Convert.toHomeGatewaySessionSettleResult(frame)
    case 'ask_command_open_result':
      return Convert.toHomeGatewayAskCommandOpenResult(frame)
    case 'ask_image_chunk':
      return Convert.toHomeGatewayAskImageChunk(frame)
    case 'ask_image_error':
      return Convert.toHomeGatewayAskImageError(frame)
    case 'chat_picture_chunk':
      return Convert.toHomeGatewayChatPictureChunk(frame)
    case 'chat_picture_error':
      return Convert.toHomeGatewayChatPictureError(frame)
    case 'file_opened':
      return Convert.toHomeGatewayFileOpened(
        JSON.stringify(withKnown(message, 'kind', fileKinds, HomeGatewayFileKind.Unknown)),
      )
    case 'file_error':
      return Convert.toHomeGatewayFileError(frame)
    case 'notebook_result':
      return Convert.toHomeGatewayNotebookResult(frame)
    case 'file_comment_result':
      return Convert.toHomeGatewayFileCommentResult(frame)
    case 'file_comments_result':
      return Convert.toHomeGatewayFileCommentsResult(frame)
    case 'plan_read':
      return Convert.toHomeGatewayPlanRead(frame)
    case 'plan_review_changed':
      return Convert.toHomeGatewayPlanReviewChanged(frame)
    case 'plan_review_send_result':
      return Convert.toHomeGatewayPlanReviewSendResult(frame)
    case 'share_file_result':
      return Convert.toHomeGatewayShareFileResult(frame)
    case 'share_send_result':
      return Convert.toHomeGatewayShareSendResult(frame)
    case 'share_discard_result':
      return Convert.toHomeGatewayShareDiscardResult(frame)
    case 'attachment_put_result':
      return Convert.toHomeGatewayAttachmentPutResult(frame)
    case 'attachment_discard_result':
      return Convert.toHomeGatewayAttachmentDiscardResult(frame)
    case 'chat_file_bring_result':
      return Convert.toHomeGatewayChatFileBringResult(frame)
    case 'session_files_result':
      return Convert.toHomeGatewaySessionFilesResult(
        JSON.stringify({
          ...message,
          files: Array.isArray(message.files)
            ? message.files.map((file: unknown) =>
                withKnown(file, 'how', sessionFileUses, HomeGatewaySessionFileUse.Unknown),
              )
            : message.files,
        }),
      )
    case 'artifact_chunk':
      return Convert.toHomeGatewayArtifactChunk(frame)
    case 'artifact_error':
      return Convert.toHomeGatewayArtifactError(frame)
    case 'artifact_changed':
      return Convert.toHomeGatewayArtifactChanged(frame)
    case 'artifact_comment_result':
      return Convert.toHomeGatewayArtifactCommentResult(frame)
    case 'surface_changed':
      return Convert.toHomeGatewaySurfaceChanged(frame)
    case 'surface_action_result':
      return Convert.toHomeGatewaySurfaceActionResult(frame)
    case 'module_changed':
      return Convert.toHomeGatewayModuleChanged(frame)
    case 'module_result':
      return Convert.toHomeGatewayModuleResult(frame)
    case 'garden_seeds':
      return Convert.toHomeGatewayGardenSeeds(
        JSON.stringify({ ...message, seeds: withKnownStatuses(message.seeds) }),
      )
    case 'garden_search_result':
      return Convert.toHomeGatewayGardenSearchResult(
        JSON.stringify({ ...message, seeds: withKnownStatuses(message.seeds) }),
      )
    case 'seed_lookup_result':
      return Convert.toHomeGatewaySeedLookupResult(
        JSON.stringify({ ...message, seeds: withKnownStatuses(message.seeds) }),
      )
    case 'sessions_closed_result':
      return Convert.toHomeGatewaySessionsClosedResult(frame)
    case 'garden':
      return Convert.toHomeGatewayGarden(frame)
    case 'seed_body_chunk':
      return Convert.toHomeGatewaySeedBodyChunk(frame)
    case 'seed_body_mismatch':
      return Convert.toHomeGatewaySeedBodyMismatch(frame)
    case 'seed_detail':
      return Convert.toHomeGatewaySeedDetail(
        JSON.stringify({
          ...message,
          seed: withKnownStatus(message.seed),
          children: withKnownStatuses(message.children),
          checks: withKnownCheckStates(message.checks),
        }),
      )
    case 'seed_changed':
      return Convert.toHomeGatewaySeedChanged(frame)
    case 'seed_error':
      return Convert.toHomeGatewaySeedError(frame)
    case 'seed_result':
      return Convert.toHomeGatewaySeedResult(frame)
    case 'crew_start_result':
      return Convert.toHomeGatewayCrewStartResult(frame)
    case 'chat_approve_result':
      return Convert.toHomeGatewayChatApproveResult(frame)
    case 'chat_result': {
      const { failure: _failure, files: _files, ...rest } = message
      return Convert.toHomeGatewayChatResult(
        JSON.stringify({
          ...rest,
          rules: message.rules?.map((rule: unknown) =>
            withKnown(rule, 'scope', approvalRuleScopes, HomeGatewayApprovalRuleScope.Unknown),
          ),
        }),
      )
    }
    case 'chat_models_result':
      return Convert.toHomeGatewayChatModelsResult(
        JSON.stringify(withKnown(message, 'status', chatAgentStatuses, HomeGatewayChatAgentStatus.Unknown)),
      )
    case 'chat_drafts':
      return Convert.toHomeGatewayChatDrafts(frame)
    case 'chat_draft':
      return Convert.toHomeGatewayChatDraftChanged(frame)
    case 'chat_draft_save_result':
      return Convert.toHomeGatewayChatDraftSaveResult(frame)
    case 'chat_rows_result':
      return Convert.toHomeGatewayChatRowsResult(frame)
    case 'courier_ended':
      return Convert.toHomeGatewayCourierEnded(frame)
    case 'pairing_revoke_result':
      return Convert.toHomeGatewayPairingRevokeResult(frame)
    case 'push_prefs':
      return Convert.toHomeGatewayPushPrefsEvent(
        JSON.stringify({ ...message, push_prefs: withKnownPushPrefs(message.push_prefs) }),
      )
    case 'push_bell_set_result':
      return Convert.toHomeGatewayPushBellSetResult(frame)
    case 'push_bell_clear_result':
      return Convert.toHomeGatewayPushBellClearResult(frame)
    case 'push_prefs_set_result':
      return Convert.toHomeGatewayPushPrefsSetResult(frame)
    case 'harness_logo_result':
      return Convert.toHomeGatewayHarnessLogoResult(frame)
    case 'unserved':
      return Convert.toHomeGatewayUnserved(frame)
    default:
      return null
  }
}

export const FrameKind = { output: 0x01, courier: 0x03, chatRows: 0x04, part: 0x05, fileChunk: 0x06 } as const

const frameId = (frame: Uint8Array, headerAfterId: number): { id: string; after: number } => {
  const after = 2 + (frame[1] ?? 0)
  if (frame.length < after + headerAfterId)
    throw new Error(`a frame 0x0${frame[0]} of ${frame.length} bytes is malformed`)
  return { id: new TextDecoder().decode(frame.subarray(2, after)), after }
}

export type CourierFrame = {
  readonly courier: string
  readonly n: number
  readonly fresh: boolean
  readonly load: Uint8Array
}

export const decodeCourierFrame = (frame: Uint8Array): CourierFrame => {
  const { id, after } = frameId(frame, 5)
  const n = new DataView(frame.buffer, frame.byteOffset + after).getUint32(0)
  return { courier: id, n, fresh: (frame[after + 4]! & 1) !== 0, load: frame.subarray(after + 5) }
}

export type ChatPage = {
  readonly event: 'chat_rows_page'
  readonly request_id: string
  readonly page: Uint8Array
}

export const decodeChatRowsFrame = (frame: Uint8Array): ChatPage => {
  const { id, after } = frameId(frame, 0)
  return { event: 'chat_rows_page', request_id: id, page: frame.subarray(after) }
}

export type FileBytes = {
  readonly event: 'file_bytes'
  readonly request_id: string
  readonly bytes: Uint8Array
}

export const decodeFileChunkFrame = (frame: Uint8Array): FileBytes => {
  const { id, after } = frameId(frame, 0)
  return { event: 'file_bytes', request_id: id, bytes: frame.subarray(after) }
}

// The largest message one Cloud Relay frame carries: 64 KiB less its 6-byte header and the 16-byte Noise tag.
export const maxMessageBytes = (64 << 10) - 6 - 16

export const partsOf = (message: Uint8Array): ReadonlyArray<Uint8Array> => {
  if (message.length <= maxMessageBytes) return [message]
  const slice = maxMessageBytes - 2
  return Array.from({ length: Math.ceil(message.length / slice) }, (_, i) => {
    const end = (i + 1) * slice
    return concatBytes(
      Uint8Array.of(FrameKind.part, end >= message.length ? 1 : 0),
      message.subarray(i * slice, end),
    )
  })
}
