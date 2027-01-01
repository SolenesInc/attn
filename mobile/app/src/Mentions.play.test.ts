import { Locator } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import type { PhoneAsk } from 'attn-phone-core/asks/ask'
import type { ChatRow } from 'attn-phone-core/chat/rows'
import { homeReferencesApi } from 'attn-phone-core/link'
import type { QueueSession } from 'attn-phone-core/queue'
import { Effect } from 'effect'
import { now, personal, phone, role, seed, session, testId, type World } from './world'

const chat: QueueSession = { ...session('chat', 'Atlas', 'idle'), kind: 'chat' }

const heron = '9d4e1b7a-3c52-4f80-a6e9-5b2c8d0f1a37'
const reviewer = '1b2c3d4e-5f60-4718-8a9b-0c1d2e3f4a5b'
const stranger = 'ffffffff-0000-4000-8000-000000000000'

const agents: ReadonlyArray<QueueSession> = [
  chat,
  { ...session(heron, 'Fix the total', 'working'), kind: 'chat' },
  { ...session('ledger-chat', 'Ledger', 'waiting'), kind: 'chat', bot: 'b-4m2k8p' },
]

const answers = (w: World, text: string, streaming = false) => {
  const rows: ReadonlyArray<ChatRow> = [
    { _tag: 'user', id: 'u', entry: 1, at: now, text: 'Where is everything?' },
    { _tag: 'assistant', id: 'a', text, ...(streaming ? { streaming } : {}) },
    { _tag: 'turn', id: 't', entry: 1, at: now, ms: 1_000 },
  ]
  return w.showChat({
    status: { _tag: 'Live' },
    state: { status: 'idle' },
    rows,
    older: { more: false, reading: false },
    unfolded: new Map(),
    waiting: { calls: [], known: true },
  })
}

const says = (w: World, text: string) =>
  Effect.gen(function* () {
    yield* answers(w, text)
    const feed = testId('chat-feed')
    yield* w.fire(feed, 'layout', { layout: { x: 0, y: 0, width: 390, height: 2000 } })
    yield* w.fire(feed, 'contentSizeChange', { width: 390, height: 2000 })
  })

const inChat = <E>(text: string, body: (w: World) => Effect.Effect<void, E, any>, api = 37) =>
  phone({ pairings: [personal] }, (w) =>
    Effect.gen(function* () {
      yield* w.home(personal).welcome(api)
      yield* w.home(personal).sessions(agents)
      yield* w.home(personal).garden([seed('s-4n8r2k', 'Fix the rounding', { status: 'growing' })])
      yield* w.press(Locator.text('Atlas'))
      yield* says(w, text)
      yield* body(w)
    }),
  )

const link = (words: string) => role('link', words)

const marked = (words: string, state: string): Locator.Locator => ({
  description: `${words} marked ${state}`,
  all: (root) =>
    link(words)
      .all(root)
      .filter((found) =>
        Locator.elements(found).some(
          (node) => node !== found && node.props?.['accessibilityLabel'] === state,
        ),
      ),
})

const answerSeeds = (
  w: World,
  seeds: ReadonlyArray<{ readonly id: string; readonly slug?: string; readonly status: string }>,
) =>
  w.replyTo(w.home(personal).request('seed_lookup'), {
    event: 'seed_lookup_result',
    seeds,
    resolved_slugs: seeds.flatMap(({ id, slug }) => (slug === undefined ? [] : [{ slug, seed_id: id }])),
  })

const answerSessions = (w: World, closed: ReadonlyArray<string>, workers?: ReadonlyArray<object>) =>
  w.replyTo(w.home(personal).request('sessions_closed'), {
    event: 'sessions_closed_result',
    closed,
    ...(workers && { workers }),
  })

describe('a mention in a chat', () => {
  it.effect('shows the state of each seed, agent and bot, linked or written as a bare id', () =>
    inChat(
      [
        `[Heron](attn://session/${heron}) works on [the total](attn://seed/s-4n8r2k).`,
        `[Ledger](attn://bot/b-4m2k8p) asks, and I closed [the reviewer](attn://session/${reviewer}).`,
        `[The old export](attn://seed/s-0d0d0d) is done. By id: s-4n8r2k and ${heron}.`,
      ].join('\n\n'),
      (w) =>
        Effect.gen(function* () {
          yield* w.expect(link('the reviewer')).toBeAbsent()
          yield* answerSeeds(w, [{ id: 's-0d0d0d', status: 'harvested' }])
          yield* answerSessions(w, [reviewer])
          const marks = {
            Heron: 'Working',
            'the total': 'Growing',
            Ledger: 'Waiting',
            'the reviewer': 'Closed',
            'The old export': 'Harvested',
            's-4n8r2k': 'Growing',
            [heron]: 'Working',
          }
          for (const [words, mark] of Object.entries(marks)) yield* w.expect(marked(words, mark)).toExist()

          yield* w.home(personal).garden([seed('s-4n8r2k', 'Fix the rounding', { status: 'parked' })])
          yield* w.home(personal).sessions(agents.filter(({ id }) => id !== heron))
          yield* w.expect(marked('the total', 'Parked')).toExist()
          yield* answerSessions(w, [heron])
          yield* w.expect(marked('Heron', 'Closed')).toExist()
          assert.deepStrictEqual(
            w.sent('sessions_closed').map(({ command }) => command['ids']),
            [[reviewer], [heron]],
          )
          assert.strictEqual(w.sent('seed_lookup').length, 1)
        }),
    ),
  )

  it.effect('marks and opens an id that is the whole text of inline code', () =>
    inChat(
      `I planted \`fix-the-rounding\` (\`s-4n8r2k\`), and \`${heron}\` works on it. \`${reviewer}\` closed.`,
      (w) =>
        Effect.gen(function* () {
          yield* answerSessions(w, [reviewer])
          yield* w.expect(marked('s-4n8r2k', 'Growing')).toExist()
          yield* w.expect(marked(heron, 'Working')).toExist()
          yield* w.expect(marked(reviewer, 'Closed')).toExist()
          yield* w.expect(role('link')).toHaveCount(3)
          yield* w.press(link('s-4n8r2k'))
          assert.strictEqual(w.home(personal).request('seed_get').command['seed_id'], 's-4n8r2k')
          yield* w.press(role('button', /^‹/))
          yield* w.press(link(heron))
          assert.strictEqual(w.chats().at(-1)?.sessionId, heron)
        }),
    ),
  )

  it.effect('opens the seed of a closed worker', () =>
    inChat(`[The reviewer](attn://session/${reviewer}) is done.`, (w) =>
      Effect.gen(function* () {
        yield* answerSessions(w, [reviewer], [{ id: reviewer, worker_seed: 's-1' }])
        yield* w.press(link('The reviewer'))
        assert.strictEqual(w.home(personal).request('seed_get').command['seed_id'], 's-1')
      }),
    ),
  )

  it.effect('keeps other code as code', () =>
    inChat(
      [
        `Run \`attn seed show s-4n8r2k\` or \`s-4n8r2k --json\`, not \`s-000000\` or \`${stranger}\`.`,
        `\`\`\`\ns-4n8r2k\n\`\`\``,
      ].join('\n\n'),
      (w) =>
        Effect.gen(function* () {
          yield* w.expect(role('link')).toBeAbsent()
          yield* answerSeeds(w, [])
          yield* answerSessions(w, [])
          yield* w.expect(role('link')).toBeAbsent()
          const said = (yield* w.texts(testId('chat-answer'))).join('\n')
          for (const code of ['attn seed show s-4n8r2k', 's-4n8r2k --json', 's-000000', stranger])
            assert.include(said, code)
        }),
    ),
  )

  it.effect('asks nothing about an address that is still being written', () =>
    inChat('[The old export](attn://seed/s-0d0', (w) =>
      Effect.gen(function* () {
        assert.deepStrictEqual(w.sent('seed_lookup'), [])
        yield* answers(w, '[The old export](attn://seed/s-0d0d0d)')
        assert.deepStrictEqual(
          w.sent('seed_lookup').map(({ command }) => command['ids']),
          [['s-0d0d0d']],
        )
      }),
    ),
  )

  it.effect('reads as plain words when the home knows no such thing', () =>
    inChat(
      `[An old bug](attn://seed/s-000000), [Nobody](attn://session/${stranger}), [No bot](attn://bot/b-000000), s-curves.`,
      (w) =>
        Effect.gen(function* () {
          yield* answerSeeds(w, [])
          yield* answerSessions(w, [])
          yield* w.expect(role('link')).toBeAbsent()
          assert.include((yield* w.texts(testId('chat-answer')))[0], 'An old bug, Nobody, No bot, s-curves.')
        }),
    ),
  )

  it.effect('opens the seed, the agent or the bot’s chat inside the app', () =>
    inChat(
      `[Heron](attn://session/${heron}), [the total](attn://seed/s-4n8r2k), [Ledger](attn://bot/b-4m2k8p), [the reviewer](attn://session/${reviewer})`,
      (w) =>
        Effect.gen(function* () {
          yield* answerSessions(w, [reviewer])
          yield* w.press(link('the total'))
          assert.strictEqual(w.home(personal).request('seed_get').command['seed_id'], 's-4n8r2k')
          yield* w.press(role('button', /^‹/))
          yield* w.press(link('Heron'))
          assert.strictEqual(w.chats().at(-1)?.sessionId, heron)
          yield* w.press(role('button', 'Back'))
          yield* w.press(link('Ledger'))
          assert.strictEqual(w.chats().at(-1)?.sessionId, 'ledger-chat')
          yield* w.press(role('button', 'Back'))
          yield* w.press(link('the reviewer'))
          yield* w.expect(Locator.text('This session is gone.')).toExist()
        }),
    ),
  )

  it.effect('stays as it was with a home older than api 37', () =>
    inChat(
      '[the total](attn://seed/s-4n8r2k) is s-4n8r2k, or `s-4n8r2k`.',
      (w) =>
        Effect.gen(function* () {
          yield* w.expect(role('link')).toHaveCount(1)
          yield* w.expect(marked('the total', 'Growing')).toBeAbsent()
          assert.strictEqual(w.sent('seed_lookup').length, 0)
        }),
      36,
    ),
  )
})

const slugsAsked = (w: World) =>
  w.sent('seed_lookup').flatMap(({ command }) => (command['slugs'] === undefined ? [] : [command['slugs']]))

describe('a seed’s slug in a chat', () => {
  it.effect('shows the state of the seed its home names, and opens it', () =>
    inChat(
      'I planted fix-the-rounding, or `fix-the-rounding`. The old-export is done.',
      (w) =>
        Effect.gen(function* () {
          yield* w.expect(role('link')).toBeAbsent()
          assert.deepStrictEqual(slugsAsked(w), [['fix-the-rounding', 'old-export']])
          yield* answerSeeds(w, [
            { id: 's-4n8r2k', slug: 'fix-the-rounding', status: 'growing' },
            { id: 's-0d0d0d', slug: 'old-export', status: 'harvested' },
          ])
          yield* w.expect(marked('fix-the-rounding', 'Growing')).toHaveCount(2)
          yield* w.expect(marked('old-export', 'Harvested')).toExist()
          yield* w.press(link('old-export'))
          assert.strictEqual(w.home(personal).request('seed_get').command['seed_id'], 's-0d0d0d')
        }),
      homeReferencesApi,
    ),
  )

  it.effect('leaves other words plain, and marks the id inside a word that is no slug', () =>
    inChat(
      'A well-known way: merge --ff-only my_old-export Xold-export old-export_2 fix-s-4n8r2k.',
      (w) =>
        Effect.gen(function* () {
          assert.deepStrictEqual(slugsAsked(w), [['well-known', 'fix-s-4n8r2k']])
          yield* answerSeeds(w, [])
          yield* w.expect(marked('s-4n8r2k', 'Growing')).toExist()
          yield* w.expect(role('link')).toHaveCount(1)
        }),
      homeReferencesApi,
    ),
  )

  it.effect('asks about a word once, and again after the garden changes', () =>
    inChat(
      'See old-export.',
      (w) =>
        Effect.gen(function* () {
          yield* answerSeeds(w, [{ id: 's-0d0d0d', slug: 'old-export', status: 'harvested' }])
          yield* answers(w, 'See old-export and new-export.')
          assert.deepStrictEqual(slugsAsked(w), [['old-export'], ['new-export']])
          yield* answerSeeds(w, [])

          yield* w.home(personal).garden([seed('s-5e5e5e', 'New export', { status: 'planted' })])
          assert.deepStrictEqual(slugsAsked(w).slice(2), [['old-export', 'new-export']])
          yield* w.expect(marked('old-export', 'Harvested')).toExist()
          yield* answerSeeds(w, [{ id: 's-5e5e5e', slug: 'new-export', status: 'planted' }])
          yield* w.expect(marked('new-export', 'Planted')).toExist()
          yield* w.expect(role('link')).toHaveCount(1)
        }),
      homeReferencesApi,
    ),
  )

  it.effect('does not ask about a word that is still being written', () =>
    inChat(
      'Hello.',
      (w) =>
        Effect.gen(function* () {
          yield* answers(w, 'See old-export and new-ex', true)
          assert.deepStrictEqual(slugsAsked(w), [['old-export']])
          yield* answers(w, 'See old-export and new-export')
          assert.deepStrictEqual(slugsAsked(w), [['old-export'], ['new-export']])
        }),
      homeReferencesApi,
    ),
  )

  it.effect('stays plain with a home older than api 63', () =>
    inChat(
      'I planted fix-the-rounding (s-4n8r2k), and old-export.',
      (w) =>
        Effect.gen(function* () {
          yield* w.expect(marked('s-4n8r2k', 'Growing')).toExist()
          yield* w.expect(role('link')).toHaveCount(1)
          assert.strictEqual(w.sent('seed_lookup').length, 0)
        }),
      homeReferencesApi - 1,
    ),
  )
})

const namingAsk: PhoneAsk = {
  id: 'a-1',
  sessionId: 's1',
  subject: 'Which way?',
  parts: [
    {
      markdown: 'Read old-work first, or `s-abcdef`, then `old-work`; say what below.',
      question: null,
      amendedAt: null,
    },
  ],
  createdAt: now - 60_000,
  seedSlug: 'cache-store',
  seedTitle: 'Cache store',
  crewMember: null,
  bot: null,
  chief: false,
  stranded: false,
  re: null,
  reply: null,
  tooLarge: null,
  files: [],
  commands: [],
  runsAt: null,
  commandBlocks: null,
}

it.effect('marks the seeds that an ask names, and one its garden no longer lists', () =>
  phone({ pairings: [personal] }, (w) =>
    Effect.gen(function* () {
      yield* w.home(personal).welcome(homeReferencesApi)
      yield* w.home(personal).sessions([])
      yield* w.home(personal).garden([])
      yield* w.home(personal).asks([namingAsk])
      assert.strictEqual(w.sent('seed_lookup').length, 0)
      yield* w.press(Locator.text('Which way?'))
      yield* w.replyTo(
        w
          .home(personal)
          .request('seed_lookup', (command) => Array.isArray(command['ids']) && command['ids'].length > 0),
        { event: 'seed_lookup_result', seeds: [{ id: 's-abcdef', status: 'withered' }] },
      )
      const bySlug = new Map([
        ['old-work', { id: 's-abcdef', slug: 'old-work', status: 'withered' }],
        ['what', { id: 's-what01', slug: 'what', status: 'harvested' }],
      ])
      const slugRequest = w
        .home(personal)
        .request('seed_lookup', (command) => Array.isArray(command['slugs']))
      const asked = (slugRequest.command['slugs'] ?? []) as ReadonlyArray<string>
      yield* w.replyTo(slugRequest, {
        event: 'seed_lookup_result',
        seeds: asked.flatMap((slug) => {
          const hit = bySlug.get(slug)
          return hit ? [hit] : []
        }),
        resolved_slugs: asked.flatMap((slug) =>
          bySlug.has(slug) ? [{ slug, seed_id: bySlug.get(slug)!.id }] : [],
        ),
      })
      assert.deepStrictEqual(slugsAsked(w), [['old-work']])
      assert.strictEqual(w.sent('ask_seed_mentions').length, 0)
      yield* w.expect(marked('old-work', 'Withered')).toHaveCount(2)
      yield* w.expect(marked('s-abcdef', 'Withered')).toExist()
      yield* w.expect(link('what')).toBeAbsent()
      yield* w.expect(role('link')).toHaveCount(3)
    }),
  ),
)

it.effect('keeps the subject of an ask when only it names a seed in backticks', () =>
  phone({ pairings: [personal] }, (w) =>
    Effect.gen(function* () {
      yield* w.home(personal).welcome(homeReferencesApi)
      yield* w.home(personal).sessions([])
      yield* w.home(personal).garden([seed('s-4n8r2k', 'Fix the rounding', { status: 'growing' })])
      yield* w.home(personal).asks([
        {
          ...namingAsk,
          subject: 'Ship `s-4n8r2k` today?',
          parts: [{ markdown: '# Ready to ship\n\nIt passed.', question: null, amendedAt: null }],
        },
      ])
      yield* w.press(Locator.text('Ship s-4n8r2k today?'))
      assert.strictEqual(w.sent('ask_seed_mentions').length, 0)
      yield* w.expect(marked('s-4n8r2k', 'Growing')).toExist()
    }),
  ),
)
