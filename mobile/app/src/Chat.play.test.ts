import { Locator } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import { vi } from 'vitest'
import type { ChatView } from 'attn-phone-core/chat/chat'
import type { ChatRow } from 'attn-phone-core/chat/rows'
import type { ChatCallRow } from 'attn-phone-core/chat/rows.generated'
import type { QueueSession } from 'attn-phone-core/queue'
import { Effect } from 'effect'
import { TestClock } from 'effect/testing'
import { now, nth, minutesAgo, personal, phone, role, session, testId, type World } from './world'

vi.mock(import('./chat/shows.generated'), () => ({ showsChats: true }))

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
  waiting: { calls: [] },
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
        yield* w.showChat(chatOf([...rows, waits], { state, waiting: { calls: [waits] } }))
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
