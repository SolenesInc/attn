import { deflateRawSync } from 'node:zlib'
import { Locator, TestHost } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import { sha256 } from '@noble/hashes/sha2.js'
import { bytesToHex } from '@noble/hashes/utils.js'
import { fromBase64, toBase64 } from 'attn-phone-core/bytes'
import type { DraftCopy } from 'attn-phone-core/chat/draft'
import type { ChatView } from 'attn-phone-core/chat/chat'
import type { ChatRow } from 'attn-phone-core/chat/rows'
import type { ChatCallRow } from 'attn-phone-core/chat/rows.generated'
import { treeOf, type TreePlace } from 'attn-phone-core/chat/tree'
import { HomeGatewayChatFailureKind, HomeGatewayFileKind } from 'attn-phone-core/homeGateway/generated'
import { homeAttachmentsApi, homeFailureApi, homeFilesApi, homeModelsApi } from 'attn-phone-core/link'
import type { QueueSession } from 'attn-phone-core/queue'
import { Effect } from 'effect'
import { TestClock } from 'effect/testing'
import { answeredScript } from './artifactPage'
import {
  linux,
  now,
  nth,
  minutesAgo,
  personal,
  phone,
  role,
  session,
  testId,
  textbox,
  type World,
  galleryIn,
  htmlIn,
} from './world'

const ordinary: QueueSession = {
  ...session('s-1', 'Fix the gap', 'waiting', minutesAgo(4)),
  kind: 'chat',
  agent: 'claude',
  agentName: 'Claude Code',
}

const asked = (id: string, text: string, more: object = {}): ChatRow => ({
  _tag: 'user',
  id,
  entry: 1,
  at: minutesAgo(9),
  text,
  ...more,
})
const said = (id: string, text: string, more: object = {}): ChatRow => ({
  _tag: 'assistant',
  id,
  text,
  ...more,
})
const settled = (id: string): ChatRow => ({ _tag: 'turn', id, entry: 1, at: minutesAgo(5), ms: 128_000 })
const stopped: ChatRow = { _tag: 'end', id: 'e', entry: 1, outcome: 'interrupted', at: minutesAgo(5) }
const call = (id: string, more: object = {}): ChatRow => ({
  _tag: 'call',
  id,
  entry: 1,
  kind: 'execute',
  name: 'Bash',
  status: 'done',
  summary: 'pnpm test',
  ...more,
})

const chatOf = (rows: ReadonlyArray<ChatRow>, more: Partial<ChatView> = {}): ChatView => ({
  status: { _tag: 'Live' },
  state: { status: 'idle' },
  rows,
  older: { more: false, reading: false },
  unfolded: new Map(),
  waiting: { calls: [], known: true },
  ...more,
})

const opened = <E>(body: (w: World) => Effect.Effect<void, E, any>, shown = ordinary) =>
  phone({ pairings: [personal] }, (w) =>
    Effect.gen(function* () {
      yield* w.home(personal).welcome(35)
      yield* w.home(personal).sessions([shown])
      yield* w.press(Locator.text(shown.title))
      yield* body(w)
    }),
  )

const feed = testId('chat-feed')

const shows = (w: World, view: ChatView) =>
  Effect.gen(function* () {
    yield* w.showChat(view)
    yield* w.fire(feed, 'layout', { layout: { x: 0, y: 0, width: 390, height: 2000 } })
    yield* w.fire(feed, 'contentSizeChange', { width: 390, height: 2000 })
  })

const fold = (label: string | RegExp) => role('button', label)
const sees = (w: World, text: string) => w.expect(Locator.text(text)).toExist()
const lacks = (w: World, text: string) => w.expect(Locator.text(text)).toBeAbsent()
const copies = role('button', 'Copy message')

describe('the usage limits in the header of a chat', () => {
  const columns = testId('chat-limits')
  const column = testId('chat-limit-column')
  const card = testId('chat-limits-card')
  const limit = (name: string, period: number, percent: number, left: number) => ({
    name,
    serves: [],
    percent,
    minutes: period,
    resets_at: now / 1000 + left * 60,
  })
  const hour = 60
  const day = 24 * hour
  const fiveHours = (percent: number, left: number) => limit('5-hour', 5 * hour, percent, left)
  const week = (percent: number, left: number) => limit('weekly', 7 * day, percent, left)
  const withLimits = (...limits: ReadonlyArray<ReturnType<typeof limit>>): ChatView =>
    chatOf([], { state: { status: 'idle', limits: [...limits] } })
  const said = (w: World) => w.prop(columns, 'accessibilityLabel')

  it.effect('shows nothing while no limit is known', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* w.showChat(chatOf([]))
        yield* w.expect(columns).toBeAbsent()
      }),
    ),
  )

  it.effect('shows a column for each limit until its reset', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* w.showChat(
          withLimits(
            fiveHours(100, 61),
            week(47, 4 * day + 6 * hour),
            limit('monthly', 30 * day, 22, 12 * day),
          ),
        )
        assert.strictEqual(
          yield* said(w),
          '5-hour limit 100% used, resets in 1h 1m. Weekly limit 47% used, resets in 4d 6h. Monthly limit 22% used, resets in 12d 0h',
        )
        assert.lengthOf(yield* w.all(column), 3)
        yield* TestClock.adjust('61 minutes')
        assert.lengthOf(yield* w.all(column), 2)
        yield* w.showChat(withLimits(fiveHours(100, 62)))
        yield* TestClock.adjust('1 minute')
        yield* w.expect(columns).toBeAbsent()
      }),
    ),
  )

  it.effect('shows the weekly limit of a home that does not list its limits', () =>
    opened((w) =>
      Effect.gen(function* () {
        const { minutes: _, ...weeklyLimit } = week(4, 61)
        yield* w.showChat(chatOf([], { state: { status: 'idle', weeklyLimit } }))
        assert.strictEqual(yield* said(w), 'Weekly limit 4% used, resets in 1h 1m')
      }),
    ),
  )

  it.effect('opens the card on a press, keeps its words true, and closes it on another press', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* w.showChat(withLimits(fiveHours(62, hour + 48), week(47, 4 * day + 6 * hour)))
        yield* w.expect(card).toBeAbsent()
        yield* w.press(columns)
        for (const words of [
          '5-hour limit',
          '38% left',
          '1h 48m to the reset',
          'Lasts until the reset at this pace',
          'Weekly limit',
          '53% left',
          '4d 6h to the reset',
        ])
          yield* sees(w, words)
        yield* w.expect(card).toHaveText(/Runs out \w+ .+ at this pace/)
        yield* TestClock.adjust('61 seconds')
        yield* sees(w, '1h 46m to the reset')
        yield* w.press(columns)
        yield* w.expect(card).toBeAbsent()
      }),
    ),
  )

  it.effect('says no pace for a limit that is reached, unused, or early in its period', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* w.showChat(withLimits(fiveHours(50, 2 * hour)))
        yield* w.press(columns)
        yield* w.expect(card).toHaveText(/at this pace/)
        for (const untold of [
          fiveHours(100, 2 * hour),
          fiveHours(0, 2 * hour),
          fiveHours(3, 4 * hour + 40),
        ]) {
          yield* w.showChat(withLimits(untold))
          yield* w.expect(card).toHaveText(/^(?!.*at this pace)/)
        }
      }),
    ),
  )
})

describe('a chat in Queue', () => {
  it.effect('keeps the role mark and crew icon that every other session row has', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).sessions([
          { ...ordinary, delegationRole: { name: 'Debugger', builtin: null, icon: 'bug' } },
          {
            ...ordinary,
            id: 's-2',
            title: 'Morning notes',
            crewMember: 'fern',
            crewMemberName: 'Fern',
            crewMemberIcon: '🦉',
          },
          { ...ordinary, id: 's-3', title: 'No role' },
        ])
        const marks = (yield* w.all(role('image'))).map((node) => node.props?.['accessibilityLabel'])
        assert.sameMembers(marks, ['Debugger', 'Crew'])
        yield* w.expect(role('image', 'Crew')).toHaveText('🦉')
      }),
    ),
  )
})

it.effect('shows every chat in Queue that needs an OK', () =>
  phone({ pairings: [personal] }, (w) =>
    Effect.gen(function* () {
      const needing = { ...ordinary, state: 'needs_approval' as const }
      yield* w.home(personal).sessions([needing, { ...needing, id: 's-2', title: 'Ship the fix' }])
      yield* sees(w, 'Fix the gap')
      yield* sees(w, 'Ship the fix')
    }),
  ),
)

describe('a live chat', () => {
  it.effect('follows the chat only while its screen shows', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* shows(w, chatOf([asked('u', 'Why the gap?'), said('a', 'A margin.'), settled('t')]))
        yield* sees(w, 'A margin.')
        yield* w.press(role('button', 'Back'))
        yield* w.press(Locator.text('Fix the gap'))
        assert.deepStrictEqual(
          w.chats().map(({ sessionId, open }) => [sessionId, open]),
          [
            ['s-1', false],
            ['s-1', true],
          ],
        )
      }),
    ),
  )

  it.effect('keeps the agent’s words, and opens the work between them down to a call’s output', () =>
    opened((w) =>
      Effect.gen(function* () {
        const work: ChatRow = {
          _tag: 'work',
          id: 'w',
          from: 1,
          to: 3,
          calls: { execute: 2 },
          files: 0,
          ms: 128_000,
        }
        const rows = [
          asked('u', 'Why the gap?'),
          said('b', 'Looking.'),
          work,
          said('a', 'A margin.'),
          settled('t'),
        ]
        yield* shows(w, chatOf(rows))
        yield* sees(w, 'Looking.')
        yield* sees(w, 'ran 2 commands')
        yield* w.press(fold(/^Worked for 2m 8s/))
        assert.deepStrictEqual(w.chats()[0]!.told, ['unfold w'])
        const calls = [call('c', { output: { text: '12 passed' } })]
        yield* w.showChat(chatOf(rows, { unfolded: new Map([['w', { rows: calls, reading: false }]]) }))
        yield* lacks(w, '12 passed')
        yield* w.press(fold(/pnpm test/))
        yield* sees(w, '12 passed')
        yield* w.press(testId('chat-work'))
        assert.deepStrictEqual(w.chats()[0]!.told, ['unfold w', 'fold w'])
      }),
    ),
  )

  it.effect('draws each text of a bot’s turn as a message, with no line for work', () =>
    opened((w) =>
      Effect.gen(function* () {
        const rows = [
          asked('u', 'Did the rent go out?'),
          said('a', 'Checking the bank.'),
          said('b', 'The rent is paid.'),
          settled('t'),
        ]
        yield* shows(w, chatOf(rows, { state: { status: 'idle', bot: true } }))
        yield* sees(w, 'Checking the bank.')
        yield* sees(w, 'The rent is paid.')
        yield* lacks(w, 'Worked')
      }),
    ),
  )

  it.effect('copies the user’s words and each settled answer, and offers no copy of a streaming one', () =>
    opened((w) =>
      Effect.gen(function* () {
        const first = [asked('u1', 'Why the gap?'), said('a1', 'A **margin**.'), settled('t1')]
        yield* shows(
          w,
          chatOf([...first, asked('u2', 'And now?'), said('a2', 'Still', { streaming: true })], {
            state: { status: 'working', since: now },
          }),
        )
        assert.strictEqual((yield* w.all(copies)).length, 3)
        yield* w.press(nth(copies, 1))
        const copy = w.take('copy')
        assert.strictEqual(copy.text, 'A **margin**.')
        yield* w.answer(copy, undefined)
        yield* sees(w, 'Copied!')
        yield* w.press(nth(copies, 0))
        assert.strictEqual(w.take('copy').text, 'Why the gap?')
      }),
    ),
  )

  it.effect('gives every inline code its rounded background, wherever Markdown puts it', () =>
    opened((w) =>
      Effect.gen(function* () {
        const places = [
          '# A `heading`',
          'Words, `one` and `two`, **bold `three`**, [a `link`](https://attn.codes).',
          '- An `item`',
          '> A `quote`',
          '| Name | Use |\n| --- | --- |\n| `cell` | plain |',
          'No code.',
        ]
        yield* shows(w, chatOf([asked('u', 'Which?'), said('a', places.join('\n\n')), settled('t')]))
        const tagged = (tag: string): Locator.Locator => ({
          description: tag,
          all: (root) => Locator.elements(root).filter((node) => node.tag === tag),
        })
        const codes = (nodes: ReadonlyArray<Parameters<typeof Locator.textOf>[0]>) =>
          nodes.map((node) => Locator.textOf(node).trim())
        const backed = (yield* w.all(tagged('rounded-backdrop'))).flatMap(tagged('rounded-run').all)
        assert.deepStrictEqual(codes(backed), [
          'heading',
          'one',
          'two',
          'three',
          'link',
          'item',
          'quote',
          'cell',
        ])
        assert.deepStrictEqual(codes(yield* w.all(tagged('rounded-run'))), codes(backed))
      }),
    ),
  )

  it.effect('folds a long message, and shows it whole and less again', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* shows(w, chatOf([asked('u', 'A long brief'), said('a', 'Read.'), settled('t')]))
        yield* w.expect(fold('Show full message')).toBeAbsent()
        yield* w.fire(Locator.text('A long brief', { exact: true }), 'layout', {
          layout: { x: 0, y: 0, width: 300, height: 700 },
        })
        yield* w.press(fold('Show full message'))
        yield* w.press(fold('Show less'))
        yield* w.expect(fold('Show full message')).toExist()
      }),
    ),
  )

  it.effect('stays where the reader scrolled, heard after the drag, until they return to the end', () =>
    opened((w) =>
      Effect.gen(function* () {
        const scrolledTo = (y: number, length = 2000) =>
          w.fire(feed, 'scroll', {
            x: 0,
            y,
            width: 390,
            height: 500,
            contentWidth: 390,
            contentHeight: length,
          })
        yield* w.showChat(chatOf([asked('u', 'Why the gap?'), said('a', 'A margin.'), settled('t')]))
        yield* w.fire(feed, 'layout', { layout: { x: 0, y: 0, width: 390, height: 500 } })
        yield* w.fire(feed, 'contentSizeChange', { width: 390, height: 2000 })
        yield* scrolledTo(1500)
        const followed = w.endScrolls()
        yield* w.fire(feed, 'scrollBeginDrag', {})
        yield* w.fire(feed, 'scrollEndDrag', {})
        yield* TestClock.adjust('1 second')
        yield* scrolledTo(900)
        assert.strictEqual(w.endScrolls(), followed)
        yield* w.press(fold('Scroll to end'))
        const returned = w.endScrolls()
        assert.isAbove(returned, followed)
        yield* scrolledTo(1500)
        yield* w.fire(feed, 'layout', { layout: { x: 0, y: 0, width: 390, height: 450 } })
        assert.isAbove(w.endScrolls(), returned)
      }),
    ),
  )

  it.effect('stays at the end when the phone moves the scroll up itself', () =>
    opened((w) =>
      Effect.gen(function* () {
        const scrolledTo = (y: number, contentHeight: number, height = 500) =>
          w.fire(feed, 'scroll', { x: 0, y, width: 390, height, contentWidth: 390, contentHeight })
        const laidOut = (height: number) =>
          w.fire(feed, 'layout', { layout: { x: 0, y: 0, width: 390, height } })
        yield* w.showChat(chatOf([asked('u', 'Why the gap?'), said('a', 'A margin.'), settled('t')]))
        yield* laidOut(500)
        yield* w.fire(feed, 'contentSizeChange', { width: 390, height: 2000 })
        yield* scrolledTo(1500, 2000)
        const opening = w.endScrolls()
        yield* w.fire(feed, 'contentSizeChange', { width: 390, height: 1800 })
        yield* scrolledTo(1200, 1800)
        assert.isAbove(w.endScrolls(), opening)
        yield* w.expect(fold('Scroll to end')).toBeAbsent()
        yield* scrolledTo(1300, 1800)
        const shrunk = w.endScrolls()
        yield* laidOut(300)
        yield* scrolledTo(1299.6, 1800, 300)
        assert.isAbove(w.endScrolls(), shrunk)
        yield* w.expect(fold('Scroll to end')).toBeAbsent()
        yield* scrolledTo(1500, 1800, 300)
        const grown = w.endScrolls()
        yield* scrolledTo(1499.2, 2200, 300)
        assert.isAbove(w.endScrolls(), grown)
        yield* w.expect(fold('Scroll to end')).toBeAbsent()
      }),
    ),
  )

  it.effect('shows the first messages when a tap on the status bar scrolls there without a drag', () =>
    opened((w) =>
      Effect.gen(function* () {
        const rows = Array.from({ length: 100 }, (_, index) => asked(`u${index}`, `Message ${index}`))
        const length = 6000
        yield* w.showChat(chatOf(rows))
        yield* w.fire(feed, 'layout', { layout: { x: 0, y: 0, width: 390, height: 500 } })
        yield* w.fire(feed, 'contentSizeChange', { width: 390, height: length })
        const scrolledTo = (y: number) =>
          w.fire(feed, 'scroll', {
            x: 0,
            y,
            width: 390,
            height: 500,
            contentWidth: 390,
            contentHeight: length,
          })
        yield* scrolledTo(length - 500)
        yield* sees(w, 'Message 99')
        yield* lacks(w, 'Message 0')
        yield* scrolledTo(3000)
        yield* scrolledTo(0)
        yield* sees(w, 'Message 0')
      }),
    ),
  )

  it.effect('shows a failure card when the agent did not start, and opens Details', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* shows(
          w,
          chatOf([
            asked('u', 'Go on'),
            {
              _tag: 'end',
              id: 'e',
              entry: 2,
              outcome: 'failed',
              notStarted: true,
              harness: 'claude',
              failure: {
                kind: 'not_started',
                text: 'The agent did not start.',
                details: 'no claude executable is installed',
                steps: ['install', 'retry'],
              },
            },
          ]),
        )
        yield* sees(w, 'Agent did not start')
        yield* lacks(w, 'no claude executable is installed')
        yield* w.press(testId('chat-failure-details-toggle'))
        yield* sees(w, 'no claude executable is installed')
        yield* w.expect(testId('chat-failure-details-toggle')).toHaveText('Hide details')
      }),
    ),
  )

  it.effect('says why a run failed on a card, and opens Details to what the agent said', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* shows(
          w,
          chatOf([
            asked('u', 'Go on'),
            {
              _tag: 'end',
              id: 'e',
              entry: 2,
              outcome: 'failed',
              failure: {
                kind: 'no_credit',
                text: 'The account has no credit left.',
                details: 'Your credit balance is too low',
                steps: ['connect'],
              },
            },
          ]),
        )
        yield* sees(w, 'Account is out of credit')
        yield* lacks(w, 'Your credit balance is too low')
        yield* w.press(testId('chat-failure-details-toggle'))
        yield* sees(w, 'Your credit balance is too low')
      }),
    ),
  )

  it.effect('shows a not-started failure card with details from a home before failures', () =>
    opened(
      (w) =>
        Effect.gen(function* () {
          yield* shows(
            w,
            chatOf([
              {
                _tag: 'end',
                id: 'end/start',
                entry: 1,
                outcome: 'failed',
                notStarted: true,
                harness: 'claude',
                message: 'attn cannot read its key for agent tools',
              },
            ]),
          )
          yield* sees(w, 'Agent did not start')
          yield* w.press(testId('chat-failure-details-toggle'))
          yield* sees(w, 'attn cannot read its key for agent tools')
        }),
      { ...ordinary, title: 'Tally', bot: 'bot-tally' },
    ),
  )

  it.effect('says after its work that a turn was stopped, and continues it', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* shows(w, chatOf([asked('u', 'Go on'), call('c'), stopped]))
        assert.lengthOf(yield* w.all(testId('chat-end')), 1)
        yield* w.press(fold('Continue'))
        yield* w.expect(fold('Continue')).toBeAbsent()
        yield* w.refuse(
          w.take('chat', ({ asked }) => asked === 'continue'),
          'the agent is not running',
        )
        yield* sees(w, 'Could not continue')
        yield* w.press(testId('chat-press-bar-details-toggle'))
        yield* sees(w, 'the agent is not running')
        yield* w.expect(fold('Continue')).toExist()
      }),
    ),
  )

  it.effect('keeps an answered permission at its call, where its rule can be revoked', () =>
    opened((w) =>
      Effect.gen(function* () {
        const rule = {
          id: 'r-1',
          tool: 'Bash',
          pattern: 'pnpm test *',
          scope: 'always',
          made_in: 's-1',
          made_at: '2026-11-02T11:50:00Z',
        }
        const allowed = call('c', { approval: { state: 'allowed', choice: 'always', rule } })
        yield* shows(w, chatOf([asked('u', 'Test it'), allowed, said('a', 'Passes.'), settled('t')]))
        yield* sees(w, 'pnpm test *')
        yield* w.expect(fold('Revoke')).toBeAbsent()
        yield* w.replyTo(w.home(personal).request('approval_rules'), {
          event: 'chat_result',
          rules: [
            rule,
            { ...rule, id: 'r-2', pattern: 'pnpm lint *' },
            { ...rule, id: 'r-3', made_in: 's-9' },
          ],
        })
        yield* sees(w, 'pnpm test *, pnpm lint * in every chat · In force')
        yield* w.press(fold('Revoke'))
        for (const id of ['r-1', 'r-2']) {
          const revoke = w.home(personal).request('approval_rule_revoke')
          assert.strictEqual((revoke.command as { id?: unknown }).id, id)
          yield* w.replyTo(revoke, { event: 'chat_result' })
        }
        yield* sees(w, 'No longer in force')
        yield* w.expect(fold('Revoke')).toBeAbsent()
      }),
    ),
  )

  it.effect('says a rule revoked elsewhere is no longer in force', () =>
    opened((w) =>
      Effect.gen(function* () {
        const rule = {
          id: 'r-1',
          tool: 'Bash',
          pattern: 'pnpm test *',
          scope: 'always',
          made_in: 's-1',
          made_at: '2026-11-02T11:50:00Z',
        }
        const allowed = call('c', { approval: { state: 'allowed', choice: 'always', rule } })
        yield* shows(w, chatOf([asked('u', 'Test it'), allowed, said('a', 'Passes.'), settled('t')]))
        yield* w.replyTo(w.home(personal).request('approval_rules'), { event: 'chat_result' })
        yield* sees(w, 'No longer in force')
        yield* w.expect(fold('Revoke')).toBeAbsent()
      }),
    ),
  )

  it.effect('keeps what it shows when the home goes, and sends nothing until it is back', () =>
    opened((w) =>
      Effect.gen(function* () {
        const rows = [asked('u', 'Why the gap?'), said('a', 'A margin.'), settled('t')]
        yield* shows(w, chatOf(rows))
        yield* w.type(Locator.tag('input'), 'Fix it')
        yield* w.home(personal).lost('Mac went offline')
        yield* w.showChat(chatOf(rows, { status: { _tag: 'Offline', reason: 'Mac went offline' } }))
        yield* sees(w, 'A margin.')
        yield* sees(w, 'Not live: Mac went offline')
        yield* sees(w, 'Claude Code')
        const state = (yield* w.prop(role('button', 'Send'), 'accessibilityState')) as { disabled: boolean }
        assert.isTrue(state.disabled)
        assert.strictEqual(yield* w.prop(Locator.tag('input'), 'value'), 'Fix it')
      }),
    ),
  )

  it.effect('names the outpost that cannot be reached, and keeps what it shows', () =>
    opened(
      (w) =>
        Effect.gen(function* () {
          const rows = [asked('u', 'Why the gap?'), said('a', 'A margin.'), settled('t')]
          yield* shows(w, chatOf(rows))
          yield* w.showChat(chatOf(rows, { status: { _tag: 'Away', reason: 'the bridge closed' } }))
          yield* sees(w, 'A margin.')
          yield* sees(w, 'Not live: ai-sandbox can’t be reached')
        }),
      { ...ordinary, host: 'ai-sandbox' },
    ),
  )

  it.effect('offers to try again when a chat ended or earlier messages could not be read', () =>
    opened((w) =>
      Effect.gen(function* () {
        const rows = [asked('u', 'Why the gap?'), said('a', 'A margin.'), settled('t')]
        yield* shows(w, chatOf(rows, { older: { more: false, reading: false, failed: 'timed out' } }))
        yield* sees(w, 'timed out')
        yield* w.press(fold('Try again'))
        yield* w.showChat(chatOf(rows, { status: { _tag: 'Ended', reason: 'the session restarted' } }))
        yield* w.press(fold('Try again'))
        assert.deepStrictEqual(w.chats()[0]!.told, ['readOlder', 'reopen'])
      }),
    ),
  )

  it.effect('says when a chat opens, holds nothing yet, or comes from a home that serves none', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* sees(w, 'Opening the chat…')
        yield* w.showChat(chatOf([]))
        yield* sees(w, 'No messages yet.')
        const reason = 'Update attn on this home to read its chats here.'
        yield* w.showChat(chatOf([], { status: { _tag: 'Unserved', reason } }))
        yield* sees(w, reason)
      }),
    ),
  )

  it.effect('names where a delivery came from, and opens what the agent was given', () =>
    opened((w) =>
      Effect.gen(function* () {
        const given: ChatRow = {
          _tag: 'attn',
          id: 'r',
          entry: 1,
          from: { kind: 'automation', name: 'Morning check-in' },
          text: 'Three workers are done.',
        }
        yield* shows(w, chatOf([given, said('a', 'All shards are in.'), settled('t')]))
        yield* lacks(w, 'Three workers are done.')
        yield* w.press(fold(/From the routine Morning check-in/))
        yield* sees(w, 'Three workers are done.')
        yield* w.press(fold(/From the routine Morning check-in/))
        yield* lacks(w, 'Three workers are done.')
      }),
    ),
  )

  it.effect('shows a run that has said nothing only once it waits for the user', () =>
    opened((w) =>
      Effect.gen(function* () {
        const state = { status: 'working', since: now, silent: true } as const
        const rows = [asked('u', 'Why the gap?'), said('a', 'A margin.'), settled('t')]
        yield* shows(w, chatOf(rows, { state }))
        yield* w.expect(testId('chat-live')).toBeAbsent()
        yield* w.expect(role('button', 'Send')).toExist()
        const waits = call('c', { approval: { state: 'waiting' }, waiting: 1 }) as ChatCallRow
        yield* w.showChat(chatOf([...rows, waits], { state, waiting: { calls: [waits], known: true } }))
        yield* w.expect(testId('chat-waiting-call')).toExist()
        yield* w.expect(role('button', 'Send')).toBeAbsent()
      }),
    ),
  )

  it.effect('shows a card as its text', () =>
    opened((w) =>
      Effect.gen(function* () {
        const card: ChatRow = {
          _tag: 'card',
          id: 'k',
          entry: 1,
          module: 'forms',
          screen: 'survey',
          text: 'Pick a date for the release',
        }
        yield* shows(w, chatOf([asked('u', 'Ask me'), said('a', 'Sent.'), settled('t'), card]))
        yield* sees(w, 'Pick a date for the release')
        yield* sees(w, 'Sent.')
      }),
    ),
  )

  it.effect('lists the queued messages and names only what attn delivered', () =>
    opened((w) =>
      Effect.gen(function* () {
        const inbox = [
          { author: { id: 'local', name: 'You' }, text: 'Then the header', steer: false },
          { author: { id: 'attn', name: 'attn' }, text: 'A review is ready', steer: false },
        ]
        yield* shows(w, chatOf([asked('u', 'Fix it')], { state: { status: 'working', since: now, inbox } }))
        yield* w.press(fold('Open queue, 2 messages'))
        const shown = (yield* w.texts(testId('chat-inbox')))[0]!
        assert.include(shown, 'Then the header')
        assert.include(shown, 'attnA review is ready')
        assert.notInclude(shown, 'You')
        yield* w.press(nth(role('button', 'Close'), 0))
        yield* w.expect(testId('chat-inbox')).toBeAbsent()
        yield* w.press(fold('Open queue, 2 messages'))
        yield* w.showChat(chatOf([asked('u', 'Fix it')], { state: { status: 'working', since: now } }))
        yield* w.showChat(chatOf([asked('u', 'Fix it')], { state: { status: 'working', since: now, inbox } }))
        yield* w.expect(testId('chat-inbox')).toBeAbsent()
      }),
    ),
  )

  it.effect('names a file dropped on a queued message, and never its place in a cache', () =>
    opened((w) =>
      Effect.gen(function* () {
        const dropped = `/home/v/.attn/file-cache/files/p-1/${'a'.repeat(64)}/budget.pdf`
        const inbox = [
          { author: { id: 'local', name: 'You' }, text: `Then read \`${dropped}\``, steer: false },
        ]
        yield* shows(w, chatOf([asked('u', 'Fix it')], { state: { status: 'working', since: now, inbox } }))
        yield* w.press(fold('Open queue, 1 message'))
        const shown = (yield* w.texts(testId('chat-inbox')))[0]!
        assert.include(shown, 'Then read budget.pdf')
        assert.notInclude(shown, 'file-cache')
      }),
    ),
  )

  it.effect('folds live heading-only thoughts into the live card and shows them on press', () =>
    opened((w) =>
      Effect.gen(function* () {
        const first: ChatRow = {
          _tag: 'reasoning',
          id: 'r1',
          streaming: false,
          text: '**Ensuring Linux output test**\n\n**Testing modified scripts**',
        }
        const second: ChatRow = {
          _tag: 'reasoning',
          id: 'r2',
          streaming: true,
          text: '**Checking process IDs**\n\n**Inspecting sockets',
        }
        const rows = [asked('u', 'Check the scripts'), first, said('c1', 'Hardened macOS cleanup.'), second]
        const stopTarget = { conversation: 'c-1', entry: 1 }
        yield* shows(w, chatOf(rows, { state: { status: 'working', since: now, stopTarget } }))

        const pulse = testId('chat-live')
        yield* w.expect(pulse).toExist()
        yield* w.expect(Locator.inside(pulse, Locator.text('Inspecting sockets'))).toExist()
        yield* w.expect(Locator.inside(pulse, Locator.text('2 thoughts'))).toExist()
        yield* w.expect(testId('chat-reasoning')).toBeAbsent()
        yield* sees(w, 'Hardened macOS cleanup.')

        yield* w.press(Locator.inside(pulse, role('button', /thought/)))
        assert.lengthOf(yield* w.all(testId('chat-reasoning')), 2)
        yield* sees(w, 'Ensuring Linux output test …')
        yield* sees(w, 'Checking process IDs …')
        yield* lacks(w, 'Testing modified scripts')
        yield* lacks(w, 'Thought')

        yield* w.press(fold(/Ensuring Linux output test/))
        yield* sees(w, 'Testing modified scripts')

        yield* w.press(Locator.inside(pulse, role('button', /thought/)))
        yield* w.expect(testId('chat-reasoning')).toBeAbsent()

        yield* w.showChat(chatOf([asked('u', 'Check the scripts'), first, said('a', 'Done.'), settled('t')]))
        yield* w.expect(pulse).toBeAbsent()
        yield* sees(w, 'Ensuring Linux output test …')
      }),
    ),
  )

  it.effect(
    'keeps prose thoughts inline with a stripped preview and clears stale stub pulse when prose follows',
    () =>
      opened((w) =>
        Effect.gen(function* () {
          const stub: ChatRow = {
            _tag: 'reasoning',
            id: 'r1',
            streaming: false,
            text: '**Checking handler**',
          }
          const prose: ChatRow = {
            _tag: 'reasoning',
            id: 'r2',
            streaming: false,
            text: 'The layout looks right, but **Enter** on the focused button does nothing.\n\nChecking `flat_core`.',
          }
          const empty: ChatRow = { _tag: 'reasoning', id: 'r3', streaming: true, text: '' }
          const pulse = testId('chat-live')

          yield* shows(
            w,
            chatOf([asked('u', 'Debug Enter key'), prose], { state: { status: 'working', since: now } }),
          )
          yield* w.expect(Locator.inside(pulse, role('button', /./))).toBeAbsent()
          yield* sees(w, 'The layout looks right, but Enter on the focused button does nothing. …')

          yield* w.showChat(
            chatOf([asked('u', 'Debug Enter key'), stub, prose, empty], {
              state: { status: 'working', since: now },
            }),
          )

          yield* w.expect(pulse).toExist()
          yield* w.expect(Locator.inside(pulse, Locator.text('1 thought'))).toExist()
          yield* lacks(w, 'Checking handler')

          yield* sees(w, 'The layout looks right, but Enter on the focused button does nothing. …')
          yield* sees(w, 'Thinking…')
          yield* lacks(w, 'flat_core')

          yield* w.press(fold(/The layout looks right/))
          yield* sees(w, 'flat_core')

          yield* w.press(Locator.inside(pulse, role('button', /thought/)))
          yield* sees(w, 'Checking handler')
        }),
      ),
  )

  it.effect('opens a call to a card that says what it holds and what it leaves out', () =>
    opened((w) =>
      Effect.gen(function* () {
        const rows = [
          asked('u', 'Check the shop'),
          call('c-run', {
            subject: 'pnpm build',
            summary: 'Build the shop',
            command: { text: 'pnpm build' },
            output: { text: 'built in 9s', truncated: true },
          }),
          call('c-quiet', { subject: 'touch a.txt', summary: 'Make the file', status: 'running' }),
          call('c-read', {
            kind: 'read',
            name: 'Read',
            subject: 'src/retry.ts',
            output: { text: 'const seen = 1\nreturn seen\n', first_line: 41, truncated: true },
          }),
          call('c-edit', {
            kind: 'edit',
            name: 'Edit',
            subject: 'src/refund.ts',
            diff: { added: 2, removed: 1, patch: '-old\n+new\n+more' },
          }),
          call('c-tool', {
            kind: 'other',
            name: 'attn_record',
            server: 'attn',
            summary: 'attn_record',
            output: { text: '{"id":"s-1"}' },
          }),
          call('c-long-number', {
            kind: 'other',
            name: 'row',
            server: 'shop',
            summary: 'row',
            output: { text: '{"id":1234567890123456789}' },
          }),
        ]
        yield* shows(w, chatOf(rows))
        yield* w.expect(testId('chat-call-card')).toBeAbsent()
        const card = (index: number) => Effect.map(w.texts(testId('chat-call-card')), (all) => all[index]!)

        yield* w.press(fold(/Build the shop/))
        assert.strictEqual(yield* card(0), '$ pnpm buildOnly the end of the output is shown.built in 9s')
        yield* w.expect(role('button', 'Copy command and output')).toExist()
        yield* w.press(fold(/Make the file/))
        assert.strictEqual(yield* card(1), '$ touch a.txtNo output yet')
        yield* w.press(fold(/retry\.ts/))
        assert.strictEqual(
          yield* card(2),
          'src/retry.ts41\n42const seen = 1\nreturn seenOnly the start of the file is shown.',
        )
        yield* w.press(fold(/refund\.ts/))
        assert.strictEqual(yield* card(3), 'src/refund.ts+2 −1-old+new\n+more')
        yield* w.press(fold(/attn_record/))
        assert.strictEqual(yield* card(4), 'attn · attn_record{\n  "id": "s-1"\n}')
        yield* w.press(fold(/^shop/))
        assert.strictEqual(yield* card(5), 'shop · row{"id":1234567890123456789}')
      }),
    ),
  )

  it.effect(
    'shows an execute call’s agent summary and opens to its command, while approval cards keep the raw command',
    () =>
      opened((w) =>
        Effect.gen(function* () {
          const shortExec = call('c-short', {
            subject: 'git status',
            summary: 'Check worktree status',
            ms: 190,
          })
          const longExec = call('c-long', {
            subject: 'pnpm test && ...',
            summary: 'Run test suite',
            command: { text: 'pnpm test &&\necho ok' },
            output: { text: '12 passed' },
            ms: 410,
          })
          const refusedExec = call('c-refused', {
            subject: 'rm -rf tmp',
            summary: 'Clean temp folder',
            approval: { state: 'refused', choice: 'refuse' },
          })
          const waitingExec = call('c-wait', {
            status: 'running',
            subject: 'rm -rf build',
            summary: 'Remove build output',
            approval: {
              state: 'waiting',
              tool: 'Bash',
              command: 'rm -rf build',
              reason: 'Deletes files',
            },
            waiting: 1,
          }) as ChatCallRow
          const blankLeadWaitingExec = call('c-wait-blank', {
            status: 'running',
            summary: 'Remove cache directory',
            command: { text: '\nrm -rf cache\necho done' },
            approval: {
              state: 'waiting',
              tool: 'Bash',
              command: '\nrm -rf cache\necho done',
              reason: 'Deletes files',
            },
            waiting: 1,
          }) as ChatCallRow

          yield* shows(
            w,
            chatOf(
              [
                asked('u', 'Verify status'),
                shortExec,
                longExec,
                refusedExec,
                waitingExec,
                blankLeadWaitingExec,
              ],
              {
                state: { status: 'working', since: now },
                waiting: { calls: [waitingExec, blankLeadWaitingExec], known: true },
              },
            ),
          )

          yield* sees(w, 'Check worktree status')
          yield* lacks(w, 'Ran')
          yield* lacks(w, 'git status')
          yield* w.press(fold(/Check worktree status/))
          yield* sees(w, 'git status')

          yield* sees(w, 'Run test suite')
          yield* lacks(w, '12 passed')
          yield* w.press(fold(/Run test suite/))
          yield* sees(w, 'pnpm test &&\necho ok')
          yield* sees(w, '12 passed')

          yield* sees(w, 'Did not run')
          yield* sees(w, 'Clean temp folder')
          yield* lacks(w, 'rm -rf tmp')
          yield* w.press(fold(/Clean temp folder/))
          yield* sees(w, 'rm -rf tmp')

          yield* w
            .expect(Locator.inside(nth(testId('chat-waiting-call'), 0), Locator.text('rm -rf build')))
            .toExist()
          yield* w
            .expect(Locator.inside(nth(testId('chat-waiting-call'), 0), Locator.text('Remove build output')))
            .toBeAbsent()
          yield* w
            .expect(Locator.inside(nth(testId('chat-waiting-call'), 1), Locator.text('rm -rf cache')))
            .toExist()
          yield* w
            .expect(
              Locator.inside(nth(testId('chat-waiting-call'), 1), Locator.text('Remove cache directory')),
            )
            .toBeAbsent()
          assert.strictEqual(
            yield* w.prop(nth(testId('chat-waiting-call'), 1), 'accessibilityLabel'),
            'Needs your OK · Run a command: rm -rf cache',
          )
          yield* w.expect(Locator.inside(testId('permission'), Locator.text('rm -rf build'))).toExist()
        }),
      ),
  )

  it.effect('leaves a terminal session on the screen it had', () =>
    opened(
      (w) =>
        Effect.gen(function* () {
          yield* w.expect(testId('chat')).toBeAbsent()
          assert.deepStrictEqual(w.chats(), [])
        }),
      { ...ordinary, kind: 'terminal', terminalId: 'term-1' },
    ),
  )
})

const held = (id: string, more: object = {}, approval: object = {}): ChatCallRow =>
  call(id, {
    status: 'running',
    summary: `Run ${id}`,
    command: { text: `pnpm ${id}` },
    approval: {
      state: 'waiting',
      tool: 'Bash',
      command: `pnpm ${id} --watch`,
      reason: 'Changes files',
      commands: [['pnpm', id, '--watch']],
      choices: [[0], [2], [1]],
      pick: 1,
      ...approval,
    },
    waiting: 1,
    ...more,
  }) as ChatCallRow

const resolved = (row: ChatCallRow, approval: object): ChatCallRow =>
  ({ ...row, status: 'done', waiting: 0, approval }) as ChatCallRow

const waitingOn = (calls: ReadonlyArray<ChatCallRow>, others: ReadonlyArray<ChatRow> = []): ChatView =>
  chatOf([asked('u', 'Test it'), ...others, ...calls], {
    state: { status: 'working', since: now },
    waiting: { calls, known: true },
  })

const panel = testId('permission')
const review = testId('permission-review')
const button = (label: string | RegExp) => role('button', label)
const pause = TestClock.adjust('1 second')

const roomy = (w: World, { lines = 1, height = 320, room = 700 } = {}) =>
  Effect.gen(function* () {
    yield* w.fire(testId('chat-room'), 'layout', { layout: { x: 0, y: 0, width: 390, height: room } })
    yield* w.fire(testId('permission-request'), 'textLayout', {
      lines: Array.from({ length: lines }, () => ({ text: 'x' })),
    })
    yield* w.fire(panel, 'layout', { layout: { x: 0, y: 0, width: 366, height } })
  })

const disabled = (w: World, label: string) =>
  Effect.map(
    w.prop(button(label), 'accessibilityState'),
    (state) => (state as { disabled: boolean }).disabled,
  )

const answersTaken = (w: World) => w.take('chat', ({ asked }) => asked === 'answer').answered

const tapped = (w: World, call: string) =>
  w.tap({ homeId: personal.homeId, profileId: personal.profileId, sessionId: ordinary.id, askId: '', call })

const cold = <E>(call: string, body: (w: World) => Effect.Effect<void, E, any>) =>
  phone({ pairings: [personal], pairingsLoad: 'pending' }, (w) =>
    Effect.gen(function* () {
      yield* tapped(w, call)
      yield* w.answer(w.take('loadPairings'), [personal])
      yield* w.home(personal).welcome(35)
      yield* w.home(personal).sessions([ordinary])
      yield* body(w)
    }),
  )

describe('a tapped approval notification', () => {
  const [first, second] = [held('one'), held('two')]
  const asksAbout = (w: World, id: string) =>
    w.expect(Locator.inside(panel, Locator.text(`pnpm ${id} --watch`))).toExist()

  it.effect('selects the call it names once the home has said which calls wait, and answers that one', () =>
    cold('two', (w) =>
      Effect.gen(function* () {
        const reading = waitingOn([first])
        yield* shows(w, { ...reading, waiting: { calls: [first], known: false } })
        yield* w.expect(panel).toBeAbsent()
        yield* w.showChat(waitingOn([first, second]))
        yield* asksAbout(w, 'two')
        yield* roomy(w)
        yield* pause
        yield* w.press(button('Now'))
        assert.strictEqual(answersTaken(w)?.call, 'two')
      }),
    ),
  )

  it.effect('selects the call it names in a chat that already shows another', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* shows(w, waitingOn([first, second]))
        yield* asksAbout(w, 'one')
        yield* tapped(w, 'two')
        yield* shows(w, waitingOn([first, second]))
        yield* asksAbout(w, 'two')
      }),
    ),
  )

  it.effect('offers no other call when the one it names was answered, until the user asks for the next', () =>
    cold('two', (w) =>
      Effect.gen(function* () {
        yield* shows(w, waitingOn([first], [resolved(second, { state: 'allowed', choice: 'now' })]))
        yield* sees(w, 'Answered on computer')
        yield* w.expect(button('Now')).toBeAbsent()
        yield* w.press(button('Review next'))
        yield* w.expect(review).toExist()
      }),
    ),
  )
})

describe('a call that needs the user’s OK', () => {
  it.effect('sends exactly the answer pressed, with the pattern shown', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* shows(w, waitingOn([held('test')]))
        yield* roomy(w)
        yield* pause
        yield* sees(w, 'pnpm test *')
        yield* w.press(button('Next pattern'))
        yield* sees(w, 'pnpm *')
        yield* w.press(button('Always'))
        assert.deepStrictEqual(answersTaken(w), { call: 'test', choice: 'always', patterns: ['pnpm *'] })
      }),
    ),
  )

  it.effect('sends one pattern for each command of a compound call', () =>
    opened((w) =>
      Effect.gen(function* () {
        const compound = held(
          'test',
          {},
          {
            command: 'pnpm test && git push',
            commands: [
              ['pnpm', 'test'],
              ['git', 'push'],
            ],
            choices: [
              [0, 0],
              [1, 1],
            ],
            pick: 0,
          },
        )
        yield* shows(w, waitingOn([compound]))
        yield* roomy(w)
        yield* pause
        yield* w.press(button('This session'))
        assert.deepStrictEqual(answersTaken(w), {
          call: 'test',
          choice: 'session',
          patterns: ['pnpm test', 'git push'],
        })
      }),
    ),
  )

  it.effect('offers no lasting answer for a call that names no pattern', () =>
    opened((w) =>
      Effect.gen(function* () {
        const unnamed = held('test', {}, { commands: undefined, choices: undefined, pick: undefined })
        yield* shows(w, waitingOn([unnamed]))
        yield* roomy(w)
        yield* pause
        yield* w.expect(button('This session')).toBeAbsent()
        yield* w.expect(button('Always')).toBeAbsent()
        yield* w.press(button('Now'))
        assert.deepStrictEqual(answersTaken(w), { call: 'test', choice: 'now' })
      }),
    ),
  )

  it.effect('refuses with the words written for that call, apart from the message being written', () =>
    opened((w) =>
      Effect.gen(function* () {
        const inputs = Locator.tag('input')
        yield* shows(w, waitingOn([held('test')]))
        yield* w.type(inputs, 'Then the header')
        yield* roomy(w)
        yield* pause
        yield* w.press(button('Refuse with a reason…'))
        yield* w.type(nth(inputs, 0), 'Use the fake')
        yield* w.press(button('Back to the request'))
        yield* pause
        assert.strictEqual(yield* w.prop(inputs, 'value'), 'Then the header')
        yield* w.press(button('Refuse with a reason…'))
        yield* pause
        yield* w.press(button('Refuse'))
        assert.deepStrictEqual(answersTaken(w), { call: 'test', choice: 'refuse', words: 'Use the fake' })
        assert.strictEqual(yield* w.prop(nth(inputs, 1), 'value'), 'Then the header')
      }),
    ),
  )

  it.effect('cannot answer the next call with a second tap on the last one', () =>
    opened((w) =>
      Effect.gen(function* () {
        const [first, second] = [held('one'), held('two')]
        yield* shows(w, waitingOn([first, second]))
        yield* roomy(w)
        yield* w.press(button('Now'))
        assert.throws(() => answersTaken(w))
        yield* pause
        yield* w.press(button('Now'))
        assert.isTrue(yield* disabled(w, 'Now'))
        const answer = w.take('chat', ({ asked }) => asked === 'answer')
        assert.strictEqual(answer.answered?.call, 'one')
        yield* w.answer(answer, undefined)
        const done = resolved(first, { state: 'allowed', choice: 'now' })
        yield* w.showChat(waitingOn([second], [done]))
        yield* sees(w, 'Allowed once')
        yield* sees(w, '1 request left')
        yield* w.expect(button('Now')).toBeAbsent()
        yield* w.press(button('Review next'))
        const now = Locator.inside(review, button('Now'))
        yield* w.press(now)
        assert.throws(() => answersTaken(w))
        yield* pause
        yield* w.press(now)
        assert.strictEqual(answersTaken(w)?.call, 'two')
      }),
    ),
  )

  it.effect('closes its review when the computer answers it, and says so while others wait', () =>
    opened((w) =>
      Effect.gen(function* () {
        const [first, second] = [held('one'), held('two')]
        yield* shows(w, waitingOn([first, second]))
        yield* roomy(w, { lines: 12 })
        yield* w.press(button('Review'))
        yield* w.expect(review).toExist()
        const done = resolved(first, { state: 'allowed', choice: 'session' })
        yield* w.showChat(waitingOn([second], [done]))
        yield* w.expect(review).toBeAbsent()
        yield* sees(w, 'Answered on computer')
        yield* w.showChat(waitingOn([], [done, resolved(second, { state: 'refused', choice: 'refuse' })]))
        yield* w.expect(panel).toBeAbsent()
        yield* w.expect(testId('permission-outcome')).toBeAbsent()
      }),
    ),
  )

  it.effect('does not show a refused call as running while its agent goes on', () =>
    opened((w) =>
      Effect.gen(function* () {
        const [first, second] = [held('one'), held('two')]
        const refused = {
          ...first,
          waiting: 0,
          approval: { state: 'refused', choice: 'refuse' },
        } as ChatCallRow
        yield* shows(w, waitingOn([second], [refused]))
        yield* sees(w, 'Did not run')
        yield* w.expect(Locator.inside(testId('chat-call'), testId('chat-spinner'))).toBeAbsent()
      }),
    ),
  )

  it.effect('selects the waiting call the user taps, and keeps it while others come and go', () =>
    opened((w) =>
      Effect.gen(function* () {
        const [first, second, third] = [held('one'), held('two'), held('three')]
        yield* shows(w, waitingOn([first, second]))
        yield* roomy(w)
        yield* w.press(nth(testId('chat-waiting-call'), 1))
        yield* w.showChat(waitingOn([second, third], [resolved(first, { state: 'cancelled' })]))
        yield* roomy(w)
        yield* pause
        yield* w.press(button('Refuse'))
        assert.deepStrictEqual(answersTaken(w), { call: 'two', choice: 'refuse' })
      }),
    ),
  )

  it.effect('says when an answer may be lost, and takes another', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* shows(w, waitingOn([held('test')]))
        yield* roomy(w)
        yield* pause
        yield* w.press(button('Now'))
        yield* w.refuse(
          w.take('chat', ({ asked }) => asked === 'answer'),
          'the connection closed',
        )
        yield* sees(w, 'Could not send your answer')
        yield* w.press(testId('chat-press-bar-details-toggle'))
        yield* sees(w, 'the connection closed')
        yield* w.press(button('Refuse'))
        assert.strictEqual(answersTaken(w)?.choice, 'refuse')
      }),
    ),
  )

  it.effect('shows a failed answer inside its review sheet, keeps picks, and shares one failure state', () =>
    opened((w) =>
      Effect.gen(function* () {
        const [first, second] = [held('one'), held('two')]
        const barInReview = Locator.inside(review, testId('chat-press-bar'))
        yield* shows(w, waitingOn([first, second]))
        yield* roomy(w, { lines: 12 })
        yield* w.press(button('Review'))
        yield* w.expect(review).toExist()
        yield* w.press(Locator.inside(review, button('Next pattern')))
        yield* w.expect(Locator.inside(review, Locator.text('pnpm *'))).toExist()
        yield* pause
        yield* w.press(Locator.inside(review, button('This session')))
        yield* w.refuse(
          w.take('chat', ({ asked }) => asked === 'answer'),
          'the connection closed',
        )
        yield* w.expect(review).toExist()
        yield* w.expect(Locator.inside(review, Locator.text('pnpm *'))).toExist()
        yield* w.expect(barInReview).toExist()
        assert.strictEqual(yield* w.prop(barInReview, 'accessibilityRole'), 'alert')
        assert.strictEqual(yield* w.prop(barInReview, 'accessibilityLiveRegion'), 'polite')
        yield* w
          .expect(Locator.inside(Locator.inside(review, Locator.tag('scroll')), testId('chat-press-bar')))
          .toBeAbsent()
        yield* w.expect(Locator.inside(barInReview, Locator.text('Could not send your answer'))).toExist()
        yield* w.press(Locator.inside(review, testId('chat-press-bar-details-toggle')))
        yield* w.expect(Locator.inside(barInReview, Locator.text('the connection closed'))).toExist()

        yield* w.press(Locator.inside(review, button('Close review')))
        yield* w.expect(review).toBeAbsent()
        yield* w.expect(testId('chat-press-bar')).toExist()
        yield* sees(w, 'the connection closed')

        yield* w.press(button('Review'))
        yield* w.expect(barInReview).toExist()
        yield* w.press(Locator.inside(review, testId('chat-press-bar-dismiss')))
        yield* w.expect(testId('chat-press-bar')).toBeAbsent()
        yield* w.press(Locator.inside(review, button('Close review')))
        yield* w.expect(testId('chat-press-bar')).toBeAbsent()

        yield* w.press(button('Review'))
        yield* pause
        yield* w.press(Locator.inside(review, button('Now')))
        yield* w.refuse(
          w.take('chat', ({ asked }) => asked === 'answer'),
          'daemon refused',
        )
        yield* w.expect(barInReview).toExist()
        yield* w.press(Locator.inside(review, button('Refuse')))
        yield* w.expect(testId('chat-press-bar')).toBeAbsent()
        assert.deepStrictEqual(answersTaken(w), { call: 'one', choice: 'refuse' })
      }),
    ),
  )

  it.effect('does not show another call’s or older failure inside a review sheet', () =>
    opened((w) =>
      Effect.gen(function* () {
        const [first, second] = [held('one'), held('two')]
        const barInReview = Locator.inside(review, testId('chat-press-bar'))
        yield* shows(w, {
          ...waitingOn([first, second]),
          state: { status: 'working', since: now, stopTarget: { conversation: 'one', entry: 1 } },
        })
        yield* roomy(w, { lines: 12 })
        yield* w.press(button('Review'))
        yield* pause
        yield* w.press(Locator.inside(review, button('Now')))
        yield* w.refuse(
          w.take('chat', ({ asked }) => asked === 'answer'),
          'first failed',
        )
        yield* w.expect(barInReview).toExist()
        yield* w.press(Locator.inside(review, button('Close review')))
        yield* w.press(button('Next call'))
        yield* roomy(w, { lines: 12 })
        yield* w.press(button('Review'))
        yield* w.expect(barInReview).toBeAbsent()
        yield* w.press(Locator.inside(review, button('Close review')))
        yield* w.expect(testId('chat-press-bar')).toExist()

        yield* w.press(button('Stop'))
        yield* w.press(Locator.inside(testId('chat-stop'), button('Stop')))
        yield* w.refuse(
          w.take('chat', ({ asked }) => asked === 'stop'),
          'stop refused',
        )
        yield* w.expect(testId('chat-press-bar')).toExist()
        yield* w.press(button('Review'))
        yield* w.expect(barInReview).toBeAbsent()
        yield* w.press(Locator.inside(review, button('Close review')))
        yield* w.expect(testId('chat-press-bar')).toExist()

        yield* w.press(testId('chat-press-bar-dismiss'))
        yield* w.expect(testId('chat-press-bar')).toBeAbsent()
        yield* w.type(Locator.tag('input'), 'hello')
        yield* w.press(button('Steer'))
        yield* w.replyTo(
          w.take('request', ({ command }) => command.cmd === 'submit_prompt'),
          { event: 'submit_result', delivered: false, message: 'send refused' },
        )
        yield* w.expect(testId('chat-press-bar')).toExist()
        yield* w.press(button('Review'))
        yield* w.expect(barInReview).toBeAbsent()
        yield* w.press(Locator.inside(review, button('Close review')))
        yield* w.expect(testId('chat-press-bar')).toExist()
      }),
    ),
  )

  it.effect('leaves the message field in place, with its keyboard, as calls and notices come and go', () =>
    opened((w) =>
      Effect.gen(function* () {
        const field = Effect.map(w.all(Locator.tag('input')), ([node]) => node)
        const view = waitingOn([held('test')])
        yield* shows(w, waitingOn([]))
        const before = yield* field
        yield* w.showChat(view)
        yield* roomy(w)
        assert.strictEqual(yield* field, before)
        yield* w.showChat({ ...view, status: { _tag: 'Offline', reason: 'gone' } })
        assert.strictEqual(yield* field, before)
        yield* w.showChat(waitingOn([]))
        assert.strictEqual(yield* field, before)
      }),
    ),
  )

  it.effect('takes no answer while the home is away', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* shows(w, waitingOn([held('test')]))
        yield* roomy(w)
        yield* pause
        yield* w.showChat({ ...waitingOn([held('test')]), status: { _tag: 'Offline', reason: 'gone' } })
        assert.isTrue(yield* disabled(w, 'Now'))
      }),
    ),
  )

  it.effect('opens the folds over a waiting call to show it', () =>
    opened((w) =>
      Effect.gen(function* () {
        const agent = call('a', {
          kind: 'agent',
          name: 'Agent',
          status: 'running',
          to: 9,
          calls: { execute: 1 },
          waiting: 1,
        })
        const inside = held('test', { entry: 5 })
        const view = (more: Partial<ChatView> = {}): ChatView => ({
          ...waitingOn([], [agent]),
          waiting: { calls: [inside], known: true },
          ...more,
        })
        yield* shows(w, view())
        yield* w.press(button('Show the call in the chat'))
        assert.include(w.chats()[0]!.told, 'unfold a')
        yield* w.showChat(view({ unfolded: new Map([['a', { rows: [inside], reading: false }]]) }))
        yield* w.expect(testId('chat-waiting-call')).toExist()
      }),
    ),
  )
})

const working = (entry = 1, more: object = {}): Partial<ChatView> => ({
  state: {
    status: 'working',
    since: now,
    stopTarget: { conversation: 'one', entry },
    ...more,
  },
})
const victor = { id: 'victor', name: 'victor' }
const waits = (...texts: ReadonlyArray<string>) => ({
  inbox: texts.map((text) => ({ text, steer: false, author: victor })),
})
const field = Locator.tag('input')
const compactionAt = (event: 'compacting' | 'compaction_failed', text: string): ChatRow => ({
  _tag: 'notice',
  id: event,
  entry: 1,
  event,
  text,
})
const written = (w: World) => w.prop(field, 'value')
const dialog = testId('chat-stop')
const submitted = (w: World) => w.home(personal).request('submit_prompt')
const stopSent = (w: World) => w.take('chat', ({ asked }) => asked === 'stop')
const confirmStop = (w: World) =>
  Effect.andThen(w.press(button('Stop')), w.press(Locator.inside(dialog, button('Stop'))))

describe('the message field of a chat', () => {
  it.effect('keeps its words for each chat through Back', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* shows(w, chatOf([settled('t')]))
        yield* w.type(field, 'Then the header')
        yield* w.press(button('Back'))
        yield* w.press(Locator.text('Fix the gap'))
        yield* shows(w, chatOf([settled('t')]))
        assert.strictEqual(yield* written(w), 'Then the header')
      }),
    ),
  )

  it.effect('sends words again under the same request when their answer is lost, and keeps newer words', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* shows(w, chatOf([settled('t')]))
        yield* w.type(field, 'Fix the gap')
        yield* w.press(button('Send'))
        assert.strictEqual(yield* written(w), '')
        yield* w.type(field, 'And the docs')
        const first = submitted(w)
        yield* w.refuse(first, 'the connection closed')
        yield* sees(w, '“Fix the gap” is not confirmed yet.')
        assert.isTrue(yield* disabled(w, 'Send'))
        yield* w.home(personal).welcome(35)
        const again = submitted(w)
        assert.isDefined(first.requestId)
        assert.deepStrictEqual([again.requestId, again.command], [first.requestId, first.command])
        yield* w.replyTo(again, { event: 'submit_result', delivered: true })
        assert.strictEqual(yield* written(w), 'And the docs')
        yield* w.home(personal).welcome(35)
        assert.lengthOf(w.sent('submit_prompt'), 2)
        yield* w.press(button('Send'))
        assert.notStrictEqual(submitted(w).requestId, first.requestId)
      }),
    ),
  )

  it.effect(
    'keeps two messages in order through a drop and clears once a lost reply settles after the chat has it',
    () =>
      opened((w) =>
        Effect.gen(function* () {
          yield* shows(w, chatOf([settled('t')]))
          yield* w.type(field, 'First message')
          yield* w.press(button('Send'))
          const first = submitted(w)
          yield* w.type(field, 'Second message')
          assert.isTrue(yield* disabled(w, 'Send'))
          yield* w.showChat(chatOf([settled('t'), asked('u2', 'First message')]))
          yield* w.refuse(first, 'the connection closed')
          yield* sees(w, '“First message” is not confirmed yet.')
          assert.isTrue(yield* disabled(w, 'Send'))
          yield* w.home(personal).welcome(35)
          const resend = submitted(w)
          assert.strictEqual(resend.requestId, first.requestId)
          yield* w.replyTo(resend, { event: 'submit_result', delivered: true })
          yield* lacks(w, '“First message” is not confirmed yet.')
          assert.lengthOf(yield* w.all(Locator.text('First message')), 1)

          assert.strictEqual(yield* written(w), 'Second message')
          yield* w.press(button('Send'))
          const second = submitted(w)
          assert.notStrictEqual(second.requestId, first.requestId)
          assert.strictEqual(second.command['text'], 'Second message')
          yield* w.refuse(second, 'the connection closed')
          yield* w.home(personal).welcome(35)
          const secondResend = submitted(w)
          assert.strictEqual(secondResend.requestId, second.requestId)
          yield* w.replyTo(secondResend, { event: 'submit_result', delivered: true })
          assert.strictEqual(yield* written(w), '')
          assert.lengthOf(w.sent('submit_prompt'), 4)
        }),
      ),
  )

  it.effect('gives refused words back ahead of newer ones', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* shows(w, chatOf([settled('t')]))
        yield* w.type(field, 'Fix the gap')
        yield* w.press(button('Send'))
        yield* w.type(field, 'And the docs')
        yield* w.replyTo(submitted(w), {
          event: 'submit_result',
          delivered: false,
          message: 'the chat is closing',
        })
        yield* sees(w, 'Could not send')
        yield* w.press(testId('chat-press-bar-details-toggle'))
        yield* sees(w, 'the chat is closing')
        assert.strictEqual(yield* written(w), 'Fix the gap\n\nAnd the docs')
      }),
    ),
  )

  it.effect('stops with a blank field, steers with words, and holds them for the turn’s end', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* shows(w, chatOf([asked('u', 'Go on')], working()))
        yield* w.type(field, '  \n')
        yield* w.expect(button('Stop')).toExist()
        yield* w.type(field, 'Only the header')
        yield* w.expect(button('Stop')).toBeAbsent()
        yield* w.press(button('Steer'))
        const joins = submitted(w)
        assert.notProperty(joins.command, 'after_turn')
        yield* w.replyTo(joins, { event: 'submit_result', delivered: true })
        yield* w.expect(button('Stop')).toExist()
        for (const [event, payload] of [
          ['longPress', { x: 0, y: 0 }],
          ['accessibilityAction', { actionName: 'longpress' }],
        ] as const) {
          yield* w.type(field, 'Then the docs')
          yield* w.fire(button('Steer'), event, payload)
          const holds = submitted(w)
          assert.propertyVal(holds.command, 'after_turn', true)
          yield* w.replyTo(holds, { event: 'submit_result', delivered: true })
        }
      }),
    ),
  )
})

describe('a message not sent yet', () => {
  const draft = (generation: number, text: string, ...pictures: ReadonlyArray<string>) => ({
    session_id: ordinary.id,
    generation,
    text,
    pictures: pictures.map(shot),
  })
  const saving = (w: World) => w.home(personal).request('chat_draft_save')
  const saved = (w: World, call: ReturnType<typeof saving>, more: object = {}) =>
    w.replyTo(call, { event: 'chat_draft_save_result', generation: call.command['generation'], ...more })
  const pause = Effect.andThen(TestClock.adjust('400 millis'), TestHost.settle)
  const connects = (w: World, ...drafts: ReadonlyArray<ReturnType<typeof draft>>) =>
    Effect.gen(function* () {
      yield* w.home(personal).welcome(38)
      yield* w.home(personal).drafts(...drafts)
      yield* w.home(personal).sessions([ordinary])
    })
  /** Runs the app over the drafts an earlier run left, and answers with the ones it leaves. */
  const killed = <E>(left: ReadonlyArray<DraftCopy>, body: (w: World) => Effect.Effect<void, E, any>) =>
    Effect.gen(function* () {
      let leaves: ReadonlyArray<DraftCopy> = []
      yield* phone({ pairings: [personal], drafts: left }, (w) =>
        Effect.ensuring(
          body(w),
          Effect.sync(() => (leaves = w.drafts())),
        ),
      )
      return leaves
    })
  const open = (w: World) =>
    Effect.andThen(w.press(Locator.text(ordinary.title)), shows(w, chatOf([settled('t')])))
  const words = (text: string, ...pictures: ReadonlyArray<string>) => ({
    text,
    pictures: pictures.map(shot),
  })

  it.effect(
    'is on the phone at once, goes home after a pause, and leaves the phone when the home has it',
    () =>
      phone({ pairings: [personal] }, (w) =>
        Effect.gen(function* () {
          yield* connects(w)
          yield* open(w)
          yield* w.type(field, 'Fix')
          assert.deepStrictEqual(w.drafts()[0]?.words, words('Fix'))
          yield* w.type(field, 'Fix the gap')
          assert.isEmpty(w.sent('chat_draft_save'))
          yield* pause
          const save = saving(w)
          assert.deepInclude(save.command, {
            session_id: ordinary.id,
            generation: 1,
            text: 'Fix the gap',
            pictures: [],
          })
          yield* w.type(field, 'Fix the gap now')
          yield* pause
          yield* saved(w, save)
          assert.deepStrictEqual(w.drafts()[0]?.words, words('Fix the gap now'))
          yield* pause
          const next = saving(w)
          assert.deepInclude(next.command, { generation: 2, text: 'Fix the gap now' })
          yield* saved(w, next)
          assert.isEmpty(w.drafts())
          yield* pause
          assert.lengthOf(w.sent('chat_draft_save'), 2)
        }),
      ),
  )

  it.effect('comes back after the app was killed, and goes home then', () =>
    Effect.gen(function* () {
      const left = yield* killed([], (w) =>
        Effect.gen(function* () {
          yield* w.home(personal).welcome(38)
          yield* w.home(personal).sessions([ordinary])
          yield* open(w)
          yield* w.type(field, 'Written on the train')
        }),
      )
      const after = yield* killed(left, (w) =>
        Effect.gen(function* () {
          yield* connects(w)
          yield* open(w)
          assert.strictEqual(yield* written(w), 'Written on the train')
          yield* pause
          yield* saved(w, saving(w))
        }),
      )
      assert.isEmpty(after)
    }),
  )

  it.effect('shows and edits what another device wrote, and keeps its pictures', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* connects(w, draft(4, '**Match** [Picture 1]', 'a'))
        yield* open(w)
        assert.strictEqual(yield* written(w), '**Match** [Picture 1]')
        yield* w.expect(button('Remove picture')).toExist()
        yield* w.type(field, '**Match** [Picture 1] today')
        yield* pause
        const save = saving(w)
        assert.deepInclude(save.command, {
          generation: 5,
          text: '**Match** [Picture 1] today',
          pictures: ['a'],
        })
        yield* saved(w, save)
        yield* w.home(personal).draft(draft(5, '**Match** [Picture 1] today', 'a'))
        yield* w.home(personal).draft(draft(6, 'Never mind'))
        assert.strictEqual(yield* written(w), 'Never mind')
        yield* w.expect(button('Remove picture')).toBeAbsent()
        yield* pause
        assert.lengthOf(w.sent('chat_draft_save'), 1)
        assert.isEmpty(w.drafts())
      }),
    ),
  )

  it.effect('saves over a newer draft it had not heard of while the user types', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* connects(w)
        yield* open(w)
        yield* w.type(field, 'Mine')
        yield* pause
        yield* saved(w, saving(w), { stale: true, generation: 7, error: 'the draft is already at 7' })
        assert.deepInclude(saving(w).command, { generation: 8, text: 'Mine' })
      }),
    ),
  )

  it.effect('puts the home’s words first when both changed while apart', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* connects(w, draft(1, 'Fix the gap'))
        yield* open(w)
        yield* w.home(personal).offline()
        yield* w.type(field, 'Fix the gap and the docs')
        yield* pause
        assert.isEmpty(w.sent('chat_draft_save'))
        yield* connects(w, draft(2, 'From the desk [Picture 1]', 'a'))
        assert.strictEqual(yield* written(w), 'From the desk [Picture 1]\n\nFix the gap and the docs')
        yield* pause
        assert.deepInclude(saving(w).command, { generation: 3, pictures: ['a'] })
      }),
    ),
  )

  it.effect('empties at the home at once when it is sent, and returns unsent if the app is killed', () =>
    Effect.gen(function* () {
      const left = yield* killed([], (w) =>
        Effect.gen(function* () {
          yield* connects(w, draft(1, 'Fix the gap'))
          yield* open(w)
          yield* w.press(button('Send'))
          const emptied = saving(w)
          assert.deepInclude(emptied.command, { generation: 2, text: '', pictures: [] })
          yield* saved(w, emptied)
          yield* w.type(field, 'And the docs')
        }),
      )
      const after = yield* killed(left, (w) =>
        Effect.gen(function* () {
          yield* connects(w, draft(2, ''))
          yield* open(w)
          assert.strictEqual(yield* written(w), 'Fix the gap\n\nAnd the docs')
          yield* sees(w, '1 message back in your draft')
          assert.isEmpty(w.sent('submit_prompt'))
          yield* pause
          yield* saved(w, saving(w))
          yield* w.press(button('Send'))
          yield* saved(w, saving(w))
          yield* w.replyTo(submitted(w), { event: 'submit_result', delivered: true })
        }),
      )
      assert.isEmpty(after)
    }),
  )

  it.effect('goes with its chat', () =>
    Effect.gen(function* () {
      const left = yield* killed([], (w) =>
        Effect.gen(function* () {
          yield* w.home(personal).welcome(38)
          yield* w.home(personal).sessions([ordinary])
          yield* open(w)
          yield* w.type(field, 'Too late')
        }),
      )
      assert.lengthOf(left, 1)
      const chatClosed = yield* killed(left, (w) =>
        Effect.gen(function* () {
          yield* w.home(personal).welcome(38)
          yield* w.home(personal).drafts()
          yield* w.home(personal).sessions([])
          yield* pause
          yield* saved(w, saving(w), { closed: true, error: 'the chat is closed' })
        }),
      )
      assert.isEmpty(chatClosed)
    }),
  )

  it.effect('stays on the phone for a home too old to keep it', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).welcome(37)
        yield* w.home(personal).sessions([ordinary])
        yield* open(w)
        yield* w.type(field, 'Fix the gap')
        yield* pause
        assert.isEmpty(w.sent('chat_draft_save'))
        assert.deepStrictEqual(w.drafts()[0]?.words, words('Fix the gap'))
        yield* w.press(button('Send'))
        yield* w.replyTo(submitted(w), { event: 'submit_result', delivered: true })
        assert.isEmpty(w.drafts())
      }),
    ),
  )
})

it.effect('stops a compaction it was asked for, and has nothing to stop in one while idle', () =>
  opened((w) =>
    Effect.gen(function* () {
      const compacting = compactionAt('compacting', 'Compacting')
      const target = { conversation: 'one', entry: 1 }
      yield* shows(w, chatOf([compacting], { state: { status: 'compacting', compaction: 'idle' } }))
      yield* w.expect(button('Stop')).toBeAbsent()
      yield* w.showChat(
        chatOf([compacting], { state: { status: 'compacting', compaction: 'request', stopTarget: target } }),
      )
      yield* w.type(field, 'And then the docs')
      yield* w.press(button('Queue'))
      assert.propertyVal(submitted(w).command, 'text', 'And then the docs')
      yield* confirmStop(w)
      assert.deepStrictEqual(stopSent(w).stopped?.target, target)
      yield* w.showChat(chatOf([compactionAt('compaction_failed', 'Compaction failed: stopped')]))
      yield* sees(w, 'Compaction failed: stopped')
      yield* w.expect(button('Continue')).toBeAbsent()
    }),
  ),
)

const shot = (id: string) => ({ id, media_type: 'image/png', width: 2880, height: 1800 })
const loads = (w: World, id: string) =>
  w.take('fetchImage', ({ source }) => source.cmd === 'chat_picture' && source.picture_id === id)
const tile = (name: string) => role('imagebutton', name)
const draw = (w: World, ...names: ReadonlyArray<string>) =>
  Effect.forEach(names, (name) =>
    w.fire(role('image', name), 'layout', { layout: { x: 0, y: 0, width: 72, height: 72 } }),
  )
const pictureSources = (w: World) =>
  Effect.map(w.all(Locator.tag('image')), (images) =>
    images.flatMap(({ props }) => {
      const uri = (props?.['source'] as { uri?: string } | undefined)?.uri
      return uri?.startsWith('shot:') ? [uri] : []
    }),
  )

describe('the pictures of a message', () => {
  it.effect(
    'load once drawn, open full screen on the one pressed, and load anew when the chat opens again',
    () =>
      opened((w) =>
        Effect.gen(function* () {
          yield* shows(w, chatOf([asked('u', 'Match these', { pictures: [shot('a'), shot('b')] })]))
          assert.isEmpty(w.pending())
          yield* draw(w, 'Picture 1', 'Picture 2')
          yield* w.answer(loads(w, 'b'), 'shot:b')
          yield* w.answer(loads(w, 'a'), 'shot:a')
          yield* w.press(tile('Picture 2'))
          assert.deepStrictEqual(yield* galleryIn(w), {
            pictures: [
              { url: 'shot:a', name: 'Picture 1' },
              { url: 'shot:b', name: 'Picture 2' },
            ],
            at: 1,
          })
          yield* w.press(button('Done'))
          yield* w.press(button('Back'))
          yield* w.press(Locator.text('Fix the gap'))
          yield* shows(w, chatOf([asked('u', '', { pictures: [shot('a')] })]))
          yield* w.expect(copies).toBeAbsent()
          yield* draw(w, 'Picture')
          yield* w.answer(loads(w, 'a'), 'shot:a')
        }),
      ),
  )

  it.effect('are chips where the message names them, which open full screen', () =>
    opened((w) =>
      Effect.gen(function* () {
        const text = 'Is [Picture 2] like [Picture 1], or [Picture 3]?'
        yield* shows(w, chatOf([asked('u', text, { pictures: [shot('a'), shot('b')] })]))
        yield* sees(w, 'Is \u00a0Picture 2\u00a0 like \u00a0Picture 1\u00a0, or [Picture 3]?')
        yield* draw(w, 'Picture 1', 'Picture 2')
        yield* w.answer(loads(w, 'a'), 'shot:a')
        yield* w.answer(loads(w, 'b'), 'shot:b')
        yield* w.press(button('Picture 2'))
        assert.deepInclude(yield* galleryIn(w), { at: 1 })
      }),
    ),
  )

  it.effect('say why one is missing, and try again when asked or when the home is back', () =>
    opened((w) =>
      Effect.gen(function* () {
        const view = chatOf([asked('u', 'Match these', { pictures: [shot('a'), shot('b')] })])
        yield* shows(w, view)
        yield* draw(w, 'Picture 1', 'Picture 2')
        yield* w.refuseImage(loads(w, 'b'), 'the picture b is not in this chat')
        yield* sees(w, 'Couldn’t load 1 picture: the picture b is not in this chat')
        yield* w.expect(button('Try again')).toBeAbsent()
        yield* w.refuse(loads(w, 'a'), 'Mac went offline')
        yield* w.press(button('Try again'))
        yield* w.refuse(loads(w, 'a'), 'Mac went offline')
        yield* w.showChat({ ...view, status: { _tag: 'Offline', reason: 'gone' } })
        yield* w.showChat(view)
        yield* w.answer(loads(w, 'a'), 'shot:a')
        yield* w.expect(tile('Picture 1')).toExist()
        assert.isEmpty(w.pending())
      }),
    ),
  )
})

describe('stopping a chat', () => {
  const interrupted = (requestId: string, ...texts: ReadonlyArray<string>): ChatRow => ({
    _tag: 'notice',
    id: `stop/${requestId}`,
    entry: 2,
    event: 'interrupted',
    text: 'victor stopped the turn',
    author: victor,
    requestId,
    withdrawn: texts.map((text) => ({ author: victor, text })),
  })

  it.effect('gives the queued messages back once, ahead of newer words, and shows where they start', () =>
    opened((w) =>
      Effect.gen(function* () {
        const rows = [asked('u', 'Go on')]
        yield* shows(w, chatOf(rows, working(1, waits('First', 'Second'))))
        yield* w.press(button('Stop'))
        yield* sees(w, 'Your 2 queued messages return to the message field.')
        yield* w.press(button('Keep working'))
        yield* w.expect(dialog).toBeAbsent()
        yield* confirmStop(w)
        const { stopped: stop } = stopSent(w)
        assert.deepStrictEqual(stop?.target, { conversation: 'one', entry: 1 })
        yield* w.type(field, 'Newer')
        const after = chatOf([...rows, interrupted(stop!.requestId, 'First', 'Second'), stopped])
        yield* w.showChat(after)
        yield* w.showChat({ ...after })
        assert.strictEqual(yield* written(w), 'First\n\nSecond\n\nNewer')
        yield* sees(w, '2 messages back in your draft')
        yield* w.press(button('Show start'))
        assert.strictEqual(yield* written(w), 'First\n\nSecond\n\nNewer')
        assert.lengthOf(w.sent('submit_prompt'), 0)
        yield* w.expect(button('Continue')).toExist()
        yield* w.expect(button('Send')).toExist()
        yield* w.type(field, 'First\n\nSecond')
        yield* lacks(w, '2 messages back in your draft')
      }),
    ),
  )

  it.effect('keeps the returned messages and a key pressed as they come back', () =>
    opened((w) =>
      Effect.gen(function* () {
        const rows = [asked('u', 'Go on')]
        yield* shows(w, chatOf(rows, working(1, waits('First', 'Second'))))
        yield* confirmStop(w)
        const { requestId } = stopSent(w).stopped!
        yield* w.showChat(chatOf([...rows, interrupted(requestId, 'First', 'Second'), stopped]))
        yield* w.type(field, 'N')
        yield* w.type(field, 'Ne')
        assert.strictEqual(yield* written(w), 'First\n\nSecond\n\nNe')
        yield* sees(w, '2 messages back in your draft')
        yield* w.type(field, 'First\n\nSecond\n\nNew')
        assert.strictEqual(yield* written(w), 'First\n\nSecond\n\nNew')
        yield* lacks(w, '2 messages back in your draft')
        yield* w.type(field, 'New')
        assert.strictEqual(yield* written(w), 'New')
      }),
    ),
  )

  it.effect('lets the user replace the returned messages at once', () =>
    opened((w) =>
      Effect.gen(function* () {
        const rows = [asked('u', 'Go on')]
        yield* shows(w, chatOf(rows, working(1, waits('First'))))
        yield* confirmStop(w)
        const { requestId } = stopSent(w).stopped!
        yield* w.showChat(chatOf([...rows, interrupted(requestId, 'First'), stopped]))
        yield* w.fire(field, 'selectionChange', { selection: { start: 0, end: 5 } })
        yield* w.type(field, 'N')
        assert.strictEqual(yield* written(w), 'N')
        yield* lacks(w, 'back in your draft')
      }),
    ),
  )

  it.effect('keeps the answers to a waiting call in reach beside the pictures it gave back', () =>
    opened((w) =>
      Effect.gen(function* () {
        const rows = [asked('u', 'Go on')]
        yield* shows(w, chatOf(rows, working()))
        yield* confirmStop(w)
        const notice = interrupted(stopSent(w).stopped!.requestId)
        const withdrawn = [{ author: victor, text: 'Like this', pictures: [shot('a')] }]
        yield* w.showChat(chatOf([...rows, { ...notice, withdrawn } as ChatRow, stopped]))
        yield* w.showChat(waitingOn([held('test')]))
        yield* roomy(w, { room: 600 })
        yield* w.expect(button('More answers')).toExist()
        yield* w.press(button('Remove picture'))
        yield* w.expect(button('This session')).toExist()
      }),
    ),
  )

  it.effect('gives pictures back in order, takes one off, and sends the rest with no words', () =>
    opened((w) =>
      Effect.gen(function* () {
        const rows = [asked('u', 'Go on')]
        const stopAnd = (...taken: ReadonlyArray<readonly [string, ReadonlyArray<string>]>) =>
          Effect.gen(function* () {
            yield* w.showChat(chatOf(rows, working()))
            yield* confirmStop(w)
            const notice = interrupted(stopSent(w).stopped!.requestId)
            const withdrawn = taken.map(([text, ids]) => ({ author: victor, text, pictures: ids.map(shot) }))
            yield* w.showChat(chatOf([...rows, { ...notice, withdrawn } as ChatRow, stopped]))
          })
        yield* shows(w, chatOf(rows))
        yield* stopAnd(['Like this', ['a', 'b']], ['', ['c']])
        yield* sees(w, '2 messages back in your draft')
        assert.strictEqual(yield* written(w), 'Like this')
        yield* draw(w, 'Picture 1', 'Picture 2', 'Picture 3')
        for (const id of ['c', 'a', 'b']) yield* w.answer(loads(w, id), `shot:${id}`)
        assert.deepStrictEqual(yield* pictureSources(w), ['shot:a', 'shot:b', 'shot:c'])
        yield* w.press(button('Remove picture 2'))
        assert.deepStrictEqual(yield* pictureSources(w), ['shot:a', 'shot:c'])
        yield* lacks(w, 'back in your draft')
        yield* w.type(field, '')
        yield* w.press(button('Send'))
        const sent = submitted(w)
        assert.deepInclude(sent.command, { text: '', pictures: ['a', 'c'] })
        assert.isEmpty(yield* pictureSources(w))

        yield* stopAnd(['', ['b']])
        yield* sees(w, '1 message back in your draft')
        yield* w.expect(button('Show start')).toBeAbsent()
        yield* w.replyTo(sent, { event: 'submit_result', delivered: false, message: 'it is closing' })
        assert.deepStrictEqual(yield* pictureSources(w), ['shot:a', 'shot:c', 'shot:b'])
      }),
    ),
  )

  it.effect('keeps pictures with their words when a send is refused or its answer is lost', () =>
    opened((w) =>
      Effect.gen(function* () {
        const rows = [asked('u', 'Go on')]
        yield* shows(w, chatOf(rows, working()))
        yield* confirmStop(w)
        const notice = interrupted(stopSent(w).stopped!.requestId)
        const withdrawn = [{ author: victor, text: 'Like this', pictures: [shot('a')] }]
        yield* w.showChat(chatOf([...rows, { ...notice, withdrawn } as ChatRow, stopped]))
        yield* w.press(button('Send'))
        yield* w.replyTo(submitted(w), { event: 'submit_result', delivered: false, message: 'it is closing' })
        assert.strictEqual(yield* written(w), 'Like this')
        yield* w.expect(button('Remove picture')).toExist()
        yield* w.press(button('Send'))
        const first = submitted(w)
        yield* w.refuse(first, 'the connection closed')
        yield* w.home(personal).welcome(35)
        const again = submitted(w)
        assert.deepStrictEqual([again.requestId, again.command], [first.requestId, first.command])
        assert.deepInclude(again.command, { text: 'Like this', pictures: ['a'] })
        yield* w.replyTo(again, { event: 'submit_result', delivered: true })
        yield* w.expect(button('Remove picture')).toBeAbsent()
      }),
    ),
  )

  it.effect('returns the messages of a stop whose answer was lost, and never stops again by itself', () =>
    opened((w) =>
      Effect.gen(function* () {
        const rows = [asked('u', 'Go on')]
        yield* shows(w, chatOf(rows, working(1, waits('First'))))
        yield* confirmStop(w)
        const stop = stopSent(w)
        yield* w.refuse(stop, 'the connection closed')
        yield* sees(w, 'Could not stop')
        yield* w.press(testId('chat-press-bar-details-toggle'))
        yield* sees(w, 'the connection closed')
        yield* w.press(button('Back'))
        yield* w.home(personal).welcome(35)
        yield* w.press(Locator.text('Fix the gap'))
        yield* shows(w, chatOf([...rows, interrupted(stop.stopped!.requestId, 'First'), stopped]))
        assert.throws(() => stopSent(w))
        assert.strictEqual(yield* written(w), 'First')
      }),
    ),
  )

  it.effect('leaves the words that another stop took back out of the message field', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* shows(w, chatOf([asked('u', 'Go on')], working(1, waits('First'))))
        yield* w.showChat(chatOf([asked('u', 'Go on'), interrupted('desktop', 'First'), stopped]))
        assert.strictEqual(yield* written(w), '')
      }),
    ),
  )

  it.effect('drops its question when the turn ends first, so it cannot stop the next one', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* shows(w, chatOf([asked('u', 'Go on')], working(1)))
        yield* w.press(button('Stop'))
        yield* w.showChat(chatOf([asked('u', 'Go on'), settled('t'), asked('u2', 'Next')], working(9)))
        yield* w.expect(dialog).toBeAbsent()
        yield* sees(w, 'That turn already ended')
        yield* confirmStop(w)
        assert.strictEqual(stopSent(w).stopped?.target.entry, 9)
      }),
    ),
  )
})

describe('the approval rules of a home', () => {
  it.effect('lists each rule with where it applies, and revokes one', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        const rule = {
          id: 'r-1',
          tool: 'Bash',
          pattern: 'pnpm test *',
          scope: 'always',
          made_in: 's-1',
          made_at: '2026-11-02T11:50:00Z',
        }
        yield* w.home(personal).welcome(35)
        yield* w.home(personal).sessions([ordinary])
        yield* w.press(role('tab', 'Pairings'))
        yield* w.press(button('Approvals'))
        const rules = [rule, { ...rule, id: 'r-2', pattern: '', scope: 'session', made_in: 's-9' }]
        yield* w.replyTo(w.home(personal).request('approval_rules'), { event: 'chat_result', rules })
        yield* sees(w, 'every Bash call')
        const shown = yield* w.texts(testId('approval-rule'))
        assert.include(shown[0], 'Always, in every chat · made in Fix the gap · Today, ')
        assert.include(shown[1], 'This session · made in a closed chat')
        yield* w.press(nth(button('Revoke'), 0))
        const revoke = w.home(personal).request('approval_rule_revoke')
        assert.strictEqual((revoke.command as { id?: unknown }).id, 'r-1')
        yield* w.replyTo(revoke, { event: 'chat_result' })
        yield* w.replyTo(w.home(personal).request('approval_rules'), { event: 'chat_result' })
        yield* sees(w, 'No rules. Answering a call with This session or Always makes one.')
      }),
    ),
  )
})

describe('a chat as a tree', () => {
  const homeHasTrees = 46
  const placeAt = (entry: number, after: number, text: string, more: object = {}): TreePlace => ({
    entry,
    after,
    said: text,
    pictures: 0,
    added: 0,
    removed: 0,
    goesOn: true,
    whyNot: '',
    ...more,
  })
  const quotes = 'Teach it quotes'
  const faster = 'Make it faster'
  const tree = treeOf([
    placeAt(1, 0, 'Find out why'),
    placeAt(3, 1, quotes),
    placeAt(5, 1, faster, { added: 1200, removed: 3 }),
  ])
  const first = [asked('u1', 'Find out why'), said('a1', 'A margin.'), settled('t1')]
  const versions = [3, 5]
  const second = [asked('u2', quotes, { entry: 3, versions }), said('a2', 'Slower.'), settled('t2')]
  const third = [asked('u3', faster, { entry: 5, versions }), said('a3', 'Still slow.'), settled('t3')]
  const state = { status: 'idle' as const, place: 5, branches: 2, writesNotes: true }
  const latest = chatOf([...first, ...third], { state, tree })
  const lookedAt = (place: number, rows: ReadonlyArray<ChatRow>, from = latest): ChatView => ({
    ...from,
    looked: { place, rows, older: { more: false, reading: false } },
  })
  const atQuotes = lookedAt(3, [...first, ...second])
  const atFirst = lookedAt(1, first)
  const branches = button('Show the tree')
  const back = button('Back to latest')
  const panelAt = testId('chat-place-panel')
  const summarize = button('Summarize')
  const inSheet = Locator.inside(testId('chat-sheet'), field)
  const reply = (message: object) => ({
    event: 'chat_rows_page',
    page: new Uint8Array(deflateRawSync(JSON.stringify(message))),
  })
  const changed = (...paths: ReadonlyArray<string>) =>
    reply({
      changes: paths.length,
      added: 2,
      removed: 1,
      left_out: 0,
      files: paths.map((path) => ({ path, added: 2, removed: 1 })),
    })
  const filesAsked = (w: World) => w.home(personal).request('chat_point_files')
  const told = (w: World) => w.chats()[0]!.told

  const chatWith = <E>(body: (w: World) => Effect.Effect<void, E, any>, view = latest) =>
    opened((w) =>
      Effect.gen(function* () {
        yield* w.home(personal).welcome(homeHasTrees)
        yield* shows(w, view)
        yield* body(w)
      }),
    )
  const choosesQuotes = (w: World, from = latest) =>
    Effect.gen(function* () {
      yield* w.press(branches)
      yield* w.fire(testId('chat-tree-rows'), 'layout', { layout: { x: 0, y: 0, width: 390, height: 700 } })
      yield* w.press(button(quotes))
      yield* w.showChat(lookedAt(3, [...first, ...second], from))
    })
  const edits = (w: World) =>
    Effect.gen(function* () {
      yield* w.press(nth(button('Edit message'), 1))
      yield* w.showChat(atFirst)
    })

  it.effect('shows a place chosen in the tree without moving the chat, and comes back', () =>
    chatWith((w) =>
      Effect.gen(function* () {
        yield* w.type(field, 'My own draft')
        yield* choosesQuotes(w)
        yield* w.expect(testId('chat-tree')).toBeAbsent()
        assert.include(told(w), 'look 3')
        yield* sees(w, 'Slower.')
        yield* lacks(w, 'Still slow.')
        yield* sees(w, 'Go on in this branch')
        assert.strictEqual(yield* written(w), 'My own draft')
        assert.lengthOf(w.sent('submit_prompt'), 0)
        yield* w.press(back)
        yield* w.showChat(latest)
        assert.strictEqual(told(w).at(-1), 'look latest')
        yield* sees(w, 'Still slow.')
        yield* w.expect(panelAt).toBeAbsent()
        assert.strictEqual(yield* written(w), 'My own draft')
      }),
    ),
  )

  it.effect('sends from another place once when the answer is lost, with its files and summary', () =>
    chatWith((w) =>
      Effect.gen(function* () {
        yield* choosesQuotes(w)
        const files = filesAsked(w)
        assert.deepInclude(files.command, { place: 3 })
        yield* w.replyTo(files, changed('src/list.txt'))
        yield* sees(w, 'list.txt')
        yield* w.press(button('Restore files'))
        yield* w.press(summarize)
        const note = w.home(personal).request('chat_note')
        assert.deepInclude(note.command, { place: 3 })
        yield* w.type(field, 'Use the crate')
        assert.isTrue(yield* disabled(w, 'Send'))
        yield* w.replyTo(note, { event: 'chat_result', note: 'It was slower.' })
        yield* w.press(button('Edit the summary'))
        yield* w.type(inSheet, ' It was slower, by half. ')
        yield* w.press(button('Done'))
        yield* w.press(button('Send'))
        const sent = submitted(w)
        const takes = { place: 3, note: 'It was slower, by half.', restore_files: true }
        assert.deepInclude(sent.command, { text: 'Use the crate', ...takes })
        yield* w.expect(panelAt).toBeAbsent()
        yield* sees(w, 'Slower.')

        yield* w.refuse(sent, 'the connection closed')
        yield* w.home(personal).welcome(homeHasTrees)
        const again = submitted(w)
        assert.deepStrictEqual([again.requestId, again.command], [sent.requestId, sent.command])
        yield* w.replyTo(again, { event: 'submit_result', delivered: true })
        const row = asked('u4', 'Use the crate', {
          entry: 7,
          note: 'It was slower, by half.',
          restored: { changes: 1, after: 3 },
        })
        yield* w.showChat(
          chatOf([...first, ...second, row], { state: { ...state, place: 7, branches: 2 }, tree }),
        )
        yield* sees(w, 'Back in this branch')
        yield* w.expect(button('1 file went back')).toExist()
        yield* w.press(button('The agent got a summary'))
        yield* sees(w, 'It was slower, by half.')
        assert.lengthOf(w.sent('submit_prompt'), 2)
      }),
    ),
  )

  it.effect('writes a new version of a message, and keeps the changed words when the user leaves it', () =>
    chatWith((w) =>
      Effect.gen(function* () {
        yield* w.type(field, 'My own draft')
        yield* edits(w)
        assert.include(told(w), 'look 1')
        yield* sees(w, 'New version of “Make it faster”')
        assert.strictEqual(yield* written(w), faster)
        yield* w.type(field, 'Make it twice as fast')
        assert.strictEqual(w.drafts()[0]?.words.text, 'My own draft\n\nMake it twice as fast')
        yield* w.press(button('Send'))
        assert.deepInclude(submitted(w).command, { text: 'Make it twice as fast', place: 1 })
        assert.strictEqual(yield* written(w), 'My own draft')
      }),
    ),
  )

  it.effect('puts the changed words of a version in the draft when the user goes back to the latest', () =>
    chatWith((w) =>
      Effect.gen(function* () {
        yield* edits(w)
        yield* w.press(back)
        assert.strictEqual(yield* written(w), '')
        yield* w.showChat(latest)
        yield* edits(w)
        yield* w.type(field, 'Make it twice as fast')
        yield* w.press(back)
        assert.strictEqual(yield* written(w), 'Make it twice as fast')
      }),
    ),
  )

  it.effect('steps between the versions of a message to the newest message after each', () =>
    chatWith(
      (w) =>
        Effect.gen(function* () {
          yield* sees(w, '2/2')
          assert.isTrue(yield* disabled(w, 'Next version'))
          yield* w.press(button('Previous version'))
          assert.include(told(w), 'look 4')
        }),
      chatOf([...first, ...third], {
        state,
        tree: treeOf([
          placeAt(1, 0, 'Find out why'),
          placeAt(3, 1, quotes),
          placeAt(4, 3, 'And then'),
          placeAt(5, 1, faster),
        ]),
      }),
    ),
  )

  it.effect('looks at the place again with the words, summary and files of a send that did not go', () =>
    chatWith((w) =>
      Effect.gen(function* () {
        yield* w.type(field, 'My own draft')
        yield* edits(w)
        yield* w.replyTo(filesAsked(w), changed('a.txt', 'b.txt'))
        yield* w.press(button('Restore files'))
        yield* w.type(field, 'Make it twice as fast')
        yield* w.press(button('Send'))
        yield* w.replyTo(submitted(w), { event: 'submit_result', delivered: false, message: 'not now' })
        yield* sees(w, 'Could not go back')
        yield* w.press(testId('chat-press-bar-details-toggle'))
        yield* sees(w, 'not now')
        yield* sees(w, 'New version of “Make it faster”')
        assert.strictEqual(yield* written(w), 'Make it twice as fast')
        yield* w.replyTo(filesAsked(w), changed('a.txt', 'b.txt'))
        yield* w.expect(button('Keep current files')).toExist()
        yield* w.press(button('Send'))
        const sent = submitted(w)
        assert.deepInclude(sent.command, { place: 1, restore_files: true })
        yield* w.replyTo(sent, { event: 'submit_result', delivered: true })
        const stayed: ChatRow = {
          _tag: 'notice',
          id: 'stayed',
          entry: 7,
          event: 'interrupted',
          text: 'The chat did not go on from there',
          author: victor,
          requestId: sent.requestId!,
          withdrawn: [{ author: victor, text: 'Make it twice as fast' }],
        }
        yield* w.showChat(chatOf([...latest.rows, stayed], { state, tree }))
        yield* sees(w, 'Could not go back')
        yield* w.press(testId('chat-press-bar-details-toggle'))
        yield* sees(w, 'The chat did not go on from there')
        assert.strictEqual(yield* written(w), 'Make it twice as fast')
        yield* w.expect(panelAt).toExist()
        yield* w.press(back)
        assert.include(yield* written(w), 'My own draft')
      }),
    ),
  )

  it.effect('keeps the place of a refused send after the chat went on elsewhere', () =>
    chatWith((w) =>
      Effect.gen(function* () {
        yield* edits(w)
        yield* w.type(field, 'Make it twice as fast')
        const elsewhere = lookedAt(1, first, { ...latest, state: { ...latest.state!, place: 7 } })
        yield* w.showChat(elsewhere)
        yield* w.press(button('Send'))
        yield* w.showChat({ ...elsewhere })
        yield* w.replyTo(submitted(w), { event: 'submit_result', delivered: false, message: 'not now' })
        yield* sees(w, 'New version of “Make it faster”')
        assert.strictEqual(yield* written(w), 'Make it twice as fast')
      }),
    ),
  )

  it.effect('says why files stay and no summary comes, and keeps the words of a refused send', () =>
    chatWith((w) =>
      Effect.gen(function* () {
        yield* choosesQuotes(w)
        const why = 'another agent works in this folder'
        yield* w.replyTo(filesAsked(w), { event: 'chat_rows_result', error: why })
        yield* sees(w, `Files stay: ${why}`)
        yield* w.press(summarize)
        yield* w.replyTo(w.home(personal).request('chat_note'), {
          event: 'chat_result',
          error: 'the agent is busy',
        })
        yield* sees(w, 'No summary: the agent is busy')
        yield* w.type(field, 'Use the crate')
        yield* w.press(button('Send'))
        const sent = submitted(w)
        assert.deepInclude(sent.command, { place: 3 })
        assert.notProperty(sent.command, 'restore_files')
        assert.notProperty(sent.command, 'note')
        yield* w.replyTo(sent, { event: 'submit_result', delivered: false, message: 'not now' })
        assert.strictEqual(yield* written(w), 'Use the crate')
        yield* sees(w, 'Go on in this branch')
        yield* w.press(button('Send'))
        yield* w.replyTo(submitted(w), { event: 'submit_result', delivered: true })
        const crate = 'Use the crate'
        yield* w.showChat(
          chatOf([...first, ...second, asked('u4', crate, { entry: 7 })], {
            state: { ...state, place: 7 },
            tree: treeOf([...tree.places.values(), placeAt(7, 3, crate)]),
          }),
        )
        yield* w.expect(panelAt).toBeAbsent()
        yield* sees(w, 'Back in this branch')
      }),
    ),
  )

  it.effect('finds a file among many in the sheet, and shows its change', () =>
    chatWith((w) =>
      Effect.gen(function* () {
        yield* choosesQuotes(w)
        const paths = Array.from({ length: 1200 }, (_, at) => `src/part${at % 12}/file${at}.ts`)
        yield* w.replyTo(filesAsked(w), changed(...paths))
        yield* w.press(button('1,200 files stay as they are now. Show the changes'))
        yield* w.fire(testId('chat-changed-files'), 'layout', {
          layout: { x: 0, y: 0, width: 390, height: 600 },
        })
        yield* w.expect(testId('chat-changed-file')).toBeAbsent()
        yield* w.type(inSheet, 'file777.')
        yield* w.press(button(/^src\/part9\/file777\.ts/))
        const diff = w.home(personal).request('chat_file_diff')
        assert.deepInclude(diff.command, { place: 3, path: 'src/part9/file777.ts' })
        yield* w.replyTo(diff, reply({ patch: '@@ -1 +1 @@\n-slow\n+fast' }))
        yield* sees(w, '-slow')
        yield* w.type(inSheet, 'nowhere')
        yield* sees(w, 'No file has that name.')
      }),
    ),
  )

  const readOnly = chatOf(latest.rows, {
    state,
    tree: treeOf([
      placeAt(1, 0, 'Find out why'),
      placeAt(3, 1, quotes, {
        goesOn: false,
        whyNot: 'No agent can go on from this message, so you can only read it.',
      }),
      placeAt(5, 1, faster),
    ]),
  })
  it.effect('only reads a branch that cannot go on', () =>
    chatWith(
      (w) =>
        Effect.gen(function* () {
          yield* choosesQuotes(w, readOnly)
          yield* sees(w, 'Can’t go on from here')
          yield* sees(w, 'No agent can go on from this message, so you can only read it.')
          yield* w.expect(field).toBeAbsent()
          yield* w.expect(summarize).toBeAbsent()
          yield* w.press(back)
          yield* w.expect(field).toExist()
        }),
      readOnly,
    ),
  )

  const writesNone = chatOf(latest.rows, { state: { ...state, writesNotes: false }, tree })
  it.effect('offers a summary only while the agent writes them', () =>
    chatWith(
      (w) =>
        Effect.gen(function* () {
          yield* choosesQuotes(w, writesNone)
          yield* sees(w, 'The agent forgets')
          yield* w.expect(summarize).toBeAbsent()
          yield* w.showChat(atQuotes)
          yield* w.expect(summarize).toExist()
        }),
      writesNone,
    ),
  )

  const running = chatOf(latest.rows, {
    state: { ...state, status: 'working', since: now, stopTarget: { conversation: 'one', entry: 5 } },
    tree,
  })
  it.effect('stops the agent from another place, and counts the files again when it rests', () =>
    chatWith(
      (w) =>
        Effect.gen(function* () {
          yield* choosesQuotes(w, running)
          yield* w.type(field, 'Use the crate')
          yield* w.expect(button('Send')).toBeAbsent()
          yield* lacks(w, 'Working')
          yield* confirmStop(w)
          assert.deepStrictEqual(stopSent(w).stopped?.target, { conversation: 'one', entry: 5 })
          assert.isTrue(yield* disabled(w, 'Summarize'))
          yield* w.replyTo(filesAsked(w), changed('a.txt'))
          yield* w.showChat(atQuotes)
          yield* w.replyTo(filesAsked(w), changed('a.txt', 'b.txt'))
          yield* sees(w, '2 files')
          yield* w.expect(button('Send')).toExist()
        }),
      running,
    ),
  )

  it.effect('asks for the files of a place again once the chat’s outpost is back', () =>
    chatWith((w) =>
      Effect.gen(function* () {
        yield* choosesQuotes(w, { ...latest, status: { _tag: 'Away', reason: 'the bridge closed' } })
        yield* w.replyTo(filesAsked(w), {
          event: 'chat_rows_result',
          success: false,
          error: 'Studio is away',
        })
        yield* sees(w, 'Files stay: Studio is away')
        yield* w.showChat(atQuotes)
        yield* w.replyTo(filesAsked(w), changed('a.txt', 'b.txt'))
        yield* sees(w, '2 files')
        yield* lacks(w, 'Files stay')
      }),
    ),
  )

  it.effect('shows no going back in a chat whose home does not say where it is', () =>
    chatWith(
      (w) =>
        Effect.gen(function* () {
          yield* sees(w, 'Still slow.')
          yield* w.expect(button('Show the tree')).toBeAbsent()
          yield* w.expect(button('Edit message')).toBeAbsent()
          yield* w.expect(testId('chat-versions')).toBeAbsent()
          yield* w.expect(testId('chat-departure')).toBeAbsent()
        }),
      chatOf([...first, ...third]),
    ),
  )
})

describe('inline visuals in an assistant reply', () => {
  const openedWithFiles = <E>(body: (w: World) => Effect.Effect<void, E, any>, api = homeFilesApi) =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).welcome(api)
        yield* w.home(personal).sessions([ordinary])
        yield* w.press(Locator.text(ordinary.title))
        yield* body(w)
      }),
    )

  const savedPicture = (name: string, path: string, mediaType: string, bytes: number) => ({
    name,
    kind: HomeGatewayFileKind.Picture,
    mediaType,
    bytes,
    copyMadeAt: null,
    path,
    uri: `file:///cache/${path}`,
    keptUntil: now + 7 * 24 * 60 * 60_000,
  })

  const openLinkFor = (w: World, entryId: string, target: string) => {
    const found = w
      .openedLinks()
      .findLast(
        (opened) => opened.open && opened.link.target === target && opened.link.shownBy.entry_id === entryId,
      )
    if (found === undefined)
      throw new Error(
        `no open link for ${entryId}/${target}; links: ${JSON.stringify(
          w.openedLinks().map(({ link, open }) => ({ link, open })),
        )}`,
      )
    return found
  }

  const deliverFile = (
    w: World,
    entryId: string,
    target: string,
    news: Parameters<ReturnType<World['openedLinks']>[number]['tell']>[0],
  ) =>
    Effect.andThen(
      Effect.sync(() => openLinkFor(w, entryId, target).tell(news)),
      w.settle,
    )

  it.effect(
    'renders a Mermaid diagram through Owner once settled, opens it in zoom on press, and avoids re-rendering',
    () =>
      openedWithFiles((w) =>
        Effect.gen(function* () {
          const diagram = 'graph TD\n  A-->B'
          const svg = '<svg viewBox="0 0 120 60" data-chat-diagram="1"></svg>'
          const markdown = `Flow:\n\n\`\`\`mermaid\n${diagram}\n\`\`\``
          yield* shows(
            w,
            chatOf([asked('u', 'Draw it'), said('m-1', markdown, { streaming: true })], {
              state: { status: 'working', since: now },
            }),
          )
          yield* w.expect(testId('diagram-renderer')).toBeAbsent()

          const settledView = chatOf([asked('u', 'Draw it'), said('m-1', markdown), settled('t-1')])
          yield* w.showChat(settledView)
          assert.strictEqual((yield* w.all(testId('diagram-renderer'))).length, 1)
          yield* w.fire(testId('diagram-renderer'), 'message', { data: JSON.stringify({ svg }) })
          yield* w.expect(testId('diagram-renderer')).toBeAbsent()
          assert.include(yield* htmlIn(w, testId('ask-diagram')), svg)

          yield* w.showChat({ ...settledView })
          yield* w.expect(testId('diagram-renderer')).toBeAbsent()

          yield* w.press(testId('ask-diagram'))
          assert.include(yield* htmlIn(w, testId('zoom')), svg)
          yield* w.press(button('Done'))
          yield* w.expect(testId('zoom')).toBeAbsent()
        }),
      ),
  )

  it.effect(
    'loads local raster images via openFile, closes each stream, preserves message identity, and opens data URLs in zoom',
    () =>
      openedWithFiles((w) =>
        Effect.gen(function* () {
          const pngOneBase64 = 'cG5nLW9uZQ=='
          const pngTwoBase64 = 'cG5nLXR3bw=='
          const gifBase64 =
            'R0lGODlhAQABAIAAAAAAAP///yH5BAAKAAAALAAAAAABAAEAAAICRAEAIfkEAAoAAAAsAAAAAAEAAQAAAgJMAQA7'
          const pngOneBytes = fromBase64(pngOneBase64)
          const pngTwoBytes = fromBase64(pngTwoBase64)
          const gifBytes = fromBase64(gifBase64)

          const firstMessage = 'First:\n\n![before](shot.png)\n\n![motion](clip.gif)'
          yield* shows(
            w,
            chatOf([asked('u-1', 'Show first'), said('m-1', firstMessage, { streaming: true })], {
              state: { status: 'working', since: now },
            }),
          )
          assert.isEmpty(w.openedLinks())

          const rows = [
            asked('u-1', 'Show first'),
            said('m-1', firstMessage),
            settled('t-1'),
            asked('u-2', 'Show second'),
            said('m-2', 'Second:\n\n![after](shot.png)'),
            settled('t-2'),
          ]
          yield* w.showChat(chatOf(rows))
          assert.deepStrictEqual(
            w.openedLinks().map(({ pairingId, link }) => ({ pairingId, ...link })),
            [
              {
                pairingId: personal.id,
                target: 'shot.png',
                shownBy: { session_id: 's-1', entry_id: 'm-1' },
              },
              {
                pairingId: personal.id,
                target: 'clip.gif',
                shownBy: { session_id: 's-1', entry_id: 'm-1' },
              },
              {
                pairingId: personal.id,
                target: 'shot.png',
                shownBy: { session_id: 's-1', entry_id: 'm-2' },
              },
            ],
          )

          const firstShot = savedPicture('shot.png', 'm1/shot.png', 'image/png', pngOneBytes.length)
          const firstClip = savedPicture('clip.gif', 'm1/clip.gif', 'image/gif', gifBytes.length)
          const secondShot = savedPicture('shot.png', 'm2/shot.png', 'image/png', pngTwoBytes.length)
          yield* deliverFile(w, 'm-1', 'shot.png', { _tag: 'Receiving', file: firstShot, received: 0 })
          assert.isTrue(openLinkFor(w, 'm-1', 'shot.png').open)
          yield* w.expect(role('image', 'before')).toBeAbsent()
          yield* deliverFile(w, 'm-1', 'shot.png', { _tag: 'Saved', file: firstShot })
          yield* deliverFile(w, 'm-1', 'clip.gif', { _tag: 'Receiving', file: firstClip, received: 0 })
          yield* deliverFile(w, 'm-1', 'clip.gif', { _tag: 'Saved', file: firstClip })
          yield* deliverFile(w, 'm-2', 'shot.png', { _tag: 'Receiving', file: secondShot, received: 0 })
          yield* deliverFile(w, 'm-2', 'shot.png', { _tag: 'Saved', file: secondShot })

          assert.deepStrictEqual(
            w.openedLinks().map(({ open }) => open),
            [false, false, false],
          )
          assert.strictEqual(yield* w.prop(role('image', 'before'), 'source'), firstShot.uri)
          assert.strictEqual(yield* w.prop(role('image', 'motion'), 'source'), firstClip.uri)
          assert.strictEqual(yield* w.prop(role('image', 'after'), 'source'), secondShot.uri)
          assert.isEmpty(w.pending())

          yield* w.fire(role('image', 'before'), 'load', {
            source: { uri: firstShot.uri, width: 640, height: 320 },
          })
          assert.strictEqual(yield* w.prop(role('image', 'before'), 'aspectRatio'), 2)

          yield* w.showChat(chatOf(rows))
          assert.lengthOf(w.openedLinks(), 3)

          yield* w.press(role('imagebutton', 'Open motion full screen'))
          yield* w.refuse(
            w.take('readFileBytes', ({ path }) => path === firstShot.path),
            'cached image evicted',
          )
          yield* w.answer(
            w.take('readFileBytes', ({ path }) => path === firstClip.path),
            gifBytes,
          )
          assert.deepStrictEqual(yield* galleryIn(w), {
            pictures: [{ url: `data:image/gif;base64,${gifBase64}`, name: 'motion' }],
            at: 0,
          })
          yield* w.press(button('Done'))
          yield* w.expect(testId('zoom')).toBeAbsent()

          yield* w.press(role('imagebutton', 'Open motion full screen'))
          yield* w.answer(
            w.take('readFileBytes', ({ path }) => path === firstShot.path),
            pngOneBytes,
          )
          yield* w.answer(
            w.take('readFileBytes', ({ path }) => path === firstClip.path),
            gifBytes,
          )
          assert.deepStrictEqual(yield* galleryIn(w), {
            pictures: [
              { url: `data:image/png;base64,${pngOneBase64}`, name: 'before' },
              { url: `data:image/gif;base64,${gifBase64}`, name: 'motion' },
            ],
            at: 1,
          })
          yield* w.press(button('Done'))
          yield* w.expect(testId('zoom')).toBeAbsent()

          yield* w.press(role('imagebutton', 'Open after full screen'))
          yield* w.refuse(
            w.take('readFileBytes', ({ path }) => path === secondShot.path),
            'Could not read cached image',
          )
          yield* w.expect(testId('zoom')).toBeAbsent()
          yield* sees(w, 'Could not read cached image')

          yield* w.press(role('imagebutton', 'Open after full screen'))
          yield* w.answer(
            w.take('readFileBytes', ({ path }) => path === secondShot.path),
            pngTwoBytes,
          )
          assert.deepStrictEqual(yield* galleryIn(w), {
            pictures: [{ url: `data:image/png;base64,${pngTwoBase64}`, name: 'after' }],
            at: 0,
          })
        }),
      ),
  )

  it.effect('never calls openFile for remote, data:, non-raster, or off-screen images', () =>
    openedWithFiles((w) =>
      Effect.gen(function* () {
        const older = [
          asked('u-old', 'Earlier'),
          said('m-old', '![archived](old.png)'),
          settled('t-old'),
          ...Array.from({ length: 100 }, (_, index) => asked(`u-${index}`, `History message ${index}`)),
        ]
        const latest = said(
          'm-now',
          [
            '![remote](https://example.com/pic.png)',
            '![plain http](http://example.com/pic.jpg)',
            '![inline](data:image/png;base64,abc)',
            '![vector](diagram.svg)',
          ].join('\n\n'),
        )
        const length = 6000
        const scrolledTo = (y: number) =>
          w.fire(feed, 'scroll', {
            x: 0,
            y,
            width: 390,
            height: 500,
            contentWidth: 390,
            contentHeight: length,
          })
        yield* w.showChat(chatOf([...older, latest, settled('t-now')]))
        yield* w.fire(feed, 'layout', { layout: { x: 0, y: 0, width: 390, height: 500 } })
        yield* w.fire(feed, 'contentSizeChange', { width: 390, height: length })
        yield* scrolledTo(length - 500)
        assert.isEmpty(w.openedLinks())
        yield* w.expect(role('link', 'remote')).toExist()
        yield* w.expect(role('link', 'plain http')).toExist()
        yield* w.expect(role('link', 'vector')).toExist()
        yield* sees(w, 'This image opens on your computer.')

        yield* scrolledTo(3000)
        yield* scrolledTo(0)
        assert.deepStrictEqual(
          w.openedLinks().map(({ link }) => link),
          [{ target: 'old.png', shownBy: { session_id: 's-1', entry_id: 'm-old' } }],
        )
      }),
    ),
  )

  it.effect('keeps local raster images as links on homes before homeFilesApi', () =>
    openedWithFiles(
      (w) =>
        Effect.gen(function* () {
          yield* shows(w, chatOf([asked('u-1', 'Show'), said('m-1', '![before](shot.png)'), settled('t-1')]))
          assert.isEmpty(w.openedLinks())
          yield* w.expect(role('link', 'before')).toExist()
        }),
      homeFilesApi - 1,
    ),
  )

  it.effect(
    'shows an error when loading fails, aborts non-picture files on Receiving, and separates manual retry from reconnect retry',
    () =>
      openedWithFiles((w) =>
        Effect.gen(function* () {
          const view = chatOf([
            asked('u-1', 'Show them'),
            said('m-1', '![gone](gone.png)\n\n![flaky](flaky.png)\n\n![raw](scan.tiff)'),
            settled('t-1'),
          ])
          yield* shows(w, view)

          const tiffLink = openLinkFor(w, 'm-1', 'scan.tiff')
          yield* deliverFile(w, 'm-1', 'scan.tiff', {
            _tag: 'Receiving',
            file: {
              ...savedPicture('scan.tiff', 'm1/scan.tiff', 'image/tiff', 12_000_000),
              kind: HomeGatewayFileKind.Other,
            },
            received: 0,
          })
          assert.isFalse(tiffLink.open)
          yield* sees(w, 'This image opens on your computer.')
          yield* w.expect(button('Try again')).toBeAbsent()

          yield* deliverFile(w, 'm-1', 'gone.png', {
            _tag: 'Failed',
            message: 'ai-sandbox is unreachable',
            refused: true,
          })
          yield* deliverFile(w, 'm-1', 'flaky.png', {
            _tag: 'Failed',
            message: 'Mac went offline',
            refused: false,
          })
          assert.deepStrictEqual(
            w.openedLinks().map(({ open }) => open),
            [false, false, false],
          )
          yield* sees(w, 'ai-sandbox is unreachable')
          yield* sees(w, 'Mac went offline')
          assert.lengthOf(yield* w.all(button('Try again')), 2)

          yield* w.showChat({ ...view, status: { _tag: 'Offline', reason: 'gone' } })
          yield* w.showChat(view)
          assert.deepStrictEqual(
            w
              .openedLinks()
              .slice(3)
              .map(({ link }) => link.target),
            ['flaky.png'],
          )
          const savedFlaky = savedPicture('flaky.png', 'm1/flaky.png', 'image/png', 4)
          yield* deliverFile(w, 'm-1', 'flaky.png', { _tag: 'Saved', file: savedFlaky })
          assert.strictEqual(yield* w.prop(role('image', 'flaky'), 'source'), savedFlaky.uri)
          assert.lengthOf(yield* w.all(button('Try again')), 1)

          yield* w.press(button('Try again'))
          assert.deepStrictEqual(
            w
              .openedLinks()
              .slice(4)
              .map(({ link }) => link.target),
            ['gone.png'],
          )
          const savedGone = savedPicture('gone.png', 'm1/gone.png', 'image/png', 6)
          yield* deliverFile(w, 'm-1', 'gone.png', { _tag: 'Saved', file: savedGone })
          assert.strictEqual(yield* w.prop(role('image', 'gone'), 'source'), savedGone.uri)
          yield* w.expect(button('Try again')).toBeAbsent()
        }),
      ),
  )
})

describe('artifact links in a chat', () => {
  const policy = "default-src data: blob: 'unsafe-inline' 'unsafe-eval'; form-action 'none'; base-uri 'none'"
  const artifactId = 'art-m0qake'

  const serveArtifact = (
    w: World,
    html: string,
    { version, width = null }: { readonly version: number; readonly width?: number | null },
  ) =>
    Effect.gen(function* () {
      const bytes = new TextEncoder().encode(html)
      yield* w.replyTo(
        w.home(personal).request('artifact_get', (command) => command['offset'] === 0),
        {
          event: 'artifact_chunk',
          artifact_id: artifactId,
          version,
          offset: 0,
          size: bytes.length,
          sha256: bytesToHex(sha256(bytes)),
          ...(width === null ? {} : { width }),
          policy,
          data_base64: toBase64(bytes),
        },
      )
    })

  const artifactPageOf = (w: World) =>
    Effect.map(
      w.prop(testId('artifact'), 'page'),
      (shown) => shown as { readonly html: string; readonly baseUrl: string },
    )

  const nonceOf = (html: string) => /"nonce":"([0-9a-f]+)"/.exec(html)?.[1] ?? ''

  it.effect(
    'opens artifact links with or without a state without an askId, keeps comments working, refuses proposals, returns to the same chat, and leaves other links alone',
    () =>
      opened((w) =>
        Effect.gen(function* () {
          const reply = [
            `Compare [the prototype](attn://artifact/${artifactId}) and [layout B](attn://artifact/${artifactId}#b).`,
            'Read [the guide](https://example.com/guide).',
          ].join('\n\n')
          yield* shows(w, chatOf([asked('u-1', 'Show the layouts'), said('m-1', reply), settled('t-1')]))

          yield* w.press(role('link', 'the prototype'))
          yield* w.expect(Locator.text('Loading the artifact…')).toExist()
          yield* w.expect(role('tab', 'Queue')).toBeAbsent()
          yield* serveArtifact(
            w,
            '<!doctype html><html><head><meta name="viewport" content="width=device-width"></head><body><p>Grid prototype</p></body></html>',
            { version: 1, width: 1200 },
          )
          assert.deepStrictEqual(
            w.sent('artifact_get').map(({ command }) => command),
            [{ cmd: 'artifact_get', artifact_id: artifactId, offset: 0 }],
          )
          const plain = yield* artifactPageOf(w)
          assert.strictEqual(plain.baseUrl, `https://${artifactId}/`)
          assert.include(plain.html, `<meta http-equiv="Content-Security-Policy" content="${policy}">`)
          assert.include(plain.html, '<meta name="viewport" content="width=1200">')
          assert.notInclude(plain.html, 'history.replaceState')
          assert.include(plain.html, '<p>Grid prototype</p>')
          yield* w.expect(Locator.text('Version 1')).toExist()
          yield* w.expect(button('Answer')).toBeAbsent()
          yield* w.expect(testId('artifact-answer')).toBeAbsent()
          yield* w.expect(testId('artifact-proposal')).toBeAbsent()
          assert.deepStrictEqual(w.artifactWatches(), [`open ${artifactId}`])

          yield* w.press(button('Right arrow'))
          assert.match(w.injected().at(-1) ?? '', /"key":"ArrowRight","code":"ArrowRight"/)

          const nonce = nonceOf(plain.html)
          yield* w.artifactPage(JSON.stringify({ nonce, answer: { id: 1, question: 'q1', choice: 'Grid' } }))
          assert.strictEqual(w.injected().at(-1), answeredScript(1, 'this page was not opened from an ask'))
          yield* w.expect(testId('artifact-proposal')).toBeAbsent()
          yield* w.expect(testId('artifact-answer')).toBeAbsent()

          yield* w
            .home(personal)
            .artifactChanged(artifactId, { version: 1, withdrawn: false, receiver: true })
          yield* w.press(button('Comment'))
          yield* w.artifactPage(
            JSON.stringify({
              nonce,
              pick: {
                text: 'Grid prototype',
                path: 'body > p',
                box: { x: 10, y: 20, width: 120, height: 24 },
                window: { width: 390, height: 760 },
              },
            }),
          )
          yield* w.type(textbox('Comment'), 'wider gap')
          yield* w.press(button('Send 1 comment'))
          const commentSent = w.home(personal).request('artifact_comment')
          assert.deepStrictEqual(commentSent.command, {
            cmd: 'artifact_comment',
            artifact_id: artifactId,
            window: { width: 390, height: 760 },
            comments: [
              {
                version: 1,
                text: 'Grid prototype',
                path: 'body > p',
                box: { x: 10, y: 20, width: 120, height: 24 },
                words: 'wider gap',
              },
            ],
          })
          yield* w.replyTo(commentSent, { event: 'artifact_comment_result', artifact_id: artifactId })
          assert.deepStrictEqual(yield* w.texts(testId('comments-sent')), ['Sent 1 comment.'])

          yield* w.press(button('Done'))
          assert.deepStrictEqual(w.artifactWatches(), [`open ${artifactId}`, `close ${artifactId}`])
          yield* w.expect(testId('artifact-screen')).toBeAbsent()
          yield* w.expect(testId('chat')).toExist()
          yield* w.expect(role('link', 'the prototype')).toExist()
          assert.deepStrictEqual(
            w.chats().map(({ sessionId, open }) => [sessionId, open]),
            [['s-1', true]],
          )

          yield* w.press(role('link', 'layout B'))
          yield* serveArtifact(w, '<!doctype html><p>Layout B</p>', { version: 1 })
          const stateful = yield* artifactPageOf(w)
          assert.include(stateful.html, `history.replaceState(null,'','#'+"b")`)
          assert.include(stateful.html, '<p>Layout B</p>')
          yield* w.expect(button('Answer')).toBeAbsent()

          yield* w.home(personal).artifactChanged(artifactId, { version: 2, withdrawn: false })
          yield* w.press(button('New version 2'))
          yield* serveArtifact(w, '<!doctype html><p>Layout B v2</p>', { version: 2 })
          const updated = yield* artifactPageOf(w)
          assert.include(updated.html, `history.replaceState(null,'','#'+"b")`)
          assert.include(updated.html, '<p>Layout B v2</p>')
          yield* w.expect(Locator.text('Version 2')).toExist()

          yield* w.press(button('Done'))
          yield* w.expect(testId('artifact-screen')).toBeAbsent()
          yield* w.expect(testId('chat')).toExist()

          const requestsBeforeLink = w.sent('artifact_get').length
          yield* w.press(role('link', 'the guide'))
          yield* w.expect(testId('artifact-screen')).toBeAbsent()
          yield* w.expect(testId('chat')).toExist()
          assert.strictEqual(w.sent('artifact_get').length, requestsBeforeLink)
          assert.deepInclude(w.device.log(), { _tag: 'OpenURL', url: 'https://example.com/guide' })
        }),
      ),
  )
})

describe('attaching photos and files in a chat', () => {
  const openedAt = <E>(
    api: number,
    body: (w: World) => Effect.Effect<void, E, any>,
    shown: QueueSession = ordinary,
  ) =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).welcome(api)
        yield* w.home(personal).drafts()
        yield* w.home(personal).sessions([shown])
        yield* w.press(Locator.text(shown.title))
        yield* shows(w, chatOf([settled('t')]))
        yield* body(w)
      }),
    )

  const pickedPhoto = (name: string, path: string, size = 1200) => ({
    name,
    uri: `file:///cache/attn-files/uploads/${path}`,
    path,
    size,
    mediaType: 'image/jpeg',
    isImage: true,
    width: 1200,
    height: 900,
  })

  const pickedFile = (name: string, path: string, mediaType = 'application/pdf', size = 2400) => ({
    name,
    uri: `file:///cache/attn-files/uploads/${path}`,
    path,
    size,
    mediaType,
    isImage: false,
  })

  const pickWith = (
    w: World,
    source: 'photos' | 'camera' | 'files' | 'paste',
    label: string,
    files: ReadonlyArray<ReturnType<typeof pickedPhoto> | ReturnType<typeof pickedFile>>,
  ) =>
    Effect.gen(function* () {
      yield* w.press(testId('chat-attach'))
      yield* w.expect(testId('attach-sheet')).toExist()
      yield* w.press(button(label))
      yield* w.expect(testId('attach-sheet')).toBeAbsent()
      yield* w.answer(
        w.take('pickAttachments', (call) => call.source === source && call.mode === 'chat'),
        files,
      )
    })

  it.effect('hides Attach below homeAttachmentsApi and shows it in chats and bot chats at api 54', () =>
    Effect.gen(function* () {
      yield* openedAt(homeAttachmentsApi - 1, (w) => w.expect(testId('chat-attach')).toBeAbsent())
      yield* openedAt(homeAttachmentsApi, (w) =>
        Effect.gen(function* () {
          yield* w.expect(testId('chat-attach')).toExist()
          const covered = () => w.prop(testId('under-sheet'), 'importantForAccessibility')
          assert.strictEqual(yield* covered(), 'auto')
          yield* w.press(testId('chat-attach'))
          yield* w.expect(testId('attach-sheet')).toExist()
          assert.strictEqual(yield* covered(), 'no-hide-descendants')
          yield* w.press(button('Cancel'))
          yield* w.expect(testId('attach-sheet')).toBeAbsent()
          assert.strictEqual(yield* covered(), 'auto')
        }),
      )
      yield* openedAt(homeAttachmentsApi, (w) => w.expect(testId('chat-attach')).toExist(), {
        ...session('mira', 'Mira', 'idle'),
        kind: 'chat',
        bot: 'b-mira',
        description: 'Helper',
      })
    }),
  )

  it.effect(
    'attaches multiple photos with local previews, data-URL gallery, progress, upload gating, draft sync, and sends without prose',
    () =>
      openedAt(homeAttachmentsApi, (w) =>
        Effect.gen(function* () {
          w.setUploadDataUrl('shot-1.jpg', 'data:image/jpeg;base64,SHOT1')
          w.setUploadDataUrl('shot-2.jpg', 'data:image/jpeg;base64,SHOT2')
          yield* pickWith(w, 'photos', 'Photo Library', [
            pickedPhoto('shot-1.jpg', 'shot-1.jpg', 1000),
            pickedPhoto('shot-2.jpg', 'shot-2.jpg', 2000),
          ])
          assert.lengthOf(w.uploads(), 2)
          const [first, second] = w.uploads()
          assert.deepStrictEqual(first!.owner, { kind: 'chat', id: ordinary.id })
          assert.match(first!.attachmentId, /^[0-9a-f-]{36}$/)

          yield* w.expect(testId('chat-draft-pending-picture')).toHaveCount(2)
          assert.deepStrictEqual(yield* w.prop(button('Send'), 'accessibilityState'), {
            disabled: true,
            busy: true,
          })

          yield* first!.progress(500, 1000)
          yield* sees(w, '50%')

          yield* w.press(role('imagebutton', 'shot-1.jpg'))
          assert.deepStrictEqual(yield* galleryIn(w), {
            pictures: [
              { url: 'data:image/jpeg;base64,SHOT1', name: 'shot-1.jpg' },
              { url: 'data:image/jpeg;base64,SHOT2', name: 'shot-2.jpg' },
            ],
            at: 0,
          })
          yield* w.press(button('Done'))
          yield* w.expect(testId('zoom')).toBeAbsent()

          yield* first!.finish({ mediaType: 'image/jpeg', width: 1200, height: 900 })
          assert.deepStrictEqual(yield* w.prop(button('Send'), 'accessibilityState'), {
            disabled: true,
            busy: true,
          })
          yield* second!.finish({ mediaType: 'image/jpeg', width: 800, height: 600 })
          yield* w.expect(testId('chat-draft-pending-picture')).toBeAbsent()
          assert.deepStrictEqual(yield* w.prop(button('Send'), 'accessibilityState'), {
            disabled: false,
            busy: false,
          })

          const firstSave = w.home(personal).request('chat_draft_save')
          yield* w.replyTo(firstSave, {
            event: 'chat_draft_save_result',
            generation: firstSave.command['generation'],
          })
          yield* Effect.andThen(TestClock.adjust('400 millis'), TestHost.settle)
          const secondSave = w.home(personal).request('chat_draft_save')
          assert.deepStrictEqual(secondSave.command['pictures'], [first!.attachmentId, second!.attachmentId])
          yield* w.replyTo(secondSave, {
            event: 'chat_draft_save_result',
            generation: secondSave.command['generation'],
          })

          yield* w.press(button('Send'))
          const sent = submitted(w)
          assert.deepInclude(sent.command, {
            text: '',
            pictures: [first!.attachmentId, second!.attachmentId],
          })
          yield* w.replyTo(sent, { event: 'submit_result', delivered: true })
          assert.sameMembers(w.removedUploads(), ['shot-1.jpg', 'shot-2.jpg'])
        }),
      ),
  )

  it.effect(
    'brings non-image files and unsupported TIFFs as file chips separate from prose, handles camera and clipboard paste',
    () =>
      openedAt(homeAttachmentsApi, (w) =>
        Effect.gen(function* () {
          yield* w.type(field, 'Please review these')
          yield* pickWith(w, 'files', 'Choose file', [
            pickedFile('report.pdf', 'report.pdf', 'application/pdf', 4096),
            pickedFile('fax.tiff', 'fax.tiff', 'image/tiff', 8192),
          ])
          yield* w.expect(testId('chat-draft-file')).toHaveCount(2)
          yield* w.expect(testId('chat-draft-pending-picture')).toBeAbsent()
          assert.deepStrictEqual(yield* w.prop(button('Send'), 'accessibilityState'), {
            disabled: true,
            busy: true,
          })

          const [pdfUp, tiffUp] = w.uploads()
          yield* pdfUp!.finish({ mediaType: 'application/pdf' })
          yield* tiffUp!.finish({ mediaType: 'image/tiff' })
          yield* sees(w, 'Preparing…')
          assert.deepStrictEqual(yield* w.prop(button('Send'), 'accessibilityState'), {
            disabled: true,
            busy: true,
          })

          const [pdfBring, tiffBring] = w.brings()
          assert.strictEqual(pdfBring!.attachmentId, pdfUp!.attachmentId)
          assert.strictEqual(tiffBring!.attachmentId, tiffUp!.attachmentId)
          yield* pdfBring!.finish('/home/victor/.attn/brought/report.pdf')
          yield* tiffBring!.finish('/home/victor/.attn/brought/fax.tiff')
          assert.sameMembers(w.removedUploads(), ['report.pdf', 'fax.tiff'])
          assert.strictEqual(yield* written(w), 'Please review these')
          assert.deepStrictEqual(yield* w.prop(button('Send'), 'accessibilityState'), {
            disabled: false,
            busy: false,
          })

          yield* w.press(button('Remove fax.tiff'))
          assert.strictEqual(yield* written(w), 'Please review these')
          yield* w.expect(testId('chat-draft-file')).toHaveCount(1)

          yield* pickWith(w, 'paste', 'Paste photo', [])
          yield* sees(w, 'No image on the clipboard.')

          yield* pickWith(w, 'camera', 'Take photo', [pickedPhoto('cam.jpg', 'cam.jpg', 900)])
          yield* w.uploads().at(-1)!.finish({ mediaType: 'image/jpeg', width: 640, height: 480 })
          yield* pickWith(w, 'paste', 'Paste photo', [pickedPhoto('clip.png', 'clip.png', 700)])
          yield* w.uploads().at(-1)!.finish({ mediaType: 'image/png', width: 400, height: 300 })

          yield* w.press(button('Send'))
          const sent = submitted(w)
          assert.strictEqual(
            sent.command['text'],
            'Please review these\n\n`/home/victor/.attn/brought/report.pdf`',
          )
          assert.lengthOf(sent.command['pictures'] as ReadonlyArray<string>, 2)
        }),
      ),
  )

  it.effect(
    'retries transient failures on reconnect with the same id, allocates a fresh id after discard, aborts mid-chunk removals, and discards only unsent phone uploads',
    () =>
      openedAt(homeAttachmentsApi, (w) =>
        Effect.gen(function* () {
          yield* pickWith(w, 'photos', 'Photo Library', [
            pickedPhoto('flaky.jpg', 'flaky.jpg', 1000),
            pickedPhoto('refused.jpg', 'refused.jpg', 1000),
            pickedPhoto('cancel-me.jpg', 'cancel-me.jpg', 1000),
          ])
          const [flakyUp, refusedUp, cancelUp] = w.uploads()

          yield* w.press(button('Remove cancel-me.jpg'))
          assert.isTrue(cancelUp!.aborted)
          assert.deepInclude(w.discarded(), { pairingId: personal.id, attachmentId: cancelUp!.attachmentId })
          assert.include(w.removedUploads(), 'cancel-me.jpg')
          yield* cancelUp!.finish()
          yield* w.expect(testId('chat-draft-pending-picture')).toHaveCount(2)

          yield* flakyUp!.fail('connection dropped', false)
          yield* refusedUp!.fail(`attachment ${refusedUp!.attachmentId} was discarded`, true)
          yield* sees(w, 'Could not attach the picture')
          yield* w.press(testId('chat-press-bar-details-toggle'))
          yield* sees(w, 'connection dropped')
          yield* w.expect(button('Retry flaky.jpg')).toExist()
          yield* w.expect(button('Retry refused.jpg')).toExist()

          yield* w.home(personal).lost('offline')
          yield* w.home(personal).welcome(homeAttachmentsApi)
          yield* w.home(personal).drafts()
          assert.lengthOf(w.uploads(), 4)
          const resumedFlaky = w.uploads()[3]!
          assert.strictEqual(resumedFlaky.attachmentId, flakyUp!.attachmentId)
          yield* resumedFlaky.finish()

          yield* w.press(button('Retry refused.jpg'))
          assert.lengthOf(w.uploads(), 5)
          const freshRefused = w.uploads()[4]!
          assert.notStrictEqual(freshRefused.attachmentId, refusedUp!.attachmentId)
          assert.match(freshRefused.attachmentId, /^[0-9a-f-]{36}$/)
          yield* freshRefused.finish()

          yield* pickWith(w, 'files', 'Choose file', [pickedFile('log.txt', 'log.txt', 'text/plain', 500)])
          const logUp = w.uploads().at(-1)!
          yield* logUp.finish({ mediaType: 'text/plain' })
          const firstBring = w.brings().at(-1)!
          yield* firstBring.fail('agent disconnected', false)
          yield* w.expect(button('Retry log.txt')).toExist()
          yield* w.press(button('Retry log.txt'))
          assert.lengthOf(w.uploads(), 6)
          assert.lengthOf(w.brings(), 2)
          assert.strictEqual(w.brings()[1]!.attachmentId, logUp.attachmentId)
          yield* w.brings()[1]!.finish('/home/victor/.attn/brought/log.txt')

          const discardedBefore = w.discarded().length
          yield* w.press(button('Remove picture 1'))
          assert.strictEqual(w.discarded().length, discardedBefore + 1)
          assert.strictEqual(w.discarded().at(-1)?.attachmentId, flakyUp!.attachmentId)

          yield* w.press(button('Send'))
          const sent = submitted(w)
          yield* w.replyTo(sent, { event: 'submit_result', delivered: true })

          yield* w.showChat(chatOf([asked('u', 'Go on')], working()))
          yield* confirmStop(w)
          const notice: ChatRow = {
            _tag: 'notice',
            id: 'int-1',
            entry: 2,
            event: 'interrupted',
            text: 'victor stopped the turn',
            author: victor,
            requestId: stopSent(w).stopped!.requestId,
            withdrawn: [{ author: victor, text: '', pictures: [shot(freshRefused.attachmentId)] }],
          } as ChatRow
          yield* w.showChat(chatOf([asked('u', 'Go on'), notice, stopped]))
          const discardedBeforeWithdrawn = w.discarded().length
          yield* w.press(button('Remove picture'))
          assert.strictEqual(w.discarded().length, discardedBeforeWithdrawn)

          while (
            w.pending().some((call) => call.kind === 'request' && call.command.cmd === 'chat_draft_save')
          ) {
            const save = w.home(personal).request('chat_draft_save')
            yield* w.replyTo(save, {
              event: 'chat_draft_save_result',
              generation: save.command['generation'],
            })
          }
          yield* w.home(personal).draft({
            session_id: ordinary.id,
            generation: 99,
            text: '',
            pictures: [shot('desktop-pic-1')],
          })
          yield* w.press(button('Remove picture'))
          assert.strictEqual(w.discarded().length, discardedBeforeWithdrawn)
        }),
      ),
  )

  it.effect(
    'blocks Steer, Queue, and submit-from-field while uploading, summarizes mixed attachments on short screens, and isolates pairings',
    () =>
      phone({ pairings: [personal, linux] }, (w) =>
        Effect.gen(function* () {
          yield* w.home(personal).welcome(homeAttachmentsApi)
          yield* w.home(linux).welcome(homeAttachmentsApi)
          const secondChat: QueueSession = { ...ordinary, id: 's-2', title: 'Other thread' }
          yield* w.home(personal).sessions([ordinary])
          yield* w.home(linux).sessions([secondChat])

          yield* w.press(Locator.text(ordinary.title))
          yield* shows(w, chatOf([asked('u', 'Working')], working()))
          yield* w.type(field, 'Keep going')
          yield* pickWith(w, 'photos', 'Photo Library', [pickedPhoto('a.jpg', 'a.jpg', 1000)])
          yield* pickWith(w, 'files', 'Choose file', [pickedFile('b.pdf', 'b.pdf', 'application/pdf', 2000)])

          assert.deepStrictEqual(yield* w.prop(button('Steer'), 'accessibilityState'), {
            disabled: true,
            busy: true,
          })
          assert.isEmpty(w.sent('submit_prompt'))

          yield* w.fire(testId('chat-room'), 'layout', {
            layout: { x: 0, y: 0, width: 390, height: 110 },
          })
          yield* w.expect(button('1 picture, 1 file attached. Show')).toExist()
          yield* sees(w, '2 attachments')

          yield* w.press(button('Back'))
          yield* w.press(Locator.text(secondChat.title))
          yield* shows(w, chatOf([settled('t2')]))
          yield* w.expect(testId('chat-draft-pending-picture')).toBeAbsent()
          yield* w.expect(testId('chat-draft-file')).toBeAbsent()

          yield* w.press(button('Back'))
          yield* w.press(Locator.text(ordinary.title))
          yield* shows(w, chatOf([asked('u', 'Working')], working()))
          yield* w.fire(testId('chat-room'), 'layout', {
            layout: { x: 0, y: 0, width: 390, height: 700 },
          })
          yield* w.expect(testId('chat-draft-pending-picture')).toHaveCount(1)
          yield* w.expect(testId('chat-draft-file')).toHaveCount(1)
        }),
      ),
  )

  it.effect(
    'preserves returned file-only brought messages alongside typed prose and prunes local uploads when desktop clears a synced draft',
    () =>
      openedAt(homeAttachmentsApi, (w) =>
        Effect.gen(function* () {
          yield* pickWith(w, 'photos', 'Photo Library', [pickedPhoto('synced.jpg', 'synced.jpg', 900)])
          const syncedUp = w.uploads().at(-1)!
          yield* syncedUp.finish({ mediaType: 'image/jpeg', width: 800, height: 600 })
          const save = w.home(personal).request('chat_draft_save')
          yield* w.replyTo(save, {
            event: 'chat_draft_save_result',
            generation: save.command['generation'],
          })
          const discardsBeforeClear = w.discarded().length
          yield* w.home(personal).draft({
            session_id: ordinary.id,
            generation: Number(save.command['generation']) + 1,
            text: '',
            pictures: [],
          })
          assert.include(w.removedUploads(), 'synced.jpg')
          assert.strictEqual(w.discarded().length, discardsBeforeClear)

          yield* w.showChat(chatOf([asked('u', 'Working')], working()))
          yield* confirmStop(w)
          yield* w.type(field, 'Actually wait')
          const broughtPath =
            '/home/victor/.attn/file-cache/files/p-personal/0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef/report.pdf'
          const notice: ChatRow = {
            _tag: 'notice',
            id: 'int-file-only',
            entry: 2,
            event: 'interrupted',
            text: 'victor stopped the turn',
            author: victor,
            requestId: stopSent(w).stopped!.requestId,
            withdrawn: [{ author: victor, text: `\`${broughtPath}\`` }],
          } as ChatRow
          yield* w.showChat(chatOf([asked('u', 'Working'), notice, stopped]))
          assert.strictEqual(yield* written(w), 'Actually wait')
          yield* w.expect(testId('chat-draft-file')).toHaveCount(1)
          yield* sees(w, 'report.pdf')
        }),
      ),
  )

  it.effect(
    'preserves picker order in preview, gallery, synced draft, and submit across out-of-order uploads, retries, existing draft pictures, and removal',
    () =>
      openedAt(homeAttachmentsApi, (w) =>
        Effect.gen(function* () {
          w.setUploadDataUrl('before.jpg', 'data:image/jpeg;base64,BEFORE')
          w.setUploadDataUrl('after.jpg', 'data:image/jpeg;base64,AFTER')
          yield* w.home(personal).draft({
            session_id: ordinary.id,
            generation: 1,
            text: '',
            pictures: [shot('desk-0')],
          })
          yield* draw(w, 'Picture')
          yield* w.answer(loads(w, 'desk-0'), 'shot:desk-0')

          yield* pickWith(w, 'photos', 'Photo Library', [
            pickedPhoto('before.jpg', 'before.jpg', 2_400_000),
            pickedPhoto('after.jpg', 'after.jpg', 25_000),
          ])
          const beforeUp = w.uploads().find((up) => up.name === 'before.jpg')!
          const afterUp = w.uploads().find((up) => up.name === 'after.jpg')!
          const words = 'Compare [Picture 1], [Picture 2] before, [Picture 3] after.'
          yield* w.type(field, words)

          yield* afterUp.finish({ mediaType: 'image/jpeg', width: 1200, height: 900 })
          yield* w.expect(button('Remove picture 1')).toExist()
          yield* w.expect(button('Remove before.jpg')).toExist()
          yield* w.expect(button('Remove picture 3')).toExist()
          yield* w.expect(button('Remove picture 2')).toBeAbsent()

          yield* w.press(role('imagebutton', 'Picture 3'))
          assert.deepStrictEqual(yield* galleryIn(w), {
            pictures: [
              { url: 'shot:desk-0', name: 'Picture 1' },
              { url: 'data:image/jpeg;base64,BEFORE', name: 'before.jpg' },
              { url: 'data:image/jpeg;base64,AFTER', name: 'Picture 3' },
            ],
            at: 2,
          })
          yield* w.press(button('Done'))

          const partialSave = w.home(personal).request('chat_draft_save')
          assert.strictEqual(partialSave.command['text'], 'Compare [Picture 1],  before, [Picture 2] after.')
          assert.deepStrictEqual(partialSave.command['pictures'], ['desk-0', afterUp.attachmentId])
          yield* w.replyTo(partialSave, {
            event: 'chat_draft_save_result',
            generation: partialSave.command['generation'],
          })

          yield* beforeUp.fail(`attachment ${beforeUp.attachmentId} was discarded`, true)
          yield* w.press(button('Retry before.jpg'))
          const retriedBefore = w.uploads().at(-1)!
          assert.notStrictEqual(retriedBefore.attachmentId, beforeUp.attachmentId)
          yield* retriedBefore.finish({ mediaType: 'image/jpeg', width: 1200, height: 900 })

          yield* w.expect(testId('chat-draft-pending-picture')).toBeAbsent()
          yield* w.press(role('imagebutton', 'Picture 2'))
          assert.deepStrictEqual(yield* galleryIn(w), {
            pictures: [
              { url: 'shot:desk-0', name: 'Picture 1' },
              { url: 'data:image/jpeg;base64,BEFORE', name: 'Picture 2' },
              { url: 'data:image/jpeg;base64,AFTER', name: 'Picture 3' },
            ],
            at: 1,
          })
          yield* w.press(button('Done'))

          const orderedSave = w.home(personal).request('chat_draft_save')
          assert.strictEqual(orderedSave.command['text'], words)
          assert.deepStrictEqual(orderedSave.command['pictures'], [
            'desk-0',
            retriedBefore.attachmentId,
            afterUp.attachmentId,
          ])
          yield* w.replyTo(orderedSave, {
            event: 'chat_draft_save_result',
            generation: orderedSave.command['generation'],
          })

          yield* w.press(button('Send'))
          const sent = submitted(w)
          assert.strictEqual(sent.command['text'], words)
          assert.deepStrictEqual(sent.command['pictures'], [
            'desk-0',
            retriedBefore.attachmentId,
            afterUp.attachmentId,
          ])
          yield* w.replyTo(sent, { event: 'submit_result', delivered: true })

          yield* pickWith(w, 'photos', 'Photo Library', [
            pickedPhoto('first.jpg', 'first.jpg', 2_400_000),
            pickedPhoto('second.jpg', 'second.jpg', 25_000),
          ])
          const firstUp = w.uploads().find((up) => up.name === 'first.jpg')!
          const secondUp = w.uploads().find((up) => up.name === 'second.jpg')!
          yield* w.type(field, 'Use [Picture 1] as before, [Picture 2] as after.')
          yield* secondUp.finish({ mediaType: 'image/jpeg', width: 1200, height: 900 })
          yield* firstUp.fail('upload failed', false)
          yield* w.press(button('Remove first.jpg'))
          assert.strictEqual(yield* written(w), 'Use  as before, [Picture 1] as after.')
          yield* w.press(button('Send'))
          const afterRemove = submitted(w)
          assert.strictEqual(afterRemove.command['text'], 'Use  as before, [Picture 1] as after.')
          assert.deepStrictEqual(afterRemove.command['pictures'], [secondUp.attachmentId])
          yield* w.replyTo(afterRemove, { event: 'submit_result', delivered: true })

          yield* pickWith(w, 'photos', 'Photo Library', [
            pickedPhoto('keep.jpg', 'keep.jpg', 2_400_000),
            pickedPhoto('drop.jpg', 'drop.jpg', 25_000),
          ])
          const keepUp = w.uploads().find((up) => up.name === 'keep.jpg')!
          const dropUp = w.uploads().find((up) => up.name === 'drop.jpg')!
          yield* w.type(field, 'Use [Picture 1] as before, [Picture 2] as after.')
          yield* dropUp.finish({ mediaType: 'image/jpeg', width: 1200, height: 900 })
          yield* w.press(button('Remove picture 2'))
          assert.strictEqual(yield* written(w), 'Use [Picture 1] as before,  as after.')
          yield* keepUp.finish({ mediaType: 'image/jpeg', width: 1200, height: 900 })
          yield* w.press(button('Send'))
          const keptOnly = submitted(w)
          assert.strictEqual(keptOnly.command['text'], 'Use [Picture 1] as before,  as after.')
          assert.deepStrictEqual(keptOnly.command['pictures'], [keepUp.attachmentId])
          yield* w.replyTo(keptOnly, { event: 'submit_result', delivered: true })
          while (
            w.pending().some((call) => call.kind === 'request' && call.command.cmd === 'chat_draft_save')
          ) {
            const clearSave = w.home(personal).request('chat_draft_save')
            yield* w.replyTo(clearSave, {
              event: 'chat_draft_save_result',
              generation: clearSave.command['generation'],
            })
          }
          yield* Effect.andThen(TestClock.adjust('400 millis'), TestHost.settle)
          while (
            w.pending().some((call) => call.kind === 'request' && call.command.cmd === 'chat_draft_save')
          ) {
            const settledClear = w.home(personal).request('chat_draft_save')
            yield* w.replyTo(settledClear, {
              event: 'chat_draft_save_result',
              generation: settledClear.command['generation'],
            })
          }

          const editTree = treeOf([
            {
              entry: 1,
              after: 0,
              said: 'First',
              pictures: 0,
              added: 0,
              removed: 0,
              goesOn: true,
              whyNot: '',
            },
            {
              entry: 2,
              after: 1,
              said: 'Second',
              pictures: 0,
              added: 0,
              removed: 0,
              goesOn: true,
              whyNot: '',
            },
          ])
          const firstRows = [asked('u1', 'First', { entry: 1 }), said('a1', 'Done.'), settled('t1')]
          const secondRows = [asked('u2', 'Second', { entry: 2 }), said('a2', 'Done.'), settled('t2')]
          const editState = { status: 'idle' as const, place: 2, branches: 1, writesNotes: true }
          const latestView = chatOf([...firstRows, ...secondRows], { state: editState, tree: editTree })
          const atFirstView: ChatView = {
            ...latestView,
            looked: { place: 1, rows: firstRows, older: { more: false, reading: false } },
          }
          yield* w.showChat(latestView)

          yield* pickWith(w, 'photos', 'Photo Library', [
            pickedPhoto('main-slow.jpg', 'main-slow.jpg', 2_000_000),
            pickedPhoto('main-fast.jpg', 'main-fast.jpg', 20_000),
          ])
          const mainSlow = w.uploads().find((up) => up.name === 'main-slow.jpg')!
          const mainFast = w.uploads().find((up) => up.name === 'main-fast.jpg')!
          yield* mainFast.finish({ mediaType: 'image/jpeg', width: 800, height: 600 })
          const mainFastSave = w.home(personal).request('chat_draft_save')
          assert.deepStrictEqual(mainFastSave.command['pictures'], [mainFast.attachmentId])
          yield* w.replyTo(mainFastSave, {
            event: 'chat_draft_save_result',
            generation: mainFastSave.command['generation'],
          })

          yield* w.press(nth(button('Edit message'), 1))
          yield* w.showChat(atFirstView)
          yield* w.press(button('Back to latest'))
          yield* w.showChat(latestView)
          yield* w.expect(button('Remove main-slow.jpg')).toExist()
          yield* w.expect(button('Remove picture 2')).toExist()

          yield* w.press(nth(button('Edit message'), 1))
          yield* w.showChat(atFirstView)
          yield* pickWith(w, 'photos', 'Photo Library', [
            pickedPhoto('edit-before.jpg', 'edit-before.jpg', 2_000_000),
            pickedPhoto('edit-after.jpg', 'edit-after.jpg', 20_000),
          ])
          const editBefore = w.uploads().find((up) => up.name === 'edit-before.jpg')!
          const editAfter = w.uploads().find((up) => up.name === 'edit-after.jpg')!
          yield* editAfter.finish({ mediaType: 'image/jpeg', width: 800, height: 600 })
          yield* w.home(personal).draft({
            session_id: ordinary.id,
            generation: 99,
            text: 'Desktop note',
            pictures: [shot('desk-99')],
          })
          yield* w.expect(button('Remove edit-before.jpg')).toExist()
          yield* w.expect(button('Remove picture 2')).toExist()

          yield* w.press(button('Back to latest'))
          yield* w.showChat(latestView)
          yield* editBefore.finish({ mediaType: 'image/jpeg', width: 800, height: 600 })
          yield* mainSlow.finish({ mediaType: 'image/jpeg', width: 800, height: 600 })
          yield* w.press(button('Send'))
          const mergedSent = submitted(w)
          assert.deepStrictEqual(mergedSent.command['pictures'], [
            editBefore.attachmentId,
            editAfter.attachmentId,
            'desk-99',
            mainSlow.attachmentId,
          ])
          yield* w.replyTo(mergedSent, { event: 'submit_result', delivered: true })
        }),
      ),
  )

  it.effect(
    'retries unsent chat file and picture discards on reconnect after offline removal or lost discard, clears on refusal or unpair, and never discards desktop or sent pictures',
    () =>
      openedAt(homeAttachmentsApi, (w) =>
        Effect.gen(function* () {
          yield* pickWith(w, 'files', 'Choose file', [
            pickedFile('draft.pdf', 'draft.pdf', 'application/pdf', 4_000_000),
          ])
          const pdfUp = w.uploads().at(-1)!
          yield* pdfUp.progress(1_966_080, 4_000_000)

          yield* pickWith(w, 'photos', 'Photo Library', [
            pickedPhoto('pending.jpg', 'pending.jpg', 2_000_000),
            pickedPhoto('ready.jpg', 'ready.jpg', 50_000),
          ])
          const pendingUp = w.uploads().find((up) => up.name === 'pending.jpg')!
          const readyUp = w.uploads().find((up) => up.name === 'ready.jpg')!
          yield* readyUp.finish({ mediaType: 'image/jpeg', width: 1000, height: 800 })
          const readySave = w.home(personal).request('chat_draft_save')
          yield* w.replyTo(readySave, {
            event: 'chat_draft_save_result',
            generation: readySave.command['generation'],
          })

          yield* w.home(personal).offline()
          yield* w.showChat(
            chatOf([settled('t')], { status: { _tag: 'Offline', reason: 'Mac went offline' } }),
          )
          yield* pdfUp.fail('Mac went offline', false)
          yield* pendingUp.fail('Mac went offline', false)

          const beforeOfflineRemovals = w.discarded().length
          yield* w.press(button('Remove draft.pdf'))
          yield* w.press(button('Remove pending.jpg'))
          yield* w.press(button('Remove picture'))
          yield* w.expect(testId('chat-draft-file')).toBeAbsent()
          yield* w.expect(testId('chat-draft-pending-picture')).toBeAbsent()
          assert.include(w.removedUploads(), 'draft.pdf')
          assert.include(w.removedUploads(), 'pending.jpg')
          assert.include(w.removedUploads(), 'ready.jpg')
          assert.strictEqual(w.discarded().length, beforeOfflineRemovals)

          yield* w.home(personal).welcome(homeAttachmentsApi)
          yield* w.home(personal).drafts()
          yield* w.home(personal).sessions([ordinary])
          yield* w.showChat(chatOf([settled('t')]))
          assert.lengthOf(w.uploads(), 3)
          const flushed = w.discarded().slice(beforeOfflineRemovals)
          assert.sameDeepMembers(flushed, [
            { pairingId: personal.id, attachmentId: pdfUp.attachmentId },
            { pairingId: personal.id, attachmentId: pendingUp.attachmentId },
            { pairingId: personal.id, attachmentId: readyUp.attachmentId },
          ])

          const afterFlush = w.discarded().length
          yield* w.home(personal).welcome(homeAttachmentsApi)
          yield* w.home(personal).drafts()
          assert.strictEqual(w.discarded().length, afterFlush)

          yield* pickWith(w, 'files', 'Choose file', [
            pickedFile('lost-discard.pdf', 'lost-discard.pdf', 'application/pdf', 1_000_000),
            pickedFile('refused-discard.pdf', 'refused-discard.pdf', 'application/pdf', 1_000_000),
          ])
          const lostUp = w.uploads().find((up) => up.name === 'lost-discard.pdf')!
          const refusedUp = w.uploads().find((up) => up.name === 'refused-discard.pdf')!
          w.failDiscard(lostUp.attachmentId, 'lost')
          w.failDiscard(refusedUp.attachmentId, 'refused')

          yield* w.press(button('Remove lost-discard.pdf'))
          yield* w.press(button('Remove refused-discard.pdf'))
          assert.strictEqual(w.discarded().length, afterFlush + 2)

          const beforeRetryWelcome = w.discarded().length
          yield* w.home(personal).lost('dropped')
          yield* w.home(personal).welcome(homeAttachmentsApi)
          yield* w.home(personal).drafts()
          assert.deepStrictEqual(w.discarded().slice(beforeRetryWelcome), [
            { pairingId: personal.id, attachmentId: lostUp.attachmentId },
          ])

          const afterRetryWelcome = w.discarded().length
          yield* w.home(personal).welcome(homeAttachmentsApi)
          yield* w.home(personal).drafts()
          assert.strictEqual(w.discarded().length, afterRetryWelcome)

          yield* w.home(personal).draft({
            session_id: ordinary.id,
            generation: Number(readySave.command['generation']) + 2,
            text: '',
            pictures: [shot('desk-safe')],
          })
          yield* w.home(personal).offline()
          yield* w.press(button('Remove picture'))
          yield* w.home(personal).welcome(homeAttachmentsApi)
          yield* w.home(personal).drafts()
          assert.strictEqual(w.discarded().length, afterRetryWelcome)

          yield* pickWith(w, 'files', 'Choose file', [
            pickedFile('unpaired.pdf', 'unpaired.pdf', 'application/pdf', 500_000),
          ])
          const unpairedUp = w.uploads().at(-1)!
          yield* w.home(personal).offline()
          yield* unpairedUp.fail('Mac went offline', false)
          yield* w.press(button('Remove unpaired.pdf'))
          yield* w.press(button('Back'))
          yield* w.press(role('tab', 'Pairings'))
          yield* w.press(button('Forget'))
          yield* w.press(button('Forget anyway'))
          const rePaired = { ...personal, pairedAt: personal.pairedAt + 60_000 }
          yield* w.type(textbox('Pairing code'), 're-pair-code')
          yield* w.press(button('Pair'))
          yield* w.answer(w.take('pair'), rePaired)
          yield* w.home(rePaired).welcome(homeAttachmentsApi)
          yield* w.home(rePaired).drafts()
          assert.strictEqual(w.discarded().length, afterRetryWelcome)
        }),
      ),
  )

  it.effect(
    'projects pending picture references in synced and persisted partial drafts while preserving live text, reconnect reconciliation, edit persistence, and full restoration',
    () =>
      Effect.gen(function* () {
        const liveText = 'Delete [Picture 1], keep [Picture 2], literal `[Picture 1]`.'
        const expectedPartialText = 'Delete , keep [Picture 1], literal `[Picture 1]`.'
        let readyId = ''
        let syncedPartial: {
          session_id: string
          generation: number
          text: string
          pictures: Array<{ id: string; width: number; height: number }>
        } | null = null
        let persistedPartial: ReadonlyArray<DraftCopy> = []
        let persistedEdit: ReadonlyArray<DraftCopy> = []
        let editReadyId = ''

        yield* openedAt(homeAttachmentsApi, (w) =>
          Effect.gen(function* () {
            yield* pickWith(w, 'photos', 'Photo Library', [
              pickedPhoto('before.jpg', 'before.jpg', 2_400_000),
              pickedPhoto('after.jpg', 'after.jpg', 25_000),
            ])
            const beforeUp = w.uploads().find((up) => up.name === 'before.jpg')!
            const afterUp = w.uploads().find((up) => up.name === 'after.jpg')!
            readyId = afterUp.attachmentId

            yield* w.type(field, liveText)
            yield* afterUp.finish({ mediaType: 'image/jpeg', width: 1200, height: 900 })

            const partialSave = w.home(personal).request('chat_draft_save')
            assert.strictEqual(partialSave.command['text'], expectedPartialText)
            assert.deepStrictEqual(partialSave.command['pictures'], [readyId])
            persistedPartial = w.drafts()
            assert.lengthOf(persistedPartial, 1)
            assert.strictEqual(persistedPartial[0]!.words.text, expectedPartialText)
            assert.deepStrictEqual(
              persistedPartial[0]!.words.pictures.map(({ id }) => id),
              [readyId],
            )
            syncedPartial = {
              session_id: ordinary.id,
              generation: Number(partialSave.command['generation']),
              text: String(partialSave.command['text']),
              pictures: [{ id: readyId, width: 1200, height: 900 }],
            }
            yield* w.refuse(partialSave, 'dropped')

            yield* beforeUp.fail('The photo could not be uploaded', true)
            assert.strictEqual(yield* written(w), liveText)
            yield* w.expect(button('Remove before.jpg')).toExist()
            yield* w.expect(button('Remove picture 2')).toExist()

            yield* w.home(personal).lost('dropped')
            yield* w.home(personal).welcome(homeAttachmentsApi)
            yield* w.home(personal).drafts(syncedPartial)
            assert.strictEqual(yield* written(w), liveText)
            yield* w.expect(button('Remove before.jpg')).toExist()
            yield* w.expect(button('Remove picture 2')).toExist()

            yield* w.home(personal).draft({ ...syncedPartial, generation: syncedPartial.generation + 1 })
            assert.strictEqual(yield* written(w), liveText)

            yield* w.press(button('Retry before.jpg'))
            const retriedBefore = w.uploads().at(-1)!
            yield* retriedBefore.finish({ mediaType: 'image/jpeg', width: 1200, height: 900 })
            const fullSave = w.home(personal).request('chat_draft_save')
            assert.strictEqual(fullSave.command['generation'], syncedPartial.generation + 2)
            assert.strictEqual(fullSave.command['text'], liveText)
            assert.deepStrictEqual(fullSave.command['pictures'], [retriedBefore.attachmentId, readyId])
            yield* w.replyTo(fullSave, {
              event: 'chat_draft_save_result',
              generation: fullSave.command['generation'],
            })
            yield* w.press(button('Send'))
            const fullSent = submitted(w)
            assert.strictEqual(fullSent.command['text'], liveText)
            assert.deepStrictEqual(fullSent.command['pictures'], [retriedBefore.attachmentId, readyId])
            yield* w.replyTo(fullSent, { event: 'submit_result', delivered: true })
            const clearSave = w.home(personal).request('chat_draft_save')
            yield* w.replyTo(clearSave, {
              event: 'chat_draft_save_result',
              generation: clearSave.command['generation'],
            })

            yield* pickWith(w, 'photos', 'Photo Library', [
              pickedPhoto('before-desk.jpg', 'before-desk.jpg', 2_400_000),
              pickedPhoto('after-desk.jpg', 'after-desk.jpg', 25_000),
            ])
            const beforeDesk = w.uploads().find((up) => up.name === 'before-desk.jpg')!
            const afterDesk = w.uploads().find((up) => up.name === 'after-desk.jpg')!
            yield* afterDesk.finish({ mediaType: 'image/jpeg', width: 1200, height: 900 })
            const deskPartialSave = w.home(personal).request('chat_draft_save')
            const deskGen = Number(deskPartialSave.command['generation'])
            yield* w.replyTo(deskPartialSave, {
              event: 'chat_draft_save_result',
              generation: deskGen,
            })
            yield* w.home(personal).draft({
              session_id: ordinary.id,
              generation: deskGen + 1,
              text: 'Desktop says keep [Picture 1]!',
              pictures: [{ id: afterDesk.attachmentId, width: 1200, height: 900 }],
            })
            assert.strictEqual(yield* written(w), 'Desktop says keep [Picture 2]!')
            yield* beforeDesk.finish({ mediaType: 'image/jpeg', width: 1200, height: 900 })
            const deskFullSave = w.home(personal).request('chat_draft_save')
            assert.strictEqual(deskFullSave.command['generation'], deskGen + 2)
            assert.strictEqual(deskFullSave.command['text'], 'Desktop says keep [Picture 2]!')
            assert.deepStrictEqual(deskFullSave.command['pictures'], [
              beforeDesk.attachmentId,
              afterDesk.attachmentId,
            ])
            yield* w.replyTo(deskFullSave, {
              event: 'chat_draft_save_result',
              generation: deskGen + 2,
            })
            yield* w.press(button('Send'))
            const deskSent = submitted(w)
            assert.strictEqual(deskSent.command['text'], 'Desktop says keep [Picture 2]!')
            assert.deepStrictEqual(deskSent.command['pictures'], [
              beforeDesk.attachmentId,
              afterDesk.attachmentId,
            ])
            yield* w.replyTo(deskSent, { event: 'submit_result', delivered: true })
            const clearDeskSave = w.home(personal).request('chat_draft_save')
            yield* w.replyTo(clearDeskSave, {
              event: 'chat_draft_save_result',
              generation: clearDeskSave.command['generation'],
            })

            const editTree = treeOf([
              {
                entry: 1,
                after: 0,
                said: 'First',
                pictures: 0,
                added: 0,
                removed: 0,
                goesOn: true,
                whyNot: '',
              },
              {
                entry: 2,
                after: 1,
                said: 'Second',
                pictures: 0,
                added: 0,
                removed: 0,
                goesOn: true,
                whyNot: '',
              },
            ])
            const firstRows = [asked('u1', 'First', { entry: 1 }), said('a1', 'Done.'), settled('t1')]
            const secondRows = [asked('u2', 'Second', { entry: 2 }), said('a2', 'Done.'), settled('t2')]
            const latestView = chatOf([...firstRows, ...secondRows], {
              state: { status: 'idle', place: 2, branches: 1, writesNotes: true },
              tree: editTree,
            })
            const atFirstView: ChatView = {
              ...latestView,
              looked: { place: 1, rows: firstRows, older: { more: false, reading: false } },
            }
            yield* w.showChat(latestView)
            yield* w.press(nth(button('Edit message'), 1))
            yield* w.showChat(atFirstView)
            yield* pickWith(w, 'photos', 'Photo Library', [
              pickedPhoto('edit-before.jpg', 'edit-before.jpg', 2_400_000),
              pickedPhoto('edit-after.jpg', 'edit-after.jpg', 25_000),
            ])
            const editAfter = w.uploads().find((up) => up.name === 'edit-after.jpg')!
            editReadyId = editAfter.attachmentId
            yield* w.type(field, liveText)
            yield* editAfter.finish({ mediaType: 'image/jpeg', width: 1200, height: 900 })
            assert.strictEqual(yield* written(w), liveText)
            persistedEdit = w.drafts()
            assert.lengthOf(persistedEdit, 1)
            assert.strictEqual(persistedEdit[0]!.words.text, expectedPartialText)
            assert.deepStrictEqual(
              persistedEdit[0]!.words.pictures.map(({ id }) => id),
              [editReadyId],
            )
          }),
        )

        yield* phone({ pairings: [personal] }, (w) =>
          Effect.gen(function* () {
            yield* w.home(personal).welcome(homeAttachmentsApi)
            yield* w.home(personal).drafts(syncedPartial!)
            yield* w.home(personal).sessions([ordinary])
            yield* w.press(Locator.text(ordinary.title))
            yield* shows(w, chatOf([settled('t')]))
            yield* w.press(button('Send'))
            const sent = submitted(w)
            assert.deepStrictEqual(sent.command['pictures'], [readyId])
            assert.strictEqual(sent.command['text'], expectedPartialText)
            assert.notInclude(String(sent.command['text']), 'Delete [Picture 1]')
            assert.include(String(sent.command['text']), 'keep [Picture 1]')
            yield* w.replyTo(sent, { event: 'submit_result', delivered: true })
          }),
        )

        yield* phone({ pairings: [personal], drafts: persistedPartial }, (w) =>
          Effect.gen(function* () {
            yield* w.home(personal).welcome(homeAttachmentsApi)
            yield* w.home(personal).drafts()
            yield* w.home(personal).sessions([ordinary])
            yield* w.press(Locator.text(ordinary.title))
            yield* shows(w, chatOf([settled('t')]))
            assert.strictEqual(yield* written(w), expectedPartialText)
            yield* w.press(button('Send'))
            const sent = submitted(w)
            assert.strictEqual(sent.command['text'], expectedPartialText)
            assert.deepStrictEqual(sent.command['pictures'], [readyId])
            yield* w.replyTo(sent, { event: 'submit_result', delivered: true })
          }),
        )

        yield* phone({ pairings: [personal], drafts: persistedEdit }, (w) =>
          Effect.gen(function* () {
            yield* w.home(personal).welcome(homeAttachmentsApi)
            yield* w.home(personal).drafts()
            yield* w.home(personal).sessions([ordinary])
            yield* w.press(Locator.text(ordinary.title))
            yield* shows(w, chatOf([settled('t')]))
            assert.strictEqual(yield* written(w), expectedPartialText)
            yield* w.press(button('Send'))
            const sent = submitted(w)
            assert.strictEqual(sent.command['text'], expectedPartialText)
            assert.deepStrictEqual(sent.command['pictures'], [editReadyId])
            yield* w.replyTo(sent, { event: 'submit_result', delivered: true })
          }),
        )
      }),
  )
})

describe('chat failure banner and waiting messages', () => {
  const failedSession = (failure: QueueSession['failure']): QueueSession => ({
    ...ordinary,
    state: 'idle',
    failure,
  })

  it.effect(
    'marks a failed chat in Queue and the chat header with a red dot and groups it under Your turn',
    () =>
      phone({ pairings: [personal] }, (w) =>
        Effect.gen(function* () {
          yield* w.home(personal).welcome(homeFailureApi)
          yield* w
            .home(personal)
            .sessions([
              failedSession('signed_out'),
              { ...ordinary, id: 's-ok', title: 'Healthy chat', state: 'working' },
            ])
          yield* sees(w, 'YOUR TURN · 1')
          yield* w.expect(testId('state-mark-failed')).toHaveCount(1)
          yield* w.press(Locator.text('Fix the gap'))
          yield* w.expect(testId('state-mark-failed')).toHaveCount(1)
        }),
      ),
  )

  it.effect('shows the banner and a waiting message for a signed-out run and dismisses on api 58', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        const failed = failedSession('signed_out')
        yield* w.home(personal).welcome(homeFailureApi)
        yield* w.home(personal).sessions([failed])
        yield* w.press(Locator.text(failed.title))
        const signedOutRow: ChatRow = {
          _tag: 'end',
          id: 'end/signed-out',
          entry: 2,
          outcome: 'failed',
          failure: {
            kind: 'signed_out',
            text: 'Not signed in.',
            details: 'OAuth token expired (401)',
            steps: ['connect'],
          },
        }
        yield* shows(
          w,
          chatOf([asked('u', 'Ship it'), signedOutRow], {
            state: { status: 'idle', inbox: [{ text: 'Also check the docs', steer: false }] },
          }),
        )
        yield* w.expect(testId('chat-failure-card')).toExist()
        yield* sees(w, 'You are not signed in. Sign in on your computer.')
        yield* w.expect(fold('Continue')).toBeAbsent()
        yield* sees(w, '1 queued')
        yield* w.press(testId('chat-failure-details-toggle'))
        yield* sees(w, 'OAuth token expired (401)')
        yield* w.press(testId('chat-failure-dismiss'))
        const dismiss = w.take('chat', ({ asked }) => asked === 'dismissFailure')
        assert.isString(dismiss.dismissed?.requestId)
        yield* w.answer(dismiss, undefined)
        yield* w.home(personal).sessions([{ ...failed, failure: null }])
        yield* w.expect(testId('chat-failure-card')).toBeAbsent()
        yield* w.expect(testId('chat-failure-line')).toExist()
      }),
    ),
  )

  it.effect(
    'shows the scrolled-away banner, storage_failed banner without an end row, and waiting messages for a failed chat task',
    () =>
      phone({ pairings: [personal] }, (w) =>
        Effect.gen(function* () {
          const failed = failedSession('agent_exited')
          yield* w.home(personal).welcome(homeFailureApi)
          yield* w.home(personal).sessions([failed])
          yield* w.press(Locator.text(failed.title))
          const taskEnd: ChatRow = {
            _tag: 'end',
            id: 'end/task',
            entry: 2,
            outcome: 'failed',
            failure: {
              kind: 'agent_exited',
              text: 'Agent exited.',
              details: 'exit status 1',
              steps: [],
            },
          }
          const scrolledTo = (y: number) =>
            w.fire(feed, 'scroll', {
              x: 0,
              y,
              width: 390,
              height: 500,
              contentWidth: 390,
              contentHeight: 2000,
            })
          yield* w.showChat(
            chatOf([asked('u', 'Run the build'), taskEnd], {
              state: { status: 'idle', inbox: [{ text: 'Then tag v2', steer: false }] },
            }),
          )
          yield* w.fire(feed, 'layout', { layout: { x: 0, y: 0, width: 390, height: 500 } })
          yield* w.fire(feed, 'contentSizeChange', { width: 390, height: 2000 })
          yield* scrolledTo(1500)
          yield* w.expect(testId('chat-failure-card')).toExist()
          yield* w.expect(testId('chat-failure-bar')).toBeAbsent()
          yield* sees(w, '1 queued')

          yield* w.fire(feed, 'scrollBeginDrag', {})
          yield* scrolledTo(0)
          yield* w.expect(testId('chat-failure-bar')).toExist()
          yield* sees(w, 'Agent stopped unexpectedly')
          yield* w.press(testId('chat-failure-bar-details-toggle'))
          yield* sees(w, 'exit status 1')

          yield* w.home(personal).sessions([failedSession('storage_failed')])
          yield* w.showChat(chatOf([asked('u', 'Run the build')], { state: { status: 'idle' } }))
          yield* w.expect(testId('chat-failure-card')).toBeAbsent()
          yield* w.expect(testId('chat-failure-bar')).toExist()
          yield* sees(w, 'attn could not read or save this chat')
        }),
      ),
  )

  it.effect(
    'compacts from a context_full card, carries compaction_failed details, and folds once compacted',
    () =>
      phone({ pairings: [personal] }, (w) =>
        Effect.gen(function* () {
          const failed = failedSession('context_full')
          yield* w.home(personal).welcome(homeFailureApi)
          yield* w.home(personal).sessions([failed])
          yield* w.press(Locator.text(failed.title))
          const fullEnd: ChatRow = {
            _tag: 'end',
            id: 'end/full',
            entry: 2,
            outcome: 'failed',
            failure: { kind: 'context_full', text: 'Context full', details: 'prompt too long', steps: [] },
          }
          const compactFailed: ChatRow = {
            _tag: 'notice',
            id: 'notice/compact-fail',
            entry: 3,
            event: 'compaction_failed',
            text: 'Compaction failed: summary timed out',
          }
          yield* shows(w, chatOf([asked('u', 'Summarize'), fullEnd, compactFailed]))
          yield* sees(w, 'This chat is too long for the model')
          yield* w.expect(testId('chat-compaction')).toBeAbsent()
          yield* w.press(testId('chat-failure-details-toggle'))
          yield* sees(w, 'summary timed out')

          yield* w.press(testId('chat-failure-compact'))
          const compactReq = submitted(w)
          assert.strictEqual(compactReq.command['text'], '/compact')
          yield* w.replyTo(compactReq, { event: 'submit_result', delivered: false, message: 'busy' })
          yield* sees(w, 'Could not compact')
          yield* w.press(testId('chat-press-bar-dismiss'))
          yield* lacks(w, 'Could not compact')

          const compacted: ChatRow = {
            _tag: 'notice',
            id: 'notice/compacted',
            entry: 4,
            event: 'compacted',
            text: 'Compacted',
          }
          yield* w.showChat(chatOf([asked('u', 'Summarize'), fullEnd, compactFailed, compacted]))
          yield* w.expect(testId('chat-failure-card')).toBeAbsent()
          yield* w.expect(testId('chat-failure-line')).toExist()
        }),
      ),
  )

  it.effect(
    'shows scene 16 refused key card without Continue and structured send refusals above the composer',
    () =>
      phone({ pairings: [personal] }, (w) =>
        Effect.gen(function* () {
          const failed = failedSession('key_refused')
          yield* w.home(personal).welcome(homeFailureApi)
          yield* w.home(personal).sessions([failed])
          yield* w.press(Locator.text(failed.title))
          const keyRefusedRow: ChatRow = {
            _tag: 'end',
            id: 'end/key',
            entry: 2,
            outcome: 'failed',
            failure: {
              kind: 'key_refused',
              text: 'API key rejected',
              details: 'HTTP 401 invalid_api_key',
              steps: ['connect'],
            },
          }
          yield* shows(w, chatOf([asked('u', 'Deploy it'), keyRefusedRow]))
          yield* sees(w, 'Your API key was rejected. Replace it on your computer.')
          yield* w.expect(fold('Continue')).toBeAbsent()

          yield* w.type(field, 'Try again with Go')
          yield* w.press(button('Send'))
          yield* w.replyTo(submitted(w), {
            event: 'submit_result',
            delivered: false,
            message: 'openai/o9 is no longer offered.',
            failure: {
              kind: HomeGatewayChatFailureKind.ModelNotOffered,
              text: 'openai/o9 is no longer offered.',
              details: 'openai/o9 is no longer offered.',
              steps: [],
            },
          })
          yield* sees(w, 'This model is not available')
          yield* w.expect(testId('chat-press-bar-details-toggle')).toExist()
          assert.strictEqual(yield* written(w), 'Try again with Go')

          yield* w.press(button('Send'))
          yield* w.replyTo(submitted(w), {
            event: 'submit_result',
            delivered: false,
            message: 'Rate limited',
            failure: {
              kind: HomeGatewayChatFailureKind.RateLimited,
              text: 'Limit reached',
              details: 'OpenCode Go five-hour window exhausted',
              limit: '5-hour limit',
              resets_at: now / 1000 + 3600,
              steps: [],
            },
          })
          yield* w.expect(testId('chat-press-bar-sentence')).toHaveText(/5-hour limit reached until /)
          yield* w.press(testId('chat-press-bar-details-toggle'))
          yield* sees(w, 'OpenCode Go five-hour window exhausted')
          assert.strictEqual(yield* written(w), 'Try again with Go')
          yield* w.press(testId('chat-press-bar-dismiss'))
          yield* w.expect(testId('chat-press-bar')).toBeAbsent()
        }),
      ),
  )

  it.effect(
    'shows Stopping while a stop is in flight and dismisses cards locally on homes older than api 58',
    () =>
      opened((w) =>
        Effect.gen(function* () {
          const rows = [asked('u', 'Keep going')]
          yield* shows(w, chatOf(rows, working(1)))
          yield* confirmStop(w)
          yield* w.expect(testId('chat-live')).toExist()
          yield* w.expect(button('Stopping')).toExist()
          yield* w.answer(stopSent(w), undefined)
          const failedEnd: ChatRow = {
            _tag: 'end',
            id: 'end/old',
            entry: 2,
            outcome: 'failed',
            failure: { kind: 'overloaded', text: 'Overloaded', steps: [] },
          }
          yield* w.showChat(chatOf([...rows, failedEnd]))
          yield* w.expect(testId('chat-live')).toBeAbsent()
          yield* w.expect(testId('chat-failure-card')).toExist()
          yield* w.press(testId('chat-failure-dismiss'))
          yield* w.expect(testId('chat-failure-card')).toBeAbsent()
          yield* w.expect(testId('chat-failure-line')).toExist()
          yield* w.showChat(chatOf(rows, working(2)))
          yield* w.showChat(chatOf([...rows, failedEnd]))
          yield* w.expect(testId('chat-failure-card')).toExist()
        }),
      ),
  )

  it.effect(
    'times Stopping from the press clock and reflects ChatState.stoppingSince from another device',
    () =>
      phone({ pairings: [personal] }, (w) =>
        Effect.gen(function* () {
          const busy: QueueSession = { ...ordinary, state: 'working' }
          yield* w.home(personal).welcome(homeFailureApi)
          yield* w.home(personal).sessions([busy])
          yield* w.press(Locator.text(busy.title))
          const rows = [asked('u', 'Keep going')]
          yield* shows(w, chatOf(rows, working(1)))

          yield* TestClock.adjust('317 seconds')
          yield* confirmStop(w)
          yield* TestClock.adjust('1 second')
          yield* w.expect(testId('chat-live')).toExist()
          yield* sees(w, 'Stopping for 1s')
          yield* lacks(w, 'Stopping for 18s')
          yield* w.answer(stopSent(w), undefined)

          yield* w.press(button('Back'))
          yield* w.press(Locator.text(busy.title))
          const stoppingSince = now + 5 * 60_000 + 18_000 - 7_000
          yield* shows(
            w,
            chatOf(rows, {
              state: { status: 'working', ...working(1).state, stoppingSince },
            }),
          )
          yield* TestClock.adjust('1 second')
          yield* w.expect(testId('chat-live')).toExist()
          yield* sees(w, 'Stopping for 8s')
          yield* w.expect(button('Stopping')).toExist()
          assert.isTrue(yield* disabled(w, 'Stopping'))
          yield* w.expect(button('Stop')).toBeAbsent()
        }),
      ),
  )

  it.effect(
    'shows and dismisses storage_failed while timeline status is working or unreadable with no state',
    () =>
      phone({ pairings: [personal] }, (w) =>
        Effect.gen(function* () {
          yield* w.home(personal).welcome(homeFailureApi)
          yield* w.home(personal).sessions([failedSession('storage_failed')])
          yield* w.press(Locator.text(ordinary.title))

          yield* shows(w, chatOf([asked('u', 'Write it')], working(1)))
          yield* w.expect(testId('chat-failure-bar')).toExist()
          yield* sees(w, 'attn could not read or save this chat')
          yield* w.press(testId('chat-failure-bar-dismiss'))
          const firstDismiss = w.take('chat', ({ asked }) => asked === 'dismissFailure')
          yield* w.answer(firstDismiss, undefined)

          yield* w.showChat({
            status: { _tag: 'Unserved', reason: 'Could not open log' },
            rows: [],
            older: { more: false, reading: false },
            unfolded: new Map(),
            waiting: { calls: [], known: true },
          })
          yield* w.expect(testId('chat-failure-bar')).toExist()
          yield* w.press(testId('chat-failure-bar-dismiss'))
          const secondDismiss = w.take('chat', ({ asked }) => asked === 'dismissFailure')
          yield* w.answer(secondDismiss, undefined)
        }),
      ),
  )

  it.effect('keeps Dismiss on a folded expired rate_limited line while the chat still has its mark', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        const failed = failedSession('rate_limited')
        yield* w.home(personal).welcome(homeFailureApi)
        yield* w.home(personal).sessions([failed])
        yield* w.press(Locator.text(failed.title))
        const expiredEnd: ChatRow = {
          _tag: 'end',
          id: 'end/expired',
          entry: 2,
          outcome: 'failed',
          failure: {
            kind: 'rate_limited',
            text: 'Limit reached',
            limit: '5-hour limit',
            resets_at: now / 1000 - 60,
            steps: [],
          },
        }
        yield* shows(w, chatOf([asked('u', 'Go'), expiredEnd]))
        yield* w.expect(testId('chat-failure-card')).toBeAbsent()
        yield* w.expect(testId('chat-failure-line')).toExist()
        yield* w.expect(testId('chat-failure-dismiss')).toExist()
        yield* w.press(testId('chat-failure-dismiss'))
        const dismiss = w.take('chat', ({ asked }) => asked === 'dismissFailure')
        yield* w.answer(dismiss, undefined)
        yield* w.home(personal).sessions([{ ...failed, failure: null }])
        yield* w.expect(testId('chat-failure-dismiss')).toBeAbsent()
      }),
    ),
  )

  it.effect('folds failures and hides standing bars when viewing an earlier branch', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        const failed = failedSession('context_full')
        yield* w.home(personal).welcome(homeFailureApi)
        yield* w.home(personal).sessions([failed])
        yield* w.press(Locator.text(failed.title))
        const placeAt = (entry: number, after: number, text: string): TreePlace => ({
          entry,
          after,
          said: text,
          pictures: 0,
          added: 0,
          removed: 0,
          goesOn: true,
          whyNot: '',
        })
        const tree = treeOf([placeAt(1, 0, 'Root'), placeAt(2, 1, 'Old branch'), placeAt(4, 1, 'Live')])
        const oldEnd: ChatRow = {
          _tag: 'end',
          id: 'end/old-branch',
          entry: 3,
          outcome: 'failed',
          failure: { kind: 'context_full', text: 'Full', steps: [] },
        }
        const liveEnd: ChatRow = {
          _tag: 'end',
          id: 'end/live',
          entry: 5,
          outcome: 'failed',
          failure: { kind: 'context_full', text: 'Full', steps: [] },
        }
        const state = { status: 'idle' as const, place: 4, branches: 2, writesNotes: false }
        const live = chatOf(
          [asked('u1', 'Root'), asked('u4', 'Live', { entry: 4, versions: [2, 4] }), liveEnd],
          {
            state,
            tree,
          },
        )
        yield* shows(w, live)
        yield* w.expect(testId('chat-failure-card')).toExist()
        yield* w.expect(testId('chat-failure-compact')).toExist()

        yield* w.press(button('Previous version'))
        yield* w.showChat({
          ...live,
          looked: {
            place: 2,
            rows: [asked('u1', 'Root'), asked('u2', 'Old branch', { entry: 2, versions: [2, 4] }), oldEnd],
            older: { more: false, reading: false },
          },
        })
        yield* w.expect(testId('chat-failure-card')).toBeAbsent()
        yield* w.expect(testId('chat-failure-bar')).toBeAbsent()
        yield* w.expect(testId('chat-failure-compact')).toBeAbsent()
        yield* w.expect(testId('chat-failure-dismiss')).toBeAbsent()
        yield* w.expect(testId('chat-failure-line')).toExist()
      }),
    ),
  )

  it.effect(
    'shows a second failed attachment after dismissing the first and re-shows a retried failed attachment',
    () =>
      phone({ pairings: [personal] }, (w) =>
        Effect.gen(function* () {
          yield* w.home(personal).welcome(homeFailureApi)
          yield* w.home(personal).drafts()
          yield* w.home(personal).sessions([ordinary])
          yield* w.press(Locator.text(ordinary.title))
          yield* shows(w, chatOf([settled('t')]))

          yield* w.press(testId('chat-attach'))
          yield* w.press(button('Photo Library'))
          yield* w.answer(
            w.take('pickAttachments', (call) => call.source === 'photos' && call.mode === 'chat'),
            [
              {
                name: 'p1.jpg',
                uri: 'file:///cache/attn-files/uploads/p1.jpg',
                path: 'p1.jpg',
                size: 1000,
                mediaType: 'image/jpeg',
                isImage: true,
                width: 800,
                height: 600,
              },
              {
                name: 'p2.jpg',
                uri: 'file:///cache/attn-files/uploads/p2.jpg',
                path: 'p2.jpg',
                size: 1000,
                mediaType: 'image/jpeg',
                isImage: true,
                width: 800,
                height: 600,
              },
            ],
          )
          const [firstUp, secondUp] = w.uploads()
          yield* firstUp!.fail('first dropped', false)
          yield* sees(w, 'Could not attach the picture')
          yield* w.press(testId('chat-press-bar-dismiss'))
          yield* w.expect(testId('chat-press-bar')).toBeAbsent()

          yield* secondUp!.fail('second dropped', false)
          yield* w.expect(testId('chat-press-bar')).toExist()
          yield* w.press(testId('chat-press-bar-details-toggle'))
          yield* sees(w, 'second dropped')
          yield* w.press(testId('chat-press-bar-dismiss'))
          yield* w.expect(testId('chat-press-bar')).toBeAbsent()

          yield* w.press(button('Retry p1.jpg'))
          const retried = w.uploads().at(-1)!
          assert.strictEqual(retried.attachmentId, firstUp!.attachmentId)
          yield* retried.fail('still offline', false)
          yield* w.expect(testId('chat-press-bar')).toExist()
          yield* w.press(testId('chat-press-bar-details-toggle'))
          yield* sees(w, 'still offline')
        }),
      ),
  )

  it.effect(
    'shows a refused-pick bar alongside a run failure and while working, marks Queue, hides on earlier branches, and dismisses by target',
    () =>
      phone({ pairings: [personal] }, (w) =>
        Effect.gen(function* () {
          const picked: QueueSession = { ...ordinary, state: 'idle', pickFailure: 'switch_failed' }
          yield* w.home(personal).welcome(homeFailureApi)
          yield* w.home(personal).sessions([picked])
          yield* sees(w, 'YOUR TURN · 1')
          yield* w.expect(testId('state-mark-failed')).toHaveCount(1)

          yield* w.press(Locator.text(picked.title))
          yield* w.expect(testId('state-mark-failed')).toHaveCount(1)

          const placeAt = (entry: number, after: number, text: string): TreePlace => ({
            entry,
            after,
            said: text,
            pictures: 0,
            added: 0,
            removed: 0,
            goesOn: true,
            whyNot: '',
          })
          const tree = treeOf([placeAt(1, 0, 'Root'), placeAt(2, 1, 'Old'), placeAt(4, 1, 'Live')])
          const runEnd: ChatRow = {
            _tag: 'end',
            id: 'end/run',
            entry: 5,
            outcome: 'failed',
            failure: { kind: 'overloaded', text: 'Overloaded', steps: [] },
          }
          const switchPickFailure = {
            kind: 'switch_failed' as const,
            text: 'Could not switch the model',
            details: 'Provider rejected model opus-9',
            steps: [],
          }
          yield* w.home(personal).sessions([{ ...picked, failure: 'overloaded' }])
          const live = chatOf(
            [asked('u1', 'Root'), asked('u4', 'Live', { entry: 4, versions: [2, 4] }), runEnd],
            {
              state: {
                status: 'idle',
                place: 4,
                branches: 2,
                writesNotes: false,
                pick_failure: switchPickFailure,
              },
              tree,
            },
          )
          yield* shows(w, live)
          yield* w.expect(testId('chat-failure-card')).toExist()
          yield* w.expect(testId('chat-pick-failure-bar')).toExist()
          yield* sees(w, 'Could not switch the model')
          yield* w.press(testId('chat-pick-failure-bar-details-toggle'))
          yield* sees(w, 'Provider rejected model opus-9')

          yield* w.press(button('Previous version'))
          yield* w.showChat({
            ...live,
            looked: {
              place: 2,
              rows: [asked('u1', 'Root'), asked('u2', 'Old', { entry: 2, versions: [2, 4] })],
              older: { more: false, reading: false },
            },
          })
          yield* w.expect(testId('chat-pick-failure-bar')).toBeAbsent()

          yield* w.press(button('Back to latest'))
          yield* w.showChat({
            ...live,
            state: {
              status: 'working',
              ...working(6).state,
              place: 4,
              branches: 2,
              pick_failure: {
                kind: 'mode_failed',
                text: 'Could not change the mode',
                details: 'Harness refused accept_edits',
                steps: [],
              },
            },
          })
          yield* w.expect(testId('chat-pick-failure-bar')).toExist()
          yield* sees(w, 'Could not change the mode')
          yield* w.press(testId('chat-pick-failure-bar-dismiss'))
          const dismissPick = w.take('chat', ({ asked }) => asked === 'dismissFailure')
          assert.strictEqual(dismissPick.dismissed?.target, 'pick')
          yield* w.answer(dismissPick, undefined)

          yield* w.showChat({
            ...live,
            state: { status: 'idle', place: 4, branches: 2, writesNotes: false },
          })
          yield* w.home(personal).sessions([{ ...picked, failure: 'overloaded', pickFailure: null }])
          yield* w.expect(testId('chat-pick-failure-bar')).toBeAbsent()
          yield* w.expect(testId('chat-failure-card')).toExist()
        }),
      ),
  )
})

describe('changing the model of a chat', () => {
  const claude = {
    status: 'ready',
    groups: [
      {
        models: [
          { id: 'opus', name: 'Opus 5.6', efforts: ['low', 'high'], default_effort: 'high' },
          { id: 'haiku', name: 'Haiku 5.5', efforts: [] },
        ],
      },
    ],
  }
  const codex = {
    status: 'ready',
    groups: [
      {
        models: [{ id: 'sol', name: 'GPT-6.2 Sol', efforts: ['medium', 'xhigh'], default_effort: 'medium' }],
      },
    ],
  }
  const agents = [
    { id: 'claude', name: 'Claude Code' },
    { id: 'codex', name: 'Codex' },
  ]
  const onOpus = { status: 'idle' as const, model: { harness: 'claude', model: 'opus', effort: 'high' } }
  const picker = testId('chat-model')
  const use = testId('model-use')
  const tab = (name: string) => role('tab', name)
  const reading = (w: World, agent: string) =>
    w.take('request', ({ command }) => command.cmd === 'chat_models' && command['agent'] === agent)
  const answers = (w: World, read: ReturnType<typeof reading>, what: object) =>
    w.replyTo(read, {
      event: 'chat_models_result',
      machine: 'studio',
      agent: String(read.command['agent']),
      agents,
      ...what,
    } as never)
  const atApi = <E>(api: number, body: (w: World) => Effect.Effect<void, E, any>) =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).welcome(api)
        yield* w.home(personal).sessions([ordinary])
        yield* w.press(Locator.text(ordinary.title))
        yield* shows(w, chatOf([asked('u', 'Fix it')], { state: onOpus }))
        yield* body(w)
      }),
    )

  it.effect('sends agent, model and effort in one pick and keeps the draft', () =>
    atApi(homeModelsApi, (w) =>
      Effect.gen(function* () {
        const first = reading(w, 'claude')
        assert.isUndefined(first.command['renew'])
        yield* w.expect(role('button', 'Model, Claude Code')).toExist()
        yield* answers(w, first, claude)
        yield* w.expect(role('button', 'Model, Opus 5.6 · high')).toExist()

        yield* w.type(textbox('Message'), 'Go on where you stopped.')
        yield* w.press(picker)
        assert.isTrue(reading(w, 'claude').command['renew'])
        yield* w.press(tab('Codex'))
        yield* answers(w, reading(w, 'codex'), codex)
        yield* sees(w, 'Choose a model')
        yield* w.press(role('button', 'GPT-6.2 Sol'))
        yield* sees(w, 'Codex gets the messages and tool calls so far.')
        yield* w.press(role('button', 'Effort, xhigh'))
        yield* w.press(role('button', 'Use GPT-6.2 Sol · xhigh'))

        yield* w.expect(testId('model-sheet')).toBeAbsent()
        const pick = w.take('chat', ({ asked }) => asked === 'pickModel')
        const { requestId, ...picked } = pick.picked!
        assert.isString(requestId)
        assert.deepStrictEqual(picked, { agent: 'codex', model: 'sol', effort: 'xhigh' })
        yield* w.answer(pick, undefined)
        const moved = { status: 'idle' as const, model: { harness: 'codex', model: 'sol', effort: 'xhigh' } }
        yield* w.showChat(chatOf([asked('u', 'Fix it')], { state: moved }))
        yield* w.expect(role('button', 'Model, GPT-6.2 Sol · xhigh')).toExist()
        assert.strictEqual(yield* written(w), 'Go on where you stopped.')
      }),
    ),
  )

  it.effect('names no model when only the effort changes, and says why a pick was refused', () =>
    atApi(homeModelsApi, (w) =>
      Effect.gen(function* () {
        yield* answers(w, reading(w, 'claude'), claude)
        yield* w.press(picker)
        assert.isTrue(yield* disabled(w, 'Use Opus 5.6 · high'))
        yield* w.press(role('button', 'Effort, low'))
        yield* w.press(use)
        const pick = w.take('chat', ({ asked }) => asked === 'pickModel')
        const { requestId: _, ...picked } = pick.picked!
        assert.deepStrictEqual(picked, { model: '', effort: 'low' })
        yield* w.refuse(pick, 'the home has no such chat')
        yield* sees(w, 'Could not switch the model')
      }),
    ),
  )

  it.effect('offers no pick for an agent that is not signed in', () =>
    atApi(homeModelsApi, (w) =>
      Effect.gen(function* () {
        yield* answers(w, reading(w, 'claude'), claude)
        yield* w.press(picker)
        yield* w.press(tab('Codex'))
        yield* answers(w, reading(w, 'codex'), { status: 'signed_out', groups: [] })
        yield* sees(w, 'Codex is not connected on studio')
        yield* sees(w, 'Sign in on your computer.')
        yield* w.expect(use).toBeAbsent()
      }),
    ),
  )

  it.effect('drops the answer of an agent whose tab was left', () =>
    atApi(homeModelsApi, (w) =>
      Effect.gen(function* () {
        yield* answers(w, reading(w, 'claude'), claude)
        yield* w.press(picker)
        yield* w.press(tab('Codex'))
        const late = reading(w, 'codex')
        yield* w.press(tab('Claude Code'))
        yield* answers(w, late, codex)
        yield* w.expect(role('button', 'Opus 5.6')).toExist()
        yield* w.expect(role('button', 'GPT-6.2 Sol')).toBeAbsent()
        yield* sees(w, 'Use Opus 5.6 · high')
      }),
    ),
  )

  it.effect('hides the button against a home of api 60', () =>
    atApi(homeModelsApi - 1, (w) => w.expect(picker).toBeAbsent()),
  )
})
