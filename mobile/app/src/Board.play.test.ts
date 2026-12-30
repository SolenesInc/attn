import { assert, describe, it } from '@effect/vitest'
import { homeModuleMessagesApi } from 'attn-phone-core/link'
import { Effect } from 'effect'
import { TestClock } from 'effect/testing'
import { personal, phone, role, testId, type World } from './world'

const screen = testId('chat-card-screen')
const plan = { path: ['draw', 'boards', 'plan'], value: { name: 'Plan', made: '2026-12-01T10:00:00Z' } }
const item = ['items', 'plan', 'pen-1']
const stroke = { type: 'pen', x: 1, y: 2, points: [0, 0, 5, 5] }

const sends = (w: World, ...changes: ReadonlyArray<object>) =>
  w.home(personal).moduleChanged({
    module: 'draw',
    reset: true,
    source: {
      version: 'v1',
      files: { 'board.luau': 'return {}' },
      screens: [{ name: 'board', script: 'board.luau' }],
    },
    changes,
  })

const connects = (w: World, ...changes: ReadonlyArray<object>) =>
  Effect.gen(function* () {
    yield* w.home(personal).welcome(homeModuleMessagesApi)
    yield* w.home(personal).sessions([], [], [], true)
    yield* w.home(personal).moduleChanged({ module: 'attn', reset: true })
    yield* sends(w, ...changes)
  })

const opensPlan = (w: World) =>
  Effect.gen(function* () {
    yield* w.home(personal).welcome(homeModuleMessagesApi)
    yield* w.home(personal).sessions([], [], [], true)
    yield* w.press(role('tab', 'Notebook'))
    yield* sends(w, plan)
    yield* w.press(testId('notebook-board'))
    yield* w.home(personal).moduleChanged({ module: 'attn', reset: true })
    yield* w.fire(screen, 'ready', {})
  })

const asks = (w: World, ...asked: ReadonlyArray<object>) =>
  w.fire(screen, 'ask', { asks: JSON.stringify(asked) })
const writes = (w: World) =>
  w.sent().flatMap(({ command }) => (command.cmd === 'module_write' ? [command] : []))

describe('the Board on a phone', () => {
  it.effect('keeps what is drawn without a connection, and sends it once the app runs again', () =>
    Effect.gen(function* () {
      const kept: Array<readonly [string, string]> = []
      yield* phone({ pairings: [personal] }, (w) =>
        Effect.gen(function* () {
          yield* opensPlan(w)
          yield* w.home(personal).offline()
          yield* asks(w, { id: 'p-1', path: item, value: stroke })
          assert.deepStrictEqual(w.cardAnswers(), [{ id: 'p-1', outcome: 'ok' }])
          yield* w.press(role('button', '‹ Back'))
          assert.deepStrictEqual(writes(w), [])
          kept.push(...w.disk())
          assert.strictEqual(kept.length, 1)
        }),
      )
      yield* phone({ pairings: [personal], kept }, (w) =>
        Effect.gen(function* () {
          yield* connects(w, plan)
          yield* w.replyTo(w.home(personal).request('module_write'), {
            event: 'module_result',
            outcome: 'ok',
          })
          yield* TestClock.adjust('10 millis')
          assert.deepStrictEqual(writes(w), [
            { cmd: 'module_write', module: 'draw', path: item, value: stroke } as never,
          ])
          assert.deepStrictEqual(w.disk(), [])
          assert.deepStrictEqual(w.notices(), [])
        }),
      )
    }),
  )

  it.effect('says so when the board was deleted before what was drawn arrived', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* opensPlan(w)
        yield* w.home(personal).offline()
        yield* asks(w, { id: 'p-1', path: item, value: stroke })
        yield* connects(w)
        assert.deepStrictEqual(writes(w), [])
        const [notice] = w.notices()
        assert.strictEqual(notice?.title, 'The board or page is gone')
        assert.strictEqual(w.disk().length, 1, 'it is told again until the person has read it')
        notice!.read()
        yield* w.settle
        assert.deepStrictEqual(w.disk(), [])
      }),
    ),
  )

  it.effect('sends what its screen still saves as the person leaves', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* opensPlan(w)
        const instance = String(yield* w.prop(screen, 'instance'))
        yield* w.press(role('button', '‹ Back'))
        yield* w.hiddenWrites(instance, [{ id: 'p-1', path: item, value: stroke }])
        assert.deepStrictEqual(w.cardAnswers(), [{ id: 'p-1', outcome: 'ok' }])
        assert.strictEqual(writes(w).length, 1)
        const last = { path: ['last', 'board'], value: 'plan' }
        yield* w.hiddenWrites(instance, [{ id: 'p-2', ...last }])
        assert.deepInclude(
          writes(w).at(-1),
          last,
          'the phone does not keep it, so it goes to the home at once',
        )
      }),
    ),
  )

  it.effect('gives the person their words back when a message is refused after they left', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* opensPlan(w)
        const text = 'Add a cache\n\nFrom the board "Plan" (board plan, page plan).'
        yield* asks(w, { id: 'm-1', command: 'agent.message', args: { id: 's-2', text } })
        assert.strictEqual(w.disk().length, 1, 'the words are kept while the message is sent')
        const sent = w.home(personal).request('share_send')
        yield* w.press(role('button', '‹ Back'))
        yield* w.replyTo(sent, { event: 'share_send_result', error: 'That agent is closed' })
        yield* TestClock.adjust('10 millis')
        const [notice] = w.notices()
        assert.strictEqual(notice?.title, 'Your message was not sent')
        assert.include(notice?.lead, 'That agent is closed')
        assert.strictEqual(notice?.words, 'Add a cache')
        notice!.read()
        yield* w.settle
        assert.deepStrictEqual(w.disk(), [])
      }),
    ),
  )
})
