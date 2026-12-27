import { Locator, TestHost } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import type { DraftCopy } from 'attn-phone-core/chat/draft'
import type { ChatView } from 'attn-phone-core/chat/chat'
import type { ChatRow } from 'attn-phone-core/chat/rows'
import type { ChatCallRow } from 'attn-phone-core/chat/rows.generated'
import type { QueueSession } from 'attn-phone-core/queue'
import { Effect } from 'effect'
import { TestClock } from 'effect/testing'
import { now, nth, minutesAgo, personal, phone, role, session, testId, type World, galleryIn } from './world'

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

  it.effect('folds a finished turn to its answer and opens its work down to a call’s output', () =>
    opened((w) =>
      Effect.gen(function* () {
        const work: ChatRow = { _tag: 'work', id: 'w', from: 1, to: 3, calls: { execute: 2 }, files: 0 }
        const rows = [
          asked('u', 'Why the gap?'),
          said('b', 'Looking.'),
          work,
          said('a', 'A margin.'),
          settled('t'),
        ]
        yield* shows(w, chatOf(rows))
        yield* lacks(w, 'Looking.')
        yield* w.press(fold(/^Worked for 2m 8s/))
        yield* sees(w, 'Looking.')
        yield* w.press(testId('chat-group'))
        assert.deepStrictEqual(w.chats()[0]!.told, ['unfold w'])
        const calls = [call('c', { output: { text: '12 passed' } })]
        yield* w.showChat(chatOf(rows, { unfolded: new Map([['w', { rows: calls, reading: false }]]) }))
        yield* lacks(w, '12 passed')
        yield* w.press(fold(/pnpm test/))
        yield* sees(w, '12 passed')
        yield* w.press(testId('chat-group'))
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

  it.effect('names the agent that did not start, with its error', () =>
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
        yield* lacks(w, 'no claude executable is installed')
        yield* w.press(testId('chat-end'))
        yield* sees(w, 'Claude Code did not start')
        yield* sees(w, 'no claude executable is installed')
      }),
    ),
  )

  it.effect('says why a run failed, and opens to what the agent said', () =>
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
        yield* sees(w, 'The run failed: The account has no credit left.')
        yield* lacks(w, 'Your credit balance is too low')
        yield* w.press(testId('chat-end'))
        yield* sees(w, 'Your credit balance is too low')
      }),
    ),
  )

  it.effect('names the bot whose agent did not start, with the error of a home from before failures', () =>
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
          yield* sees(w, 'Tally did not start: attn cannot read its key for agent tools')
        }),
      { ...ordinary, title: 'Tally', bot: 'bot-tally' },
    ),
  )

  it.effect('says a turn was stopped outside its work, and continues it', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* shows(w, chatOf([asked('u', 'Go on'), call('c'), stopped]))
        assert.lengthOf(yield* w.all(testId('chat-end')), 1)
        yield* lacks(w, 'pnpm test')
        yield* w.press(fold('Continue'))
        yield* w.expect(fold('Continue')).toBeAbsent()
        yield* w.refuse(
          w.take('chat', ({ asked }) => asked === 'continue'),
          'the agent is not running',
        )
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
        yield* w.press(testId('chat-worked'))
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
        yield* w.press(testId('chat-worked'))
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
        yield* w.expect(testId('chat-working')).toBeAbsent()
        yield* w.expect(role('button', 'Send')).toExist()
        const waits = call('c', { approval: { state: 'waiting' }, waiting: 1 }) as ChatCallRow
        yield* w.showChat(chatOf([...rows, waits], { state, waiting: { calls: [waits], known: true } }))
        yield* w.expect(testId('chat-working')).toExist()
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
        yield* sees(w, 'Your answer may not have arrived: the connection closed')
        yield* w.press(button('Refuse'))
        assert.strictEqual(answersTaken(w)?.choice, 'refuse')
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
        yield* sees(w, 'Your stop may not have arrived: the connection closed')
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

describe('going back in a chat', () => {
  const homeGoesBack = 42
  const back = { back: { brings_back: true } }
  const here = 'Go back to here'
  const first = [asked('u1', 'Find out why', back), said('a1', 'A margin.'), settled('t1')]
  const second = [asked('u2', 'Teach it quotes', { entry: 3, ...back }), said('a2', 'Slower.'), settled('t2')]
  const third = [asked('u3', 'Make it fast', { entry: 5, ...back }), said('a3', 'Still slow.'), settled('t3')]
  const one = { conversation: 'one' }
  const chat = chatOf([...first, ...second, ...third], one)
  const line = (requestId: string, more: object = {}): ChatRow => ({
    _tag: 'went_back',
    id: `back/${requestId}`,
    entry: 7,
    turns: 2,
    brings_back: true,
    requestId,
    ...more,
  })
  const deck = testId('chat-leaving')
  const cancel = button('Cancel')
  const sends = button('Go back and send')

  const chatWith = <E>(body: (w: World) => Effect.Effect<void, E, any>, view = chat) =>
    opened((w) =>
      Effect.gen(function* () {
        yield* w.home(personal).welcome(homeGoesBack)
        yield* shows(w, view)
        yield* body(w)
      }),
    )
  const chooses = (w: World, at: number) => w.press(nth(button(here), at))
  const brought = (w: World) => w.take('chat', ({ asked }) => asked === 'bringBack')

  it.effect('folds the turns that leave under the message chosen, and unfolds them on cancel', () =>
    chatWith((w) =>
      Effect.gen(function* () {
        yield* w.type(field, 'My own draft')
        yield* chooses(w, 1)
        assert.strictEqual(yield* written(w), 'Teach it quotes')
        yield* w.expect(deck).toExist()
        yield* sees(w, '2 messages will leave')
        yield* sees(w, ' · Teach it quotes')
        yield* sees(w, 'A margin.')
        yield* lacks(w, 'Slower.')
        yield* lacks(w, 'Still slow.')
        yield* w.type(field, 'Use the crate')
        yield* w.expect(button(here)).toBeAbsent()
        yield* w.press(cancel)
        yield* w.expect(deck).toBeAbsent()
        yield* w.expect(nth(button(here), 1)).toExist()
        yield* sees(w, 'Still slow.')
        assert.strictEqual(yield* written(w), 'My own draft')
        yield* w.expect(button('Send')).toExist()
      }),
    ),
  )

  it.effect('goes back once when the answer is lost, and gives back what waited beside the own draft', () =>
    chatWith((w) =>
      Effect.gen(function* () {
        yield* w.type(field, 'My own draft')
        yield* chooses(w, 1)
        yield* w.type(field, 'Use the crate')
        yield* w.press(sends)
        const sent = submitted(w)
        assert.deepInclude(sent.command, { text: 'Use the crate', back_to: 3 })
        assert.notProperty(sent.command, 'after_turn')
        assert.strictEqual(yield* written(w), 'My own draft')
        yield* w.expect(role('progressbar', 'Going back, 2 messages will leave')).toExist()
        yield* w.expect(cancel).toBeAbsent()
        yield* w.expect(button(here)).toBeAbsent()

        yield* w.refuse(sent, 'the connection closed')
        yield* w.home(personal).welcome(homeGoesBack)
        const again = submitted(w)
        assert.deepStrictEqual([again.requestId, again.command], [sent.requestId, sent.command])
        yield* w.replyTo(again, { event: 'submit_result', delivered: true })
        yield* w.expect(deck).toExist()

        const went = line(sent.requestId!, { withdrawn: [{ author: victor, text: 'It waited' }] })
        const after = chatOf([...first, went, asked('u4', 'Use the crate', { entry: 8, ...back })], {
          conversation: 'two',
        })
        yield* w.showChat(after)
        yield* w.showChat({ ...after })
        yield* w.expect(deck).toBeAbsent()
        assert.strictEqual(yield* written(w), 'It waited\n\nMy own draft')
        yield* w.expect(button('Read 2 messages set aside')).toExist()
        yield* w.home(personal).welcome(homeGoesBack)
        assert.lengthOf(w.sent('submit_prompt'), 2)
      }),
    ),
  )

  it.effect('puts the point and its words back when the home refuses, or the chat could not go back', () =>
    chatWith((w) =>
      Effect.gen(function* () {
        yield* w.type(field, 'My own draft')
        yield* chooses(w, 1)
        yield* w.type(field, 'Use the crate')
        yield* w.press(sends)
        yield* w.replyTo(submitted(w), { event: 'submit_result', delivered: false, message: 'not now' })
        yield* sees(w, 'not now')
        assert.strictEqual(yield* written(w), 'Use the crate')
        yield* w.press(sends)
        const sent = submitted(w)
        assert.propertyVal(sent.command, 'back_to', 3)
        yield* w.replyTo(sent, { event: 'submit_result', delivered: true })
        const stayed: ChatRow = {
          _tag: 'notice',
          id: 'stayed',
          entry: 7,
          event: 'interrupted',
          text: 'The chat did not go back',
          author: victor,
          requestId: sent.requestId!,
          withdrawn: [{ author: victor, text: 'Use the crate' }],
        }
        yield* w.showChat(chatOf([...chat.rows, stayed], one))
        yield* sees(w, 'The chat did not go back')
        assert.strictEqual(yield* written(w), 'Use the crate')
        yield* w.expect(sends).toExist()
        yield* w.press(cancel)
        assert.strictEqual(yield* written(w), 'My own draft')
      }),
    ),
  )

  it.effect('keeps the words written for a message that another device took out of the chat', () =>
    chatWith((w) =>
      Effect.gen(function* () {
        const elsewhere = chatOf([...first, line('desktop')], { conversation: 'two' })
        yield* chooses(w, 1)
        yield* w.showChat(elsewhere)
        assert.strictEqual(yield* written(w), '')
        yield* w.expect(deck).toBeAbsent()
        yield* w.showChat(chat)
        yield* chooses(w, 1)
        yield* w.type(field, 'Use the crate')
        yield* w.showChat(elsewhere)
        assert.strictEqual(yield* written(w), 'Use the crate')
        yield* w.press(button('Send'))
        assert.notProperty(submitted(w).command, 'back_to')
      }),
    ),
  )

  it.effect('opens what was set aside to read, and brings it back once', () =>
    chatWith(
      (w) =>
        Effect.gen(function* () {
          yield* w.press(button('Read 2 messages set aside'))
          assert.include(w.chats()[0]!.told, 'unfold back/x')
          const unfolded = new Map([['back/x', { rows: second, reading: false }]])
          yield* w.showChat(chatOf([...first, line('x')], { ...one, unfolded }))
          yield* sees(w, 'Slower.')
          assert.lengthOf(yield* w.all(button(here)), 1)
          yield* w.press(button('Bring back 2 messages'))
          yield* w.press(button('Bring back 2 messages'))
          const call = brought(w)
          assert.strictEqual(call.broughtBack?.goBack, 7)
          assert.throws(() => brought(w))
          yield* w.refuse(call, 'the connection closed')
          yield* sees(w, 'Bring back may not have arrived: the connection closed')
        }),
      chatOf([...first, line('x')], one),
    ),
  )

  it.effect('says that going back is final where the turns cannot return, and offers no Bring back', () =>
    chatWith(
      (w) =>
        Effect.gen(function* () {
          yield* w.expect(button('Go back to here. This is final')).toExist()
          yield* w.expect(button('Read 2 messages set aside')).toExist()
          yield* w.expect(button('Bring back 2 messages')).toBeAbsent()
          yield* w.press(button('Go back to here. This is final'))
          yield* sees(w, '1 message will leave for good')
        }),
      chatOf([asked('u', 'Go', { back: { brings_back: false } }), line('x', { brings_back: false })], one),
    ),
  )

  const summed = { back: { brings_back: true, note: true } }
  const summable = chatOf(
    [...first, asked('u2', 'Teach it quotes', { entry: 3, ...summed }), said('a2', 'Slower.'), settled('t2')],
    one,
  )
  const homeSummarizes = 43
  const keep = button('Keep a summary')
  const remove = button('Remove the summary')
  const summaryField = Locator.inside(testId('chat-summary'), field)
  const noted = (w: World) => w.home(personal).request('chat_note')
  const choosesIn = <E>(
    view: ReturnType<typeof chatOf>,
    body: (w: World) => Effect.Effect<void, E, any>,
    at = 1,
  ) =>
    chatWith(
      (w) =>
        Effect.gen(function* () {
          yield* w.home(personal).welcome(homeSummarizes)
          yield* chooses(w, at)
          yield* body(w)
        }),
      view,
    )

  it.effect('sends the summary that was written on request and edited', () =>
    choosesIn(summable, (w) =>
      Effect.gen(function* () {
        assert.lengthOf(w.sent('chat_note'), 0)
        yield* w.press(keep)
        const asks = noted(w)
        assert.deepInclude(asks.command, { back_to: 3 })
        yield* w.expect(keep).toBeAbsent()
        assert.deepStrictEqual(yield* w.prop(sends, 'accessibilityState'), { disabled: true })
        yield* w.replyTo(asks, { event: 'chat_result', note: 'It was slower.' })
        yield* w.type(summaryField, ' It was slower, by half. ')
        yield* w.press(sends)
        const sent = submitted(w)
        assert.deepInclude(sent.command, { back_to: 3, note: 'It was slower, by half.' })
        yield* w.refuse(sent, 'the connection closed')
        yield* w.home(personal).welcome(homeSummarizes)
        const again = submitted(w)
        assert.deepStrictEqual([again.requestId, again.command], [sent.requestId, sent.command])
        yield* w.replyTo(again, { event: 'submit_result', delivered: false, message: 'not now' })
        assert.strictEqual(yield* w.prop(summaryField, 'value'), 'It was slower, by half.')
        yield* w.press(remove)
        yield* w.expect(summaryField).toBeAbsent()
        yield* w.press(sends)
        assert.notProperty(submitted(w).command, 'note')
      }),
    ),
  )

  it.effect('says why no summary was written, and drops one that comes after it was removed', () =>
    choosesIn(summable, (w) =>
      Effect.gen(function* () {
        yield* w.press(keep)
        yield* w.replyTo(noted(w), { event: 'chat_result', error: 'the agent is busy' })
        yield* sees(w, 'Could not write a summary: the agent is busy')
        yield* w.press(keep)
        const late = noted(w)
        yield* w.press(remove)
        yield* w.replyTo(late, { event: 'chat_result', note: 'Too late.' })
        yield* w.expect(summaryField).toBeAbsent()
        yield* w.expect(keep).toExist()
      }),
    ),
  )

  it.effect('offers a summary only where the chat can write one, and not while its agent works', () =>
    Effect.gen(function* () {
      yield* choosesIn(chatOf([...first], one), (w) => w.expect(keep).toBeAbsent(), 0)
      yield* choosesIn(chatOf(summable.rows, { ...one, state: { status: 'working', since: now } }), (w) =>
        Effect.gen(function* () {
          yield* sees(w, 'once the agent stops working')
          assert.deepStrictEqual(yield* w.prop(keep, 'accessibilityState'), { disabled: true })
        }),
      )
      yield* chatWith((w) => Effect.andThen(chooses(w, 1), w.expect(keep).toBeAbsent()), summable)
    }),
  )

  const homeTakesFiles = 44
  const filesAsked = (w: World) => w.home(personal).request('chat_point_files')
  const moved = { changes: 3, added: 2, removed: 10, left_out: 1 }
  const choosesFiles = <E>(body: (w: World) => Effect.Effect<void, E, any>) =>
    chatWith((w) =>
      Effect.gen(function* () {
        yield* w.home(personal).welcome(homeTakesFiles)
        yield* chooses(w, 1)
        yield* body(w)
      }),
    )

  it.effect('takes the files back only when chosen, and keeps the choice when the send did not go', () =>
    choosesFiles((w) =>
      Effect.gen(function* () {
        const asks = filesAsked(w)
        assert.deepInclude(asks.command, { back_to: 3 })
        yield* w.replyTo(asks, { event: 'chat_result', files: moved })
        yield* w.press(button('3 files stay'))
        yield* sees(w, '1 more stay: attn kept no copy')
        yield* w.expect(button('3 files go back')).toExist()
        yield* w.press(sends)
        const sent = submitted(w)
        assert.deepInclude(sent.command, { back_to: 3, restore_files: true })
        yield* w.replyTo(sent, { event: 'submit_result', delivered: false, message: 'not now' })
        yield* w.expect(button('Files go back')).toExist()
        yield* w.replyTo(filesAsked(w), { event: 'chat_result', files: { ...moved, changes: 1 } })
        yield* w.press(button('1 file goes back'))
        yield* w.press(sends)
        assert.notProperty(submitted(w).command, 'restore_files')
      }),
    ),
  )

  const working = chatOf(chat.rows, { ...one, state: { status: 'working', since: now } })

  it.effect('takes back the files that the agent still changes, and counts them when it stops', () =>
    chatWith(
      (w) =>
        Effect.gen(function* () {
          yield* w.home(personal).welcome(homeTakesFiles)
          yield* chooses(w, 1)
          yield* w.replyTo(filesAsked(w), { event: 'chat_result', files: { ...moved, changes: 0 } })
          yield* w.press(button('Files stay'))
          yield* w.press(sends)
          const sent = submitted(w)
          assert.deepInclude(sent.command, { back_to: 3, restore_files: true })
          yield* w.replyTo(sent, { event: 'submit_result', delivered: false, message: 'not now' })
          yield* w.replyTo(filesAsked(w), { event: 'chat_result', files: { ...moved, changes: 0 } })
          yield* w.press(button('Files go back'))
          yield* w.press(button('Files stay'))
          yield* w.showChat(chat)
          yield* w.replyTo(filesAsked(w), { event: 'chat_result', files: { ...moved, changes: 0 } })
          yield* w.press(button('Files go back'))
          yield* w.expect(button('Files stay')).toBeAbsent()
          yield* w.showChat(working)
          yield* w.showChat(chat)
          yield* w.replyTo(filesAsked(w), { event: 'chat_result', files: moved })
          yield* w.expect(button('3 files stay')).toExist()
        }),
      working,
    ),
  )

  it.effect('says why the files stay, and does not take them back then', () =>
    choosesFiles((w) =>
      Effect.gen(function* () {
        yield* w.refuse(filesAsked(w), 'the connection closed')
        yield* w.expect(button('Files stay')).toBeAbsent()
        yield* w.home(personal).welcome(homeTakesFiles)
        yield* w.replyTo(filesAsked(w), { event: 'chat_result', files: moved })
        yield* w.press(button('3 files stay'))
        yield* w.press(sends)
        yield* w.replyTo(submitted(w), { event: 'submit_result', delivered: false, message: 'not now' })
        const why = 'another agent works in this folder'
        yield* w.replyTo(filesAsked(w), { event: 'chat_result', error: why })
        yield* sees(w, why)
        assert.isTrue(yield* disabled(w, 'Files stay'))
        yield* w.press(sends)
        assert.notProperty(submitted(w).command, 'restore_files')
      }),
    ),
  )

  it.effect('offers no files where none changed, or where the home cannot take them back', () =>
    Effect.gen(function* () {
      yield* choosesFiles((w) =>
        Effect.gen(function* () {
          yield* w.replyTo(filesAsked(w), { event: 'chat_result', files: { ...moved, changes: 0 } })
          yield* w.expect(Locator.text('0 files stay')).toBeAbsent()
        }),
      )
      yield* choosesIn(chat, (w) => Effect.sync(() => assert.lengthOf(w.sent('chat_point_files'), 0)))
    }),
  )

  it.effect('says how many files went back with the turns', () =>
    chatWith(
      (w) =>
        Effect.gen(function* () {
          yield* sees(w, 'and 3 files · Teach it quotes')
          yield* w.expect(button('Bring back 2 messages and 3 files')).toExist()
        }),
      chatOf([...first, line('x', { said: 'Teach it quotes', files: 3 })], one),
    ),
  )

  it.effect('shows the first words of what was set aside, and the summary the agent got', () =>
    chatWith(
      (w) =>
        Effect.gen(function* () {
          yield* sees(w, ' · Teach it quotes')
          yield* sees(w, 'Claude Code got this summary')
          yield* sees(w, 'It was slower.')
          yield* w.expect(button('Show all')).toBeAbsent()
        }),
      chatOf([...first, line('x', { said: 'Teach it\nquotes', note: 'It was slower.' })], one),
    ),
  )

  it.effect('offers no going back on a home that would send the words as an ordinary message', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* w.home(personal).welcome(homeGoesBack - 1)
        yield* shows(w, chatOf([...first, line('x')], one))
        yield* sees(w, 'A margin.')
        yield* w.expect(button(here)).toBeAbsent()
        yield* w.expect(button('Read 2 messages set aside')).toBeAbsent()
        yield* w.expect(button('Bring back 2 messages')).toBeAbsent()
      }),
    ),
  )
})
