import type { HomeGatewayChatFailure } from '../homeGateway/generated'
import type { ChatRow } from './rows'
import type { ChatEndRow, ChatNoticeRow, FailureKind } from './rows.generated'
import { clockOrWeekday } from './words'

export const failureKinds = [
  'signed_out',
  'key_refused',
  'no_credit',
  'rate_limited',
  'overloaded',
  'model_not_offered',
  'context_full',
  'agent_exited',
  'agent_silent',
  'not_started',
  'attn_failed',
  'storage_failed',
  'unknown',
] as const

export type ChatFailureKind = FailureKind

const knownFailureKinds = new Set<string>(failureKinds)

export const failureKind = (kind: string | undefined): ChatFailureKind =>
  kind !== undefined && knownFailureKinds.has(kind) ? (kind as ChatFailureKind) : 'unknown'

export const CHOOSE_MODEL_DETAILS = 'Choose a model for this chat'

export type FailureInfo = {
  readonly kind: ChatFailureKind
  readonly details?: string
  readonly limit?: string
  readonly resetsAt?: number
}

export type ChatFailureView = {
  readonly row?: string
  readonly kind: ChatFailureKind
  readonly sentence: string
  readonly details?: string
  readonly compacts: boolean
  readonly isOver: boolean
}

export type PressFailure = {
  readonly sentence: string
  readonly details?: string
}

const clean = (text: string | undefined): string | undefined => {
  const trimmed = text?.trim()
  return trimmed ? trimmed : undefined
}

export const failureSentence = (info: FailureInfo, now: number): string => {
  switch (info.kind) {
    case 'signed_out':
      return 'You are not signed in. Sign in on your computer.'
    case 'key_refused':
      return 'Your API key was rejected. Replace it on your computer.'
    case 'no_credit':
      return 'Account is out of credit. Choose another model on your computer.'
    case 'rate_limited': {
      const limit = clean(info.limit) ?? 'Usage limit'
      const until = info.resetsAt === undefined ? '' : ` until ${clockOrWeekday(info.resetsAt * 1000, now)}`
      return `${limit} reached${until}. Choose another model on your computer.`
    }
    case 'overloaded':
      return 'The provider is unavailable right now'
    case 'model_not_offered':
      return clean(info.details) === CHOOSE_MODEL_DETAILS
        ? 'Choose a model for this chat on your computer.'
        : 'This model is not available. Choose another model on your computer.'
    case 'context_full':
      return 'This chat is too long for the model'
    case 'agent_exited':
      return 'Agent stopped unexpectedly'
    case 'agent_silent':
      return 'Agent stopped responding'
    case 'not_started':
      return 'Agent did not start'
    case 'attn_failed':
      return 'attn ran into a problem'
    case 'storage_failed':
      return 'attn could not read or save this chat'
    case 'unknown':
      return 'Something went wrong'
  }
}

const failureDetails = (
  kind: ChatFailureKind,
  sentence: string,
  raw: string | undefined,
): string | undefined => {
  const details = clean(raw)
  if (details === undefined || details === sentence) return undefined
  if (kind === 'model_not_offered' && details === CHOOSE_MODEL_DETAILS) return undefined
  return details
}

export const endsOnCard = (row: ChatRow): row is ChatEndRow =>
  row._tag === 'end' && row.outcome !== 'interrupted'

export const failureFromEnd = (row: ChatEndRow): FailureInfo | undefined => {
  if (row.outcome === 'interrupted') return undefined
  if (row.failure !== undefined) {
    return {
      kind: failureKind(row.failure.kind),
      ...(row.failure.details === undefined ? {} : { details: row.failure.details }),
      ...(row.failure.limit === undefined ? {} : { limit: row.failure.limit }),
      ...(row.failure.resets_at === undefined ? {} : { resetsAt: row.failure.resets_at }),
    }
  }
  if (row.reason === 'rate_limited') {
    return {
      kind: 'rate_limited',
      ...(row.message === undefined ? {} : { details: row.message }),
      ...(row.rateLimit?.name === undefined ? {} : { limit: row.rateLimit.name }),
      ...(row.rateLimit?.resetsAt === undefined ? {} : { resetsAt: row.rateLimit.resetsAt }),
    }
  }
  return {
    kind: row.notStarted ? 'not_started' : 'unknown',
    ...(row.message === undefined ? {} : { details: row.message }),
  }
}

const compactedSinceEnd = (rows: ReadonlyArray<ChatRow>, endId: string): boolean => {
  for (let i = rows.length - 1; i >= 0; i--) {
    const row = rows[i]!
    if (row.id === endId) return false
    if (row._tag === 'notice' && row.event === 'compacted') return true
  }
  return false
}

const compactionFailureSinceEnd = (rows: ReadonlyArray<ChatRow>, endId: string): string | undefined => {
  for (let i = rows.length - 1; i >= 0; i--) {
    const row = rows[i]!
    if (row.id === endId) return undefined
    if (row._tag === 'notice' && row.event === 'compaction_failed') {
      const stripped = row.text.replace(/^Compaction failed:\s*/, '').trim()
      if (stripped !== '') return stripped
    }
  }
  return undefined
}

export type StandingContext = {
  readonly rows: ReadonlyArray<ChatRow>
  readonly status: 'idle' | 'working' | 'compacting' | undefined
  readonly sessionFailure: ChatFailureKind | null
  readonly hasSessionFailure: boolean
  readonly dismissedId: string | null
  readonly now: number
}

const standingEndRow = (ctx: StandingContext): ChatEndRow | undefined => {
  if (ctx.status !== 'idle') return undefined
  if (ctx.hasSessionFailure) {
    if (ctx.sessionFailure === null) return undefined
    const end = ctx.rows.findLast((row): row is ChatEndRow => row._tag === 'end')
    if (end === undefined || !endsOnCard(end)) return undefined
    const info = failureFromEnd(end)
    return info?.kind === ctx.sessionFailure ? end : undefined
  }
  const last = ctx.rows.findLast(
    (row) => row._tag !== 'card' && !(row._tag === 'notice' && row.event !== 'continued'),
  )
  return last !== undefined && endsOnCard(last) ? last : undefined
}

export const standingFailure = (ctx: StandingContext): ChatFailureView | undefined => {
  if (ctx.status !== 'idle') return undefined
  const end = standingEndRow(ctx)
  if (end !== undefined) {
    const view = failureOfRow(end, ctx)
    return view && !view.isOver ? view : undefined
  }
  if (!ctx.hasSessionFailure || ctx.sessionFailure === null) return undefined
  const key = ctx.sessionFailure
  if (ctx.dismissedId === key) return undefined
  const info: FailureInfo = { kind: ctx.sessionFailure }
  return {
    kind: info.kind,
    sentence: failureSentence(info, ctx.now),
    compacts: info.kind === 'context_full',
    isOver: false,
  }
}

export const failureOfRow = (row: ChatEndRow, ctx: StandingContext): ChatFailureView | undefined => {
  const info = failureFromEnd(row)
  if (info === undefined) return undefined
  const standingEnd = standingEndRow(ctx)
  const stands = standingEnd?.id === row.id
  const dismissed = ctx.dismissedId === row.id
  const limitOver =
    info.kind === 'rate_limited' &&
    info.resetsAt !== undefined &&
    ctx.now > 0 &&
    info.resetsAt * 1000 <= ctx.now
  const fixed = info.kind === 'context_full' && compactedSinceEnd(ctx.rows, row.id)
  const isOver = !stands || dismissed || limitOver || fixed
  const sentence = failureSentence(info, ctx.now)
  const compactionWhy =
    !isOver && info.kind === 'context_full' ? compactionFailureSinceEnd(ctx.rows, row.id) : undefined
  const details = compactionWhy ?? failureDetails(info.kind, sentence, info.details)
  return {
    row: row.id,
    kind: info.kind,
    sentence,
    ...(details === undefined ? {} : { details }),
    compacts: info.kind === 'context_full' && !isOver,
    isOver,
  }
}

export const hidesCompactionReason = (row: ChatNoticeRow, ctx: StandingContext): boolean => {
  if (row.event !== 'compaction_failed') return false
  const standing = standingFailure(ctx)
  if (standing === undefined || standing.kind !== 'context_full' || standing.row === undefined) return false
  for (let i = ctx.rows.length - 1; i >= 0; i--) {
    const candidate = ctx.rows[i]!
    if (candidate.id === standing.row) return false
    if (candidate.id === row.id) return true
  }
  return false
}

export const pressFailure = (sentence: string, rawDetails?: string): PressFailure => {
  const details = clean(rawDetails)
  return details !== undefined && details !== sentence ? { sentence, details } : { sentence }
}

export const refusedSendFailure = (
  failure: HomeGatewayChatFailure | undefined,
  message: string,
  now: number,
): PressFailure => {
  if (failure !== undefined) {
    const kind = failureKind(failure.kind)
    if (kind !== 'unknown') {
      const info: FailureInfo = {
        kind,
        ...(failure.details === undefined ? {} : { details: failure.details }),
        ...(failure.limit === undefined ? {} : { limit: failure.limit }),
        ...(failure.resets_at === undefined ? {} : { resetsAt: failure.resets_at }),
      }
      const sentence = failureSentence(info, now)
      const details = failureDetails(kind, sentence, info.details)
      return details === undefined ? { sentence } : { sentence, details }
    }
    return pressFailure('Could not send', failure.details ?? message)
  }
  return pressFailure('Could not send', message)
}
