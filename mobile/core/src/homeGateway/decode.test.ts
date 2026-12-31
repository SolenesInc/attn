import { describe, expect, it } from 'vitest'
import {
  HomeGatewayAskCommandRunState,
  HomeGatewayAskQuestionKind,
  HomeGatewayAskWhenOp,
  HomeGatewayChatAgentStatus,
  HomeGatewayChatFailureKind,
  HomeGatewayChatFailureStep,
  HomeGatewayCheckState,
  HomeGatewayPushBellScope,
  HomeGatewayPushLevel,
  HomeGatewaySeedStatus,
  HomeGatewaySessionKind,
  HomeGatewaySessionState,
  HomeGatewayWaitConditionKind,
  HomeGatewayWaitEndCause,
  HomeGatewayWaitWakes,
  HomeGatewayWakeCheckState,
} from './generated'
import { decodeHomeGatewayEvent } from './decode'

const session = { id: 's1', title: 'Fix the build', agent: 'claude', offline: false }

describe('decodeHomeGatewayEvent', () => {
  it('decodes a session state and kind this build does not know as unknown', () => {
    const decoded = decodeHomeGatewayEvent(
      JSON.stringify({
        event: 'sessions',
        sessions: [
          { ...session, state: 'dreaming', mood: 'calm' },
          { ...session, id: 's2', state: 'waiting', waiting_since: '2026-11-02T10:00:00Z' },
          { ...session, id: 's3', state: 'idle', kind: 'chat' },
          { ...session, id: 's4', state: 'idle', kind: 'canvas' },
        ],
        for_bots: [{ ...session, id: 'w1', state: 'dreaming', kind: 'canvas' }],
      }),
    )

    expect(decoded).toMatchObject({
      event: 'sessions',
      sessions: [
        { id: 's1', state: HomeGatewaySessionState.Unknown },
        { id: 's2', state: HomeGatewaySessionState.Waiting, waiting_since: new Date('2026-11-02T10:00:00Z') },
        { id: 's3', kind: HomeGatewaySessionKind.Chat },
        { id: 's4', kind: HomeGatewaySessionKind.Unknown },
      ],
      for_bots: [{ id: 'w1', state: HomeGatewaySessionState.Unknown, kind: HomeGatewaySessionKind.Unknown }],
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

  it('decodes a run state this build does not know as unknown', () => {
    const decoded = decodeHomeGatewayEvent(
      JSON.stringify({
        event: 'ask',
        ask: {
          id: 'a-1',
          session_id: 's1',
          subject: 'Run the checks',
          created_at: '2026-11-02T10:00:00Z',
          parts: [{ markdown: '```bash\nmake check\n```' }],
          command_blocks: [
            {
              index: 1,
              machine: 'far',
              path: '/srv/shop',
              runs: [
                { run: 1, machine: 'far', state: 'ended', exit_code: 0, duration_ms: 1200 },
                { run: 2, machine: 'far', state: 'paused' },
              ],
            },
          ],
        },
      }),
    )

    expect(decoded).toMatchObject({
      event: 'ask',
      ask: {
        command_blocks: [
          {
            index: 1,
            runs: [
              { run: 1, state: HomeGatewayAskCommandRunState.Ended, exit_code: 0 },
              { run: 2, state: HomeGatewayAskCommandRunState.Unknown },
            ],
          },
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

  it('decodes push_prefs on welcome and updates, push_bell on sessions, result events, and unknown push enums', () => {
    const welcome = decodeHomeGatewayEvent(
      JSON.stringify({
        event: 'welcome',
        api: 16,
        home_name: 'Mac',
        profile: { id: 'p1', name: 'personal' },
        push_prefs: {
          default_level: 'attention',
          paused: true,
          paused_until: '2026-12-07T16:00:00Z',
        },
      }),
    )
    expect(welcome).toMatchObject({
      event: 'welcome',
      push_prefs: {
        default_level: HomeGatewayPushLevel.Attention,
        paused: true,
        paused_until: new Date('2026-12-07T16:00:00Z'),
      },
    })

    const sessions = decodeHomeGatewayEvent(
      JSON.stringify({
        event: 'sessions',
        sessions: [
          {
            ...session,
            state: 'working',
            push_bell: { level: 'none', scope: 'phone', until: '2026-12-07T17:00:00Z' },
          },
          {
            ...session,
            id: 's2',
            state: 'idle',
            push_bell: { level: 'urgent', scope: 'workspace' },
          },
        ],
      }),
    )
    expect(sessions).toMatchObject({
      event: 'sessions',
      sessions: [
        {
          id: 's1',
          push_bell: {
            level: HomeGatewayPushLevel.None,
            scope: HomeGatewayPushBellScope.Phone,
            until: new Date('2026-12-07T17:00:00Z'),
          },
        },
        {
          id: 's2',
          push_bell: {
            level: HomeGatewayPushLevel.Unknown,
            scope: HomeGatewayPushBellScope.Unknown,
          },
        },
      ],
    })

    expect(
      decodeHomeGatewayEvent(
        JSON.stringify({
          event: 'push_prefs',
          push_prefs: { default_level: 'future_level', paused: false },
        }),
      ),
    ).toMatchObject({
      event: 'push_prefs',
      push_prefs: { default_level: HomeGatewayPushLevel.Unknown, paused: false },
    })

    expect(
      decodeHomeGatewayEvent(
        JSON.stringify({ event: 'push_bell_set_result', request_id: 'r1', session_id: 's1' }),
      ),
    ).toMatchObject({ event: 'push_bell_set_result', request_id: 'r1', session_id: 's1' })
    expect(
      decodeHomeGatewayEvent(
        JSON.stringify({
          event: 'push_bell_clear_result',
          request_id: 'r2',
          session_id: 's1',
          error: 'gone',
        }),
      ),
    ).toMatchObject({ event: 'push_bell_clear_result', request_id: 'r2', session_id: 's1', error: 'gone' })
    expect(
      decodeHomeGatewayEvent(JSON.stringify({ event: 'push_prefs_set_result', request_id: 'r3' })),
    ).toMatchObject({ event: 'push_prefs_set_result', request_id: 'r3' })
  })

  it('decodes optional gone on ask_answer_result', () => {
    expect(
      decodeHomeGatewayEvent(
        JSON.stringify({
          event: 'ask_answer_result',
          request_id: 'r-gone',
          ask_id: 'a-1',
          error: 'this ask was already answered or withdrawn',
          gone: true,
        }),
      ),
    ).toMatchObject({
      event: 'ask_answer_result',
      request_id: 'r-gone',
      ask_id: 'a-1',
      error: 'this ask was already answered or withdrawn',
      gone: true,
    })

    const ok = decodeHomeGatewayEvent(
      JSON.stringify({ event: 'ask_answer_result', request_id: 'r-ok', ask_id: 'a-1' }),
    )
    expect(ok).toEqual({ event: 'ask_answer_result', request_id: 'r-ok', ask_id: 'a-1' })
  })

  it('decodes seed_body_chunk and seed_body_mismatch events', () => {
    expect(
      decodeHomeGatewayEvent(
        JSON.stringify({
          event: 'seed_body_chunk',
          request_id: 'r-chunk',
          seed_id: 's-1',
          offset: 0,
          size: 5,
          body_sha256: 'abc123',
          data_base64: 'aGVsbG8=',
        }),
      ),
    ).toEqual({
      event: 'seed_body_chunk',
      request_id: 'r-chunk',
      seed_id: 's-1',
      offset: 0,
      size: 5,
      body_sha256: 'abc123',
      data_base64: 'aGVsbG8=',
    })

    expect(
      decodeHomeGatewayEvent(
        JSON.stringify({
          event: 'seed_body_mismatch',
          request_id: 'r-mismatch',
          seed_id: 's-1',
          body_sha256: 'def456',
          size: 42,
        }),
      ),
    ).toEqual({
      event: 'seed_body_mismatch',
      request_id: 'r-mismatch',
      seed_id: 's-1',
      body_sha256: 'def456',
      size: 42,
    })
  })

  it('decodes unknown session failure and submit_result failure kinds as unknown', () => {
    const sessions = decodeHomeGatewayEvent(
      JSON.stringify({
        event: 'sessions',
        sessions: [
          { ...session, state: 'idle', failure: 'signed_out', pick_failure: 'switch_failed' },
          { ...session, id: 's2', state: 'idle', failure: 'future_failure', pick_failure: 'future_pick' },
        ],
        for_bots: [{ ...session, id: 'w1', state: 'idle', failure: 'future_failure' }],
      }),
    )
    expect(sessions).toMatchObject({
      event: 'sessions',
      sessions: [
        {
          id: 's1',
          failure: HomeGatewayChatFailureKind.SignedOut,
          pick_failure: HomeGatewayChatFailureKind.SwitchFailed,
        },
        {
          id: 's2',
          failure: HomeGatewayChatFailureKind.Unknown,
          pick_failure: HomeGatewayChatFailureKind.Unknown,
        },
      ],
      for_bots: [{ id: 'w1', failure: HomeGatewayChatFailureKind.Unknown }],
    })

    const submit = decodeHomeGatewayEvent(
      JSON.stringify({
        event: 'submit_result',
        request_id: 'r-fail',
        delivered: false,
        message: 'Could not start.',
        failure: {
          kind: 'future_failure',
          text: 'Something new happened',
          details: 'raw',
          steps: ['retry', 'future_step'],
        },
      }),
    )
    expect(submit).toMatchObject({
      event: 'submit_result',
      request_id: 'r-fail',
      delivered: false,
      failure: {
        kind: HomeGatewayChatFailureKind.Unknown,
        text: 'Something new happened',
        details: 'raw',
        steps: [HomeGatewayChatFailureStep.Retry, HomeGatewayChatFailureStep.Unknown],
      },
    })
  })

  it('dispatches harness_logo_result replies', () => {
    const reply = decodeHomeGatewayEvent(
      JSON.stringify({
        event: 'harness_logo_result',
        request_id: 'r-logo',
        hash: 'abcdef0123456789',
        png_base64: 'iVBORw0KGgo=',
      }),
    )
    expect(reply).toMatchObject({
      event: 'harness_logo_result',
      request_id: 'r-logo',
      hash: 'abcdef0123456789',
      png_base64: 'iVBORw0KGgo=',
    })
  })

  it('reads the models of a chat, with a state it does not know as unknown', () => {
    const groups = [{ models: [{ id: 'opus', name: 'Opus 5.6', efforts: ['low', 'high'], more: true }] }]
    const read = { event: 'chat_models_result', request_id: 'r-models', machine: 'studio', agent: 'claude' }
    expect(decodeHomeGatewayEvent(JSON.stringify({ ...read, status: 'ready', groups }))).toMatchObject({
      status: HomeGatewayChatAgentStatus.Ready,
      groups,
    })
    expect(decodeHomeGatewayEvent(JSON.stringify({ ...read, status: 'asleep' }))).toMatchObject({
      machine: 'studio',
      status: HomeGatewayChatAgentStatus.Unknown,
    })
    const refused = { event: 'chat_models_result', request_id: 'r-models', error: 'no such chat' }
    expect(decodeHomeGatewayEvent(JSON.stringify(refused))).toMatchObject({ error: 'no such chat' })
  })

  it('skips an event this build does not know', () => {
    expect(decodeHomeGatewayEvent(JSON.stringify({ event: 'terminal_mood', terminal_id: 't1' }))).toBeNull()
  })
})
