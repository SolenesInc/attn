import { Locator } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import type { ChatRow } from 'attn-phone-core/chat/rows'
import { homeModuleMessagesApi, homeCardsApi, homeReferencesApi } from 'attn-phone-core/link'
import { HomeGatewayFileKind } from 'attn-phone-core/homeGateway/generated'
import type { QueueSession } from 'attn-phone-core/queue'
import { Effect } from 'effect'
import { TestClock } from 'effect/testing'
import { minutesAgo, now, personal, phone, role, seed, session, testId, type World } from './world'

const chat: QueueSession = {
  ...session('s-1', 'Plan the release', 'waiting', minutesAgo(4)),
  kind: 'chat',
  agent: 'claude',
  agentName: 'Claude Code',
}
const other: QueueSession = session('s-2', 'Fix the gap', 'waiting', minutesAgo(9))

const row = (more: object = {}): ChatRow => ({
  _tag: 'card',
  id: 'k',
  entry: 1,
  module: 'poll',
  screen: 'vote',
  text: 'Which name wins?',
  ...more,
})

const forms = {
  module: 'poll',
  source: {
    version: 'v1',
    files: { 'vote.luau': 'return {}' },
    screens: [
      { name: 'vote', script: 'vote.luau' },
      { name: 'form', surface: 'answers' },
    ],
  },
  reset: true,
  changes: [{ path: ['poll', 'votes', 'a'], value: 2 }],
} as const
const attns = { module: 'attn', reset: true, changes: [] } as const

const showsChat = (w: World, cards: ReadonlyArray<ChatRow>) =>
  Effect.gen(function* () {
    yield* w.showChat({
      status: { _tag: 'Live' },
      state: { status: 'idle' },
      rows: [{ _tag: 'user', id: 'u', entry: 1, at: now, text: 'Ask me' }, ...cards],
      older: { more: false, reading: false },
      unfolded: new Map(),
      waiting: { calls: [], known: true },
    })
    yield* w.fire(testId('chat-feed'), 'layout', { layout: { x: 0, y: 0, width: 390, height: 2000 } })
    yield* w.fire(testId('chat-feed'), 'contentSizeChange', { width: 390, height: 2000 })
  })

const inChat = <E>(
  body: (w: World) => Effect.Effect<void, E, any>,
  { cards = [row()], api = homeCardsApi }: { cards?: ReadonlyArray<ChatRow>; api?: number } = {},
) =>
  phone({ pairings: [personal] }, (w) =>
    Effect.gen(function* () {
      yield* w.home(personal).welcome(api)
      yield* w.home(personal).garden([])
      yield* w.home(personal).sessions([chat, other])
      yield* w.press(Locator.text(chat.title))
      yield* showsChat(w, cards)
      yield* body(w)
    }),
  )

const screen = testId('chat-card-screen')
const sees = (w: World, text: string) => w.expect(Locator.text(text)).toExist()
const lacks = (w: World, text: string) => w.expect(Locator.text(text)).toBeAbsent()
const watches = (w: World) =>
  w.sent().flatMap(({ command }) => (command.cmd.startsWith('card_') ? [command] : []))

const drawn = (w: World) =>
  Effect.gen(function* () {
    yield* w.home(personal).moduleChanged(attns)
    yield* w.home(personal).moduleChanged(forms)
    yield* w.fire(screen, 'ready', {})
    yield* w.fire(screen, 'height', { height: 180 })
  })
const asks = (w: World, ...asked: ReadonlyArray<object>) =>
  w.fire(screen, 'ask', { asks: JSON.stringify(asked) })
const run = (command: string, args: object = {}) => ({ id: 'r-1', command, args })

describe('a module’s card in a chat', () => {
  it.effect('shows its text until its screen has drawn, and again once its module is gone', () =>
    inChat((w) =>
      Effect.gen(function* () {
        yield* sees(w, 'Which name wins?')
        assert.deepStrictEqual(watches(w), [{ cmd: 'card_watch', module: 'poll' }])
        yield* w.home(personal).moduleChanged(attns)
        yield* w.home(personal).moduleChanged(forms)
        yield* sees(w, 'Which name wins?')
        assert.deepStrictEqual(w.fed(), [])
        yield* w.fire(screen, 'ready', {})
        assert.deepStrictEqual(w.fed(), [
          { module: 'attn', reset: true, changes: [] },
          { module: 'poll', reset: true, changes: forms.changes },
        ])
        yield* w.fire(screen, 'height', { height: 180 })
        yield* lacks(w, 'Which name wins?')

        const vote = { path: ['poll', 'votes', 'b'], value: 1 }
        yield* w.home(personal).moduleChanged({ module: 'poll', changes: [vote] })
        assert.deepStrictEqual(w.fed().at(-1), { module: 'poll', reset: false, changes: [vote] })

        yield* w.home(personal).moduleChanged({ module: 'poll', reset: true, gone: true })
        yield* sees(w, 'Which name wins?')
        yield* w.expect(screen).toBeAbsent()
      }),
    ),
  )

  it.effect('carries the emoji that the bot put on the answer to its question', () =>
    inChat(
      (w) =>
        Effect.gen(function* () {
          yield* w.expect(testId('chat-reaction')).toExist()
          yield* sees(w, '👍')
          yield* w.expect(testId('chat-card')).toExist()
        }),
      {
        cards: [
          row({ subject: { ask: 'a-1' } }),
          { _tag: 'user', id: 'yes', entry: 2, ask: 'a-1', text: 'The larch', reaction: '👍' },
        ],
      },
    ),
  )

  it.effect('keeps its text for a screen its module lacks and for a question that is gone', () =>
    inChat(
      (w) =>
        Effect.gen(function* () {
          const asked = { path: ['attn', 'asks', 'a-1'], value: { id: 'a-1' } }
          yield* w.home(personal).moduleChanged({ ...attns, changes: [asked] })
          yield* w.home(personal).moduleChanged(forms)
          yield* w.expect(screen).toExist()
          yield* sees(w, 'A lost screen')
          const answered = { path: ['attn', 'asks_answered', 'a-1'], value: { subject: 'Which name wins?' } }
          yield* w.home(personal).moduleChanged({ module: 'attn', changes: [{ path: asked.path }, answered] })
          yield* w.expect(screen).toExist()
          yield* w.home(personal).moduleChanged({ module: 'attn', changes: [{ path: answered.path }] })
          yield* w.expect(screen).toBeAbsent()
          yield* sees(w, 'Which name wins?')
          assert.deepStrictEqual(watches(w), [
            { cmd: 'card_watch', module: 'poll', subjects: [{ ask: 'a-1' }] },
          ])
        }),
      { cards: [row({ subject: { ask: 'a-1' } }), row({ id: 'l', screen: 'lost', text: 'A lost screen' })] },
    ),
  )

  it.effect('stops with its screen, and starts whole when the chat opens again', () =>
    inChat((w) =>
      Effect.gen(function* () {
        yield* drawn(w)
        assert.strictEqual(w.cardViews(), 1)
        yield* w.press(role('button', 'Back'))
        yield* TestClock.adjust('1 second')
        assert.strictEqual(w.cardViews(), 0, 'its view had time to hand over what it still saves')
        assert.deepStrictEqual(watches(w), [
          { cmd: 'card_watch', module: 'poll' },
          { cmd: 'card_unwatch', module: 'poll' },
        ])
        yield* w.press(Locator.text(chat.title))
        yield* showsChat(w, [row()])
        assert.deepStrictEqual(watches(w).at(-1), { cmd: 'card_watch', module: 'poll' })
        yield* sees(w, 'Which name wins?')
      }),
    ),
  )

  it.effect('runs a command and a write at its home, and hears how each ended', () =>
    inChat((w) =>
      Effect.gen(function* () {
        yield* drawn(w)
        yield* asks(w, run('vote', { for: 'a' }), { id: 'w-1', path: ['votes', 'a'], value: 1 })
        const ran = w.home(personal).request('module_run')
        assert.deepStrictEqual(ran.command, {
          cmd: 'module_run',
          module: 'poll',
          run_id: 'r-1',
          command: 'vote',
          args: { for: 'a' },
        })
        yield* w.replyTo(ran, { event: 'module_result', outcome: 'ok', result: 3 })
        const wrote = w.home(personal).request('module_write')
        assert.deepStrictEqual(wrote.command, {
          cmd: 'module_write',
          module: 'poll',
          path: ['votes', 'a'],
          value: 1,
        })
        yield* w.replyTo(wrote, { event: 'module_result', outcome: 'refused', reason: 'votes are closed' })
        yield* asks(w, { ...run('vote'), id: 'r-2' })
        yield* w.refuse(w.home(personal).request('module_run'), 'the connection dropped')
        assert.deepStrictEqual(w.cardAnswers(), [
          { id: 'r-1', outcome: 'ok', result: 3 },
          { id: 'w-1', outcome: 'refused', reason: 'votes are closed' },
          { id: 'r-2', outcome: 'unknown', reason: 'the connection dropped' },
        ])
      }),
    ),
  )

  const says = (w: World) => asks(w, run('agent.message', { id: 's-2', text: 'Count again' }))

  it.effect('sends an agent the message of a press, and hears whether it arrived', () =>
    inChat(
      (w) =>
        Effect.gen(function* () {
          yield* drawn(w)
          yield* says(w)
          const sent = w.home(personal).request('share_send')
          assert.deepInclude(sent.command, {
            session_id: 's-2',
            text: 'Count again',
            file_ids: [],
            module: 'poll',
          })
          yield* w.replyTo(sent, { event: 'share_send_result' })
          assert.deepStrictEqual(w.cardAnswers(), [{ id: 'r-1', outcome: 'ok' }])
          assert.deepStrictEqual(w.sent('module_run'), [])
        }),
      { api: homeModuleMessagesApi },
    ),
  )

  it.effect('sends no message through a home that would not name the module', () =>
    inChat(
      (w) =>
        Effect.gen(function* () {
          yield* drawn(w)
          yield* says(w)
          assert.deepStrictEqual(w.sent('share_send'), [])
          const [answer] = w.cardAnswers()
          assert.deepInclude(answer, { id: 'r-1', outcome: 'refused' })
          assert.include(answer?.reason, 'Update attn on')
        }),
      { api: homeModuleMessagesApi - 1 },
    ),
  )

  it.effect('saves the pictures that a script draws, and says why one is not there', () =>
    inChat((w) =>
      Effect.gen(function* () {
        yield* drawn(w)
        const picture = {
          name: 'the harbour.png',
          kind: HomeGatewayFileKind.Picture,
          mediaType: 'image/png',
          bytes: 3,
          copyMadeAt: null,
          path: 'p/the harbour.png',
          uri: 'file:///files/p/the%20harbour.png',
          keptUntil: now + 1000,
        }
        yield* asks(w, { id: 'p-1', picture: 'photos/the harbour.png' })
        assert.deepStrictEqual(w.openedLinks().at(-1)!.link, {
          target: 'photos/the harbour.png',
          shownBy: { module: 'poll' },
        })
        yield* w.tellFile({ _tag: 'Saved', file: picture })
        yield* asks(w, { id: 'p-2', picture: 'gone.png' })
        yield* w.tellFile({ _tag: 'Failed', message: 'no such file', refused: true })
        assert.deepStrictEqual(w.cardAnswers(), [
          { id: 'p-1', outcome: 'ok', file: '/files/p/the harbour.png' },
          { id: 'p-2', outcome: 'refused', reason: 'no such file' },
        ])
      }),
    ),
  )

  it.effect('searches the garden for a script, and says why it could not', () =>
    inChat((w) =>
      Effect.gen(function* () {
        yield* drawn(w)
        const seeds = {
          search: 'receipts',
          closed: true,
          worker_of: 'b-1',
          ids: ['s-9'],
          bed_id: 'b-9',
          no_plot: true,
          tender_id: 'chief',
          first: 20,
          after: 's-10',
        }
        yield* asks(w, { id: 'g-1', seeds })
        const search = w.home(personal).request('garden_search')
        assert.deepStrictEqual(search.command, { cmd: 'garden_search', ...seeds })
        const found = {
          id: 's-9',
          title: 'Sort the receipts',
          step_slug: 'sort-the-receipts',
          status: 'harvested',
          created_at: '2026-01-02T08:00:00Z',
          closed_at: '2026-01-03T08:00:00Z',
        }
        yield* w.replyTo(search, { event: 'garden_search_result', seeds: [found], total: 3 })
        yield* asks(w, { id: 'g-2', seeds })
        yield* w.refuse(w.home(personal).request('garden_search'), 'Studio is not connected')
        assert.deepStrictEqual(w.cardAnswers(), [
          { id: 'g-1', outcome: 'ok', result: { seeds: [found], total: 3 } },
          { id: 'g-2', outcome: 'unknown', reason: 'Studio is not connected' },
        ])

        yield* asks(w, { id: 'g-3', seeds: { search: '', ids: [], first: 20 } })
        assert.deepStrictEqual(w.cardAnswers().at(-1), {
          id: 'g-3',
          outcome: 'ok',
          result: { seeds: [], total: 0 },
        })
      }),
    ),
  )

  it.effect('keeps the field being typed in where it is when the keyboard shortens the chat', () =>
    inChat((w) =>
      Effect.gen(function* () {
        yield* drawn(w)
        const feed = testId('chat-feed')
        const shortenTo = (height: number) =>
          w.fire(feed, 'layout', { layout: { x: 0, y: 0, width: 390, height } })
        const end = { x: 0, y: 1500, width: 390, height: 500, contentWidth: 390, contentHeight: 2000 }
        yield* shortenTo(500)
        yield* w.fire(feed, 'scroll', end)
        const before = w.endScrolls()
        yield* shortenTo(450)
        const followed = w.endScrolls()
        assert.isAbove(followed, before)
        yield* w.fire(feed, 'scroll', { ...end, y: 1550, height: 450 })
        yield* w.fire(screen, 'keyboard', {})
        yield* shortenTo(300)
        assert.strictEqual(w.endScrolls(), followed)
      }),
    ),
  )

  it.effect('asks the person what its home wants confirmed, and runs it only when they agree', () =>
    inChat((w) =>
      Effect.gen(function* () {
        yield* drawn(w)
        const confirm = { title: 'Merge #12?', lead: 'Into main.', yes: 'Merge' }
        const merge = run('pr.merge', { id: 'pr-12' })
        const asked = () =>
          Effect.andThen(
            asks(w, merge),
            Effect.suspend(() =>
              w.replyTo(w.home(personal).request('module_run'), { event: 'module_result', confirm }),
            ),
          )
        yield* asked()
        const first = w.take('confirm')
        assert.deepStrictEqual(first.question, confirm)
        yield* w.answer(first, false)
        assert.deepStrictEqual(w.cardAnswers(), [{ id: 'r-1', outcome: 'refused', reason: 'Cancelled' }])
        yield* asked()
        yield* w.answer(w.take('confirm'), true)
        const again = w.home(personal).request('module_run')
        assert.deepInclude(again.command, { command: 'pr.merge', confirmed: true })
        yield* w.replyTo(again, { event: 'module_result', outcome: 'ok' })
        assert.deepStrictEqual(w.cardAnswers().at(-1), { id: 'r-1', outcome: 'ok' })
      }),
    ),
  )

  it.effect('opens an agent on this phone, and says why it cannot open what it does not name', () =>
    inChat((w) =>
      Effect.gen(function* () {
        yield* drawn(w)
        yield* asks(w, run('agent.open'))
        assert.deepStrictEqual(w.cardAnswers(), [
          { id: 'r-1', outcome: 'refused', reason: 'attn.run("agent.open") needs id' },
        ])
        yield* asks(w, run('link.open', { url: 'attn://session/s-2' }))
        assert.deepStrictEqual(w.sent('module_run'), [])
        yield* w.expect(screen).toBeAbsent()
        yield* sees(w, 'Fix the gap')
      }),
    ),
  )

  it.effect('opens a link to a seed here and never in the browser, whichever form its address has', () =>
    Effect.forEach(['attn://seed/s-4n8r2k', 'http://attn.localhost/#seed/s-4n8r2k'], (url) =>
      Effect.forEach(['the card', 'the home'], (opener) =>
        inChat((w) =>
          Effect.gen(function* () {
            yield* drawn(w)
            if (opener === 'the card') yield* asks(w, run('link.open', { url }))
            else {
              yield* asks(w, run('pr.show'))
              yield* w.replyTo(w.home(personal).request('module_run'), {
                event: 'module_result',
                outcome: 'ok',
                opens: { url },
              })
            }
            assert.strictEqual(w.home(personal).request('seed_get').command['seed_id'], 's-4n8r2k')
            assert.deepStrictEqual(
              w.device.log().filter(({ _tag }) => _tag === 'OpenURL'),
              [],
            )
          }),
        ),
      ),
    ),
  )

  it.effect('copies an id that a person taps in its screen, and offers that on a hold', () =>
    inChat(
      (w) =>
        Effect.gen(function* () {
          yield* drawn(w)
          yield* w.home(personal).garden([seed('s-4n8r2k', 'Fix the rounding')])
          yield* w.stands('chat-card-screen', { x: 20, y: 300, width: 350, height: 180 })
          const touched = (named: string, held: boolean) =>
            asks(w, { id: 't-1', named, held, at: [40, 30.5] })

          yield* touched('s-4n8r2k', false)
          const copy = w.take('copy')
          assert.strictEqual(copy.text, 's-4n8r2k')
          yield* w.answer(copy, undefined)
          yield* w.expect(testId('copy-feedback')).toHaveText('Seed id copied')

          for (const named of ['attn://seed/s-4n8r2k', 'http://attn.localhost/#seed/s-4n8r2k']) {
            yield* touched(named, true)
            yield* w.press(role('menuitem', 'Copy ID'))
            const held = w.take('copy')
            assert.strictEqual(held.text, 's-4n8r2k')
            yield* w.answer(held, undefined)
          }

          yield* touched('fix-the-rounding', false)
          yield* w.replyTo(
            w.home(personal).request('seed_lookup', (command) => Array.isArray(command['slugs'])),
            {
              event: 'seed_lookup_result',
              seeds: [],
              resolved_slugs: [{ slug: 'fix-the-rounding', seed_id: 's-4n8r2k' }],
            },
          )
          const named = w.take('copy')
          assert.strictEqual(named.text, 's-4n8r2k')
          yield* w.answer(named, undefined)

          yield* touched('attn://bot/b-4m2k8p', true)
          yield* w.expect(testId('reference-menu')).toBeAbsent()
          assert.deepStrictEqual(w.sent('module_run'), [])
          assert.deepStrictEqual(w.cardAnswers(), [])
        }),
      { api: homeReferencesApi },
    ),
  )

  it.effect('copies an id in the text it shows in the place of its screen', () =>
    inChat(
      (w) =>
        Effect.gen(function* () {
          yield* w.home(personal).garden([seed('s-4n8r2k', 'Fix the rounding')])
          yield* sees(w, 'Is s-4n8r2k done?')
          yield* w.press(role('link', 'Copy s-4n8r2k'))
          assert.strictEqual(w.take('copy').text, 's-4n8r2k')
        }),
      { cards: [row({ text: 'Is s-4n8r2k done?' })] },
    ),
  )

  it.effect('draws a surface with the phone’s own controls and runs its actions at the module', () =>
    inChat(
      (w) =>
        Effect.gen(function* () {
          yield* w.home(personal).moduleChanged(attns)
          const ship = { k: 'button', p: { label: 'Ship', actions: { press: 'ship' } }, parent: '', at: 'a' }
          yield* w.home(personal).moduleChanged({
            ...forms,
            changes: [{ path: ['poll', 'answers', 'nodes'], value: { ship } }],
          })
          yield* w.press(role('button', 'Ship'))
          const ran = w.home(personal).request('module_run')
          assert.deepInclude(ran.command, {
            module: 'poll',
            command: 'ship',
            args: { surface: 'answers', id: 'ship' },
          })
          yield* w.replyTo(ran, { event: 'module_result', outcome: 'refused', reason: 'main is red' })
          yield* sees(w, 'main is red')
        }),
      { cards: [row({ screen: 'form' })] },
    ),
  )
})
