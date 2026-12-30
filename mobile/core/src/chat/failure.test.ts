import { describe, expect, it } from 'vitest'
import { HomeGatewayChatFailureKind, type HomeGatewayChatFailure } from '../homeGateway/generated'
import {
  CHOOSE_MODEL_DETAILS,
  failureOfRow,
  failureSentence,
  hidesCompactionReason,
  pressFailure,
  refusedSendFailure,
  standingFailure,
  type ChatFailureKind,
  type StandingContext,
} from './failure'
import type { ChatRow } from './rows'
import type { ChatEndRow, ChatNoticeRow } from './rows.generated'
import { clockOrWeekday, clockTime } from './words'

const noon = new Date(2026, 11, 28, 12, 0).getTime()
const sameDayReset = noon / 1000 + 3600
const nextDayReset = noon / 1000 + 36 * 3600

const endRow = (
  id: string,
  kind: ChatFailureKind,
  extra: Partial<NonNullable<ChatEndRow['failure']>> = {},
): ChatEndRow => ({
  _tag: 'end',
  id,
  entry: 2,
  outcome: 'failed',
  failure: { kind, text: 'raw', steps: [], ...extra },
})

const ctxOf = (rows: ReadonlyArray<ChatRow>, extra: Partial<StandingContext> = {}): StandingContext => ({
  rows,
  status: 'idle',
  sessionFailure: null,
  hasSessionFailure: true,
  dismissedId: null,
  now: noon,
  ...extra,
})

describe('failureSentence', () => {
  it.each([
    ['signed_out', 'You are not signed in. Sign in on your computer.'],
    ['key_refused', 'Your API key was rejected. Replace it on your computer.'],
    ['no_credit', 'Account is out of credit. Choose another model on your computer.'],
    ['overloaded', 'The provider is unavailable right now'],
    ['model_not_offered', 'This model is not available. Choose another model on your computer.'],
    ['context_full', 'This chat is too long for the model'],
    ['agent_exited', 'Agent stopped unexpectedly'],
    ['agent_silent', 'Agent stopped responding'],
    ['not_started', 'Agent did not start'],
    ['attn_failed', 'attn ran into a problem'],
    ['storage_failed', 'attn could not read or save this chat'],
    ['unknown', 'Something went wrong'],
  ] as const)('formats %s', (kind, expected) => {
    expect(failureSentence({ kind }, noon)).toBe(expected)
  })

  it('uses the choose-a-model sentence when model_not_offered has the choose-model detail', () => {
    expect(failureSentence({ kind: 'model_not_offered', details: CHOOSE_MODEL_DETAILS }, noon)).toBe(
      'Choose a model for this chat on your computer.',
    )
  })

  it('formats rate_limited with same-day clock, other-day weekday, no reset time, and default limit name', () => {
    expect(
      failureSentence({ kind: 'rate_limited', limit: 'Five-hour limit', resetsAt: sameDayReset }, noon),
    ).toBe(
      `Five-hour limit reached until ${clockTime(sameDayReset * 1000)}. Choose another model on your computer.`,
    )
    expect(
      failureSentence({ kind: 'rate_limited', limit: 'Weekly limit', resetsAt: nextDayReset }, noon),
    ).toBe(
      `Weekly limit reached until ${clockOrWeekday(nextDayReset * 1000, noon)}. Choose another model on your computer.`,
    )
    expect(failureSentence({ kind: 'rate_limited' }, noon)).toBe(
      'Usage limit reached. Choose another model on your computer.',
    )
  })
})

describe('failureOfRow and standingFailure', () => {
  it('returns undefined for interrupted turns', () => {
    const end: ChatEndRow = { _tag: 'end', id: 'end/1', entry: 2, outcome: 'interrupted' }
    expect(failureOfRow(end, ctxOf([end]))).toBeUndefined()
  })

  it('marks the latest failed end row as standing when session.failure matches and folds it once cleared', () => {
    const first = endRow('end/1', 'overloaded', { details: '503' })
    const second = endRow('end/2', 'signed_out', { details: 'token expired' })
    const active = ctxOf([first, second], { sessionFailure: 'signed_out' })
    expect(failureOfRow(first, active)?.isOver).toBe(true)
    expect(failureOfRow(second, active)).toEqual({
      row: 'end/2',
      kind: 'signed_out',
      sentence: 'You are not signed in. Sign in on your computer.',
      details: 'token expired',
      compacts: false,
      isOver: false,
    })
    expect(standingFailure(active)?.row).toBe('end/2')

    const dismissed = ctxOf([first, second], { sessionFailure: null })
    expect(failureOfRow(second, dismissed)?.isOver).toBe(true)
    expect(standingFailure(dismissed)).toBeUndefined()
  })

  it('supports pre-api-58 homes with local dismiss and pre-api-45 end rows', () => {
    const oldRateLimit: ChatEndRow = {
      _tag: 'end',
      id: 'end/1',
      entry: 2,
      outcome: 'failed',
      reason: 'rate_limited',
      rateLimit: { name: 'Five-hour limit', resetsAt: sameDayReset },
    }
    const standing = ctxOf([oldRateLimit], { hasSessionFailure: false })
    expect(failureOfRow(oldRateLimit, standing)).toMatchObject({
      kind: 'rate_limited',
      sentence: `Five-hour limit reached until ${clockTime(sameDayReset * 1000)}. Choose another model on your computer.`,
      isOver: false,
    })
    const dismissed = ctxOf([oldRateLimit], { hasSessionFailure: false, dismissedId: 'end/1' })
    expect(failureOfRow(oldRateLimit, dismissed)?.isOver).toBe(true)
  })

  it('folds expired rate_limited failures once the reset time passes', () => {
    const end = endRow('end/1', 'rate_limited', { limit: 'Five-hour limit', resets_at: sameDayReset })
    const after = ctxOf([end], { sessionFailure: 'rate_limited', now: sameDayReset * 1000 })
    expect(failureOfRow(end, after)?.isOver).toBe(true)
    expect(standingFailure(after)).toBeUndefined()
  })

  it('folds context_full after compaction and carries compaction_failed details while hiding its notice', () => {
    const end = endRow('end/1', 'context_full', { details: 'prompt too long' })
    const failedCompaction: ChatNoticeRow = {
      _tag: 'notice',
      id: 'notice/1',
      entry: 3,
      event: 'compaction_failed',
      text: 'Compaction failed: not enough tokens left',
    }
    const ctxFailed = ctxOf([end, failedCompaction], { sessionFailure: 'context_full' })
    expect(failureOfRow(end, ctxFailed)).toEqual({
      row: 'end/1',
      kind: 'context_full',
      sentence: 'This chat is too long for the model',
      details: 'not enough tokens left',
      compacts: true,
      isOver: false,
    })
    expect(hidesCompactionReason(failedCompaction, ctxFailed)).toBe(true)

    const compacted: ChatNoticeRow = {
      _tag: 'notice',
      id: 'notice/2',
      entry: 4,
      event: 'compacted',
      text: 'Compacted',
    }
    const ctxCompacted = ctxOf([end, compacted], { sessionFailure: 'context_full' })
    expect(failureOfRow(end, ctxCompacted)?.isOver).toBe(true)
    expect(failureOfRow(end, ctxCompacted)?.compacts).toBe(false)
  })

  it('produces a standing failure without an end row for storage_failed', () => {
    const ctx = ctxOf([], { sessionFailure: 'storage_failed' })
    expect(standingFailure(ctx)).toEqual({
      kind: 'storage_failed',
      sentence: 'attn could not read or save this chat',
      compacts: false,
      isOver: false,
    })
  })
})

describe('refusedSendFailure and pressFailure', () => {
  it('uses the failure sentence for structured api-58 send refusals and falls back to Could not send', () => {
    const chooseModel: HomeGatewayChatFailure = {
      kind: HomeGatewayChatFailureKind.ModelNotOffered,
      text: CHOOSE_MODEL_DETAILS,
      details: CHOOSE_MODEL_DETAILS,
      steps: [],
    }
    expect(refusedSendFailure(chooseModel, CHOOSE_MODEL_DETAILS, noon)).toEqual({
      sentence: 'Choose a model for this chat on your computer.',
    })

    const rateLimited: HomeGatewayChatFailure = {
      kind: HomeGatewayChatFailureKind.RateLimited,
      text: 'Limit reached',
      details: 'OpenCode Go returned 429',
      limit: 'Five-hour limit',
      resets_at: sameDayReset,
      steps: [],
    }
    expect(refusedSendFailure(rateLimited, 'Limit reached', noon)).toEqual({
      sentence: `Five-hour limit reached until ${clockTime(sameDayReset * 1000)}. Choose another model on your computer.`,
      details: 'OpenCode Go returned 429',
    })

    const unknown: HomeGatewayChatFailure = {
      kind: HomeGatewayChatFailureKind.Unknown,
      text: 'Oops',
      details: 'socket closed',
      steps: [],
    }
    expect(refusedSendFailure(unknown, 'Oops', noon)).toEqual({
      sentence: 'Could not send',
      details: 'socket closed',
    })

    expect(refusedSendFailure(undefined, 'session closed', noon)).toEqual({
      sentence: 'Could not send',
      details: 'session closed',
    })
    expect(pressFailure('Could not stop', 'Could not stop')).toEqual({ sentence: 'Could not stop' })
  })
})
