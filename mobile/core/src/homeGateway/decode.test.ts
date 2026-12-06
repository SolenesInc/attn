import { describe, expect, it } from 'vitest'
import {
  HomeGatewayAskQuestionKind,
  HomeGatewayAskWhenOp,
  HomeGatewayCheckState,
  HomeGatewaySeedStatus,
  HomeGatewaySessionState,
  HomeGatewayWaitConditionKind,
  HomeGatewayWaitEndCause,
  HomeGatewayWaitWakes,
  HomeGatewayWakeCheckState,
} from './generated'
import { decodeHomeGatewayEvent } from './decode'

const session = { id: 's1', title: 'Fix the build', agent: 'claude', offline: false }

describe('decodeHomeGatewayEvent', () => {
  it('decodes a session state this build does not know as unknown', () => {
    const decoded = decodeHomeGatewayEvent(
      JSON.stringify({
        event: 'sessions',
        sessions: [
          { ...session, state: 'dreaming', mood: 'calm' },
          { ...session, id: 's2', state: 'waiting', waiting_since: '2026-11-02T10:00:00Z' },
        ],
      }),
    )

    expect(decoded).toMatchObject({
      event: 'sessions',
      sessions: [
        { id: 's1', state: HomeGatewaySessionState.Unknown },
        { id: 's2', state: HomeGatewaySessionState.Waiting, waiting_since: new Date('2026-11-02T10:00:00Z') },
      ],
    })
  })

  it('decodes a question kind this build does not know as unknown', () => {
    const decoded = decodeHomeGatewayEvent(
      JSON.stringify({
        event: 'ask',
        ask: {
          id: 'a-1',
          session_id: 's1',
          subject: 'Rank these',
          created_at: '2026-11-02T10:00:00Z',
          parts: [
            { markdown: 'Context.' },
            { question: { key: 'q1', kind: 'rank', prompt: 'Rank these', choices: [{ label: 'A' }] } },
            { question: { key: 'q2', kind: 'one', prompt: 'Pick one', choices: [{ label: 'B' }] } },
          ],
        },
      }),
    )

    expect(decoded).toMatchObject({
      event: 'ask',
      ask: {
        id: 'a-1',
        created_at: new Date('2026-11-02T10:00:00Z'),
        parts: [
          { markdown: 'Context.' },
          { question: { key: 'q1', kind: HomeGatewayAskQuestionKind.Unknown } },
          { question: { key: 'q2', kind: HomeGatewayAskQuestionKind.One } },
        ],
      },
    })
  })

  it('decodes number questions, when conditions, and unknown when operators', () => {
    const decoded = decodeHomeGatewayEvent(
      JSON.stringify({
        event: 'ask',
        ask: {
          id: 'a-2',
          session_id: 's1',
          subject: 'Workers',
          created_at: '2026-11-02T10:00:00Z',
          parts: [
            {
              question: {
                key: 'mode',
                kind: 'one',
                prompt: 'Which mode?',
                choices: [{ label: 'Simple' }, { label: 'Custom' }],
              },
            },
            {
              question: {
                key: 'workers',
                kind: 'number',
                prompt: 'How many workers?',
                choices: [],
                recommended: '4',
                number: { integer: true, min: 1, max: 16 },
                when: [
                  { key: 'mode', op: 'eq', value: 'Custom' },
                  { key: 'mode', op: 'neq', value: 'Simple' },
                  { key: 'mode', op: 'matches', value: '.*' },
                ],
              },
            },
          ],
        },
      }),
    )

    expect(decoded).toMatchObject({
      event: 'ask',
      ask: {
        parts: [
          { question: { key: 'mode', kind: HomeGatewayAskQuestionKind.One } },
          {
            question: {
              key: 'workers',
              kind: HomeGatewayAskQuestionKind.Number,
              number: { integer: true, min: 1, max: 16 },
              when: [
                { key: 'mode', op: HomeGatewayAskWhenOp.Eq, value: 'Custom' },
                { key: 'mode', op: HomeGatewayAskWhenOp.Neq, value: 'Simple' },
                { key: 'mode', op: HomeGatewayAskWhenOp.Unknown, value: '.*' },
              ],
            },
          },
        ],
      },
    })
  })

  it('decodes a seed status and a check state this build does not know as unknown', () => {
    const seed = {
      id: 's-1',
      slug: 'read-seeds',
      title: 'Read seeds',
      claimed: false,
      ready: true,
      waits_for: [],
      state_changed_at: '2026-11-02T10:00:00Z',
    }
    expect(
      decodeHomeGatewayEvent(
        JSON.stringify({
          event: 'garden_seeds',
          seeds: [
            { ...seed, status: 'dormant' },
            { ...seed, id: 's-2', status: 'growing' },
          ],
        }),
      ),
    ).toMatchObject({
      seeds: [
        { id: 's-1', status: HomeGatewaySeedStatus.Unknown },
        { id: 's-2', status: HomeGatewaySeedStatus.Growing },
      ],
    })
    expect(
      decodeHomeGatewayEvent(
        JSON.stringify({
          event: 'seed_detail',
          request_id: 'r1',
          body: '',
          log: [],
          log_total: 0,
          seed: { ...seed, status: 'dormant' },
          children: [{ ...seed, status: 'harvested' }],
          checks: [{ id: 'C1', text: 'Proven', state: 'waived' }],
        }),
      ),
    ).toMatchObject({
      seed: { status: HomeGatewaySeedStatus.Unknown },
      children: [{ status: HomeGatewaySeedStatus.Harvested }],
      checks: [{ id: 'C1', state: HomeGatewayCheckState.Unknown }],
    })
  })

  it("decodes the members of a seed's wait this build does not know as unknown", () => {
    const wait = {
      note: 'Land it when green.',
      deadline: '2026-11-02T18:00:00Z',
      conditions: [
        { kind: 'pull_request', target: 'github.com:o/r#958' },
        { kind: 'calendar', target: 'Friday' },
      ],
      wakes: 'pager',
      check: { state: 'shaky', reason: 'unknown' },
      ended: { at: '2026-11-02T12:00:00Z', cause: 'eclipse' },
    }
    expect(
      decodeHomeGatewayEvent(
        JSON.stringify({
          event: 'garden_seeds',
          seeds: [
            {
              id: 's-1',
              slug: 'land-it',
              title: 'Land it',
              status: 'growing',
              claimed: true,
              ready: false,
              waits_for: [],
              state_changed_at: '2026-11-02T10:00:00Z',
              wait,
            },
          ],
        }),
      ),
    ).toMatchObject({
      seeds: [
        {
          wait: {
            deadline: new Date('2026-11-02T18:00:00Z'),
            conditions: [
              { kind: HomeGatewayWaitConditionKind.PullRequest },
              { kind: HomeGatewayWaitConditionKind.Unknown },
            ],
            wakes: HomeGatewayWaitWakes.Unknown,
            check: { state: HomeGatewayWakeCheckState.Unknown },
            ended: { cause: HomeGatewayWaitEndCause.Unknown },
          },
        },
      ],
    })
  })

  it('skips an event this build does not know', () => {
    expect(decodeHomeGatewayEvent(JSON.stringify({ event: 'terminal_mood', terminal_id: 't1' }))).toBeNull()
  })
})
