import { describe, expect, it } from 'vitest'
import { isFailed } from '../queue'
import {
  CHOOSE_MODEL_DETAILS,
  failureOfRow,
  failureSentence,
  hiddenCompactionNotices,
  pickFailureOf,
  pressFailure,
  refusedSendFailure,
  standingFailure,
  type ChatFailureKind,
  type FailureInfo,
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
    ['switch_failed', 'Could not switch the model'],
    ['mode_failed', 'Could not change the mode'],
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
  it('returns undefined for interrupted turns and normalizes unknown courier failure kinds', () => {
    const end: ChatEndRow = { _tag: 'end', id: 'end/1', entry: 2, outcome: 'interrupted' }
    expect(failureOfRow(end, ctxOf([end]))).toBeUndefined()

    const futureKind: ChatEndRow = {
      _tag: 'end',
      id: 'end/future',
      entry: 3,
      outcome: 'failed',
      failure: {
        kind: 'future_failure_kind' as ChatFailureKind,
        text: 'raw',
        details: 'Something went wrong',
        steps: [],
      },
    }
    expect(failureOfRow(futureKind, ctxOf([futureKind], { sessionFailure: 'unknown' }))).toEqual({
      row: 'end/future',
      kind: 'unknown',
      sentence: 'Something went wrong',
      compacts: false,
      isOver: false,
      marksChat: true,
    })
  })

  it('marks the latest failed end row as standing when session.failure matches and folds it when cleared, working, or mismatched', () => {
    const first = endRow('end/1', 'overloaded', { details: '503' })
    const second = endRow('end/2', 'signed_out', { details: 'token expired' })
    const active = ctxOf([first, second], { sessionFailure: 'signed_out' })
    expect(failureOfRow(first, active)?.isOver).toBe(true)
    expect(failureOfRow(first, active)?.marksChat).toBe(false)
    expect(failureOfRow(second, active)).toEqual({
      row: 'end/2',
      kind: 'signed_out',
      sentence: 'You are not signed in. Sign in on your computer.',
      details: 'token expired',
      compacts: false,
      isOver: false,
      marksChat: true,
    })
    expect(standingFailure(active)?.row).toBe('end/2')

    const workingApi58 = ctxOf([first, second], { status: 'working', sessionFailure: 'signed_out' })
    expect(failureOfRow(second, workingApi58)?.isOver).toBe(true)
    const workingPre58 = ctxOf([first, second], { status: 'working', hasSessionFailure: false })
    expect(failureOfRow(second, workingPre58)?.isOver).toBe(true)

    const mismatched = ctxOf([first, second], { sessionFailure: 'overloaded' })
    expect(failureOfRow(second, mismatched)?.isOver).toBe(true)
    expect(standingFailure(mismatched)).toMatchObject({ kind: 'overloaded', marksChat: true })
    expect(standingFailure(mismatched)?.row).toBeUndefined()

    const dismissed = ctxOf([first, second], { sessionFailure: null })
    expect(failureOfRow(second, dismissed)?.isOver).toBe(true)
    expect(failureOfRow(second, dismissed)?.marksChat).toBe(false)
    expect(standingFailure(dismissed)).toBeUndefined()
  })

  it('supports pre-api-58 homes with local dismiss, folds historical failures after later turns, and handles pre-api-45 end rows', () => {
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
      marksChat: false,
    })
    const dismissed = ctxOf([oldRateLimit], { hasSessionFailure: false, dismissedId: 'end/1' })
    expect(failureOfRow(oldRateLimit, dismissed)?.isOver).toBe(true)

    const laterUser: ChatRow = { _tag: 'user', id: 'u/2', entry: 3, text: 'Try again' }
    const afterTurn = ctxOf([oldRateLimit, laterUser], { hasSessionFailure: false })
    expect(failureOfRow(oldRateLimit, afterTurn)?.isOver).toBe(true)
    expect(standingFailure(afterTurn)).toBeUndefined()
  })

  it('folds expired rate_limited failures once the reset time passes while keeping marksChat', () => {
    const end = endRow('end/1', 'rate_limited', { limit: 'Five-hour limit', resets_at: sameDayReset })
    const after = ctxOf([end], { sessionFailure: 'rate_limited', now: sameDayReset * 1000 })
    expect(failureOfRow(end, after)).toMatchObject({ isOver: true, marksChat: true })
    expect(standingFailure(after)).toBeUndefined()
  })

  it('folds context_full after compaction, carries compaction_failed details, and hides only notices after the failure', () => {
    const earlierFailed: ChatNoticeRow = {
      _tag: 'notice',
      id: 'notice/earlier',
      entry: 1,
      event: 'compaction_failed',
      text: 'Compaction failed: earlier timeout',
    }
    const end = endRow('end/1', 'context_full', { details: 'prompt too long' })
    const failedCompaction: ChatNoticeRow = {
      _tag: 'notice',
      id: 'notice/1',
      entry: 3,
      event: 'compaction_failed',
      text: 'Compaction failed: not enough tokens left',
    }
    const ctxFailed = ctxOf([earlierFailed, end, failedCompaction], { sessionFailure: 'context_full' })
    const standing = standingFailure(ctxFailed)
    expect(failureOfRow(end, ctxFailed)).toEqual({
      row: 'end/1',
      kind: 'context_full',
      sentence: 'This chat is too long for the model',
      details: 'not enough tokens left',
      compacts: true,
      isOver: false,
      marksChat: true,
    })
    const hidden = hiddenCompactionNotices(ctxFailed.rows, standing)
    expect(hidden?.has('notice/1')).toBe(true)
    expect(hidden?.has('notice/earlier')).toBe(false)

    const compacted: ChatNoticeRow = {
      _tag: 'notice',
      id: 'notice/2',
      entry: 4,
      event: 'compacted',
      text: 'Compacted',
    }
    const ctxCompacted = ctxOf([earlierFailed, end, failedCompaction, compacted], {
      sessionFailure: 'context_full',
    })
    expect(failureOfRow(end, ctxCompacted)).toMatchObject({
      isOver: true,
      compacts: false,
      details: 'prompt too long',
    })
    expect(hiddenCompactionNotices(ctxCompacted.rows, standingFailure(ctxCompacted))).toBeUndefined()
  })

  it('produces a standing failure without an end row for storage_failed even while working or state is missing', () => {
    for (const status of ['idle', 'working', undefined] as const) {
      const ctx = ctxOf([], { status, sessionFailure: 'storage_failed' })
      expect(standingFailure(ctx)).toEqual({
        kind: 'storage_failed',
        sentence: 'attn could not read or save this chat',
        compacts: false,
        isOver: false,
        marksChat: true,
      })
    }
  })

  it('marks only idle and waiting sessions as failed for run or pick failures', () => {
    expect(isFailed({ state: 'idle', failure: 'signed_out', pickFailure: null })).toBe(true)
    expect(isFailed({ state: 'waiting', failure: 'signed_out', pickFailure: null })).toBe(true)
    expect(isFailed({ state: 'working', failure: 'signed_out', pickFailure: null })).toBe(false)
    expect(isFailed({ state: 'needs_approval', failure: 'signed_out', pickFailure: null })).toBe(false)
    expect(isFailed({ state: 'idle', failure: null, pickFailure: 'switch_failed' })).toBe(true)
    expect(isFailed({ state: 'waiting', failure: null, pickFailure: 'mode_failed' })).toBe(true)
    expect(isFailed({ state: 'working', failure: null, pickFailure: 'switch_failed' })).toBe(false)
    expect(isFailed({ state: 'needs_approval', failure: null, pickFailure: 'mode_failed' })).toBe(false)
    expect(isFailed({ state: 'idle', failure: null, pickFailure: null })).toBe(false)
  })

  it('formats ChatState.pick_failure for switch_failed, mode_failed, and unknown kinds', () => {
    expect(pickFailureOf(undefined)).toBeUndefined()
    expect(
      pickFailureOf({
        kind: 'switch_failed',
        text: 'Could not switch the model',
        details: 'model foo not offered',
        steps: [],
      }),
    ).toEqual({
      row: 'pick/switch_failed',
      kind: 'switch_failed',
      sentence: 'Could not switch the model',
      details: 'model foo not offered',
      compacts: false,
      isOver: false,
      marksChat: true,
    })
    expect(
      pickFailureOf({
        kind: 'mode_failed',
        text: 'Could not change the mode',
        details: 'Could not change the mode',
        steps: [],
      }),
    ).toEqual({
      row: 'pick/mode_failed',
      kind: 'mode_failed',
      sentence: 'Could not change the mode',
      compacts: false,
      isOver: false,
      marksChat: true,
    })
    expect(
      pickFailureOf({
        kind: 'future_pick_kind' as ChatFailureKind,
        text: 'raw',
        details: '  rpc rejected  ',
        steps: [],
      }),
    ).toEqual({
      row: 'pick/unknown',
      kind: 'unknown',
      sentence: 'Something went wrong',
      details: 'rpc rejected',
      compacts: false,
      isOver: false,
      marksChat: true,
    })
  })
})

describe('refusedSendFailure and pressFailure', () => {
  it('uses the failure sentence for structured api-58 send refusals and falls back to the given label', () => {
    const chooseModel: FailureInfo = {
      kind: 'model_not_offered',
      details: CHOOSE_MODEL_DETAILS,
    }
    expect(refusedSendFailure(chooseModel, CHOOSE_MODEL_DETAILS, noon)).toEqual({
      sentence: 'Choose a model for this chat on your computer.',
    })

    const rateLimited: FailureInfo = {
      kind: 'rate_limited',
      details: 'OpenCode Go returned 429',
      limit: 'Five-hour limit',
      resetsAt: sameDayReset,
    }
    expect(refusedSendFailure(rateLimited, 'Limit reached', noon)).toEqual({
      sentence: `Five-hour limit reached until ${clockTime(sameDayReset * 1000)}. Choose another model on your computer.`,
      details: 'OpenCode Go returned 429',
    })

    const unknown: FailureInfo = {
      kind: 'unknown',
      details: 'socket closed',
    }
    expect(refusedSendFailure(unknown, 'Oops', noon)).toEqual({
      sentence: 'Could not send',
      details: 'socket closed',
    })
    expect(refusedSendFailure(unknown, 'Oops', noon, 'Could not go back')).toEqual({
      sentence: 'Could not go back',
      details: 'socket closed',
    })

    expect(refusedSendFailure(undefined, 'session closed', noon)).toEqual({
      sentence: 'Could not send',
      details: 'session closed',
    })
    expect(pressFailure('Could not stop', 'Could not stop')).toEqual({ sentence: 'Could not stop' })
  })
})
