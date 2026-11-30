import { Locator, TestHost } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import type { PhoneAsk } from 'attn-phone-core/asks/ask'
import { Effect } from 'effect'
import { minutesAgo, now, personal, phone, role, session, testId, type World } from './world'

const board = 'data:image/png;base64,Ym9hcmQ='

const linked: PhoneAsk = {
  id: 'a-linked',
  sessionId: 's1',
  subject: 'Which store?',
  parts: [
    {
      markdown: 'Read old-work and `old-work`.\n\n![the board](shots/board.png)',
      question: null,
      amendedAt: null,
    },
  ],
  createdAt: now - 60_000,
  seedSlug: 'cache-store',
  seedTitle: 'Cache store',
  crewMember: null,
  chief: false,
  stranded: false,
  re: null,
  reply: null,
  tooLarge: null,
  files: [],
  commands: [],
  runsAt: null,
}

const gesture = (x0: number, dx: number, vx: number) => ({
  x0,
  y0: 400,
  moveX: x0 + dx,
  moveY: 400,
  dx,
  dy: 0,
  vx,
  vy: 0,
  numberActiveTouches: 0,
})

const startSwipe = (w: World, on: Locator.Locator, x0: number) => w.fire(on, 'panStart', gesture(x0, 12, 0))

const swipe = (w: World, on: Locator.Locator, dx: number, vx = 0) =>
  Effect.andThen(startSwipe(w, on, 8), w.fire(on, 'panEnd', gesture(8, dx, vx)))

const onIPhone = <E>(body: (w: World) => Effect.Effect<void, E, TestHost.TestHost>) =>
  phone({ pairings: [personal], platform: 'ios' }, (w) =>
    Effect.gen(function* () {
      yield* w.home(personal).welcome(9)
      yield* w.online(personal)
      yield* body(w)
    }),
  )

const mentioned = (w: World) =>
  w.replyTo(w.home(personal).request('ask_seed_mentions'), {
    event: 'ask_seed_mentions_result',
    mentions: [{ text: 'old-work', seed_id: 's-abcdef' }],
  })

const openLinkedAsk = (w: World) =>
  Effect.gen(function* () {
    yield* w.home(personal).asks([linked])
    yield* w.answer(
      w.take('fetchImage', (call) => call.src === 'shots/board.png'),
      board,
    )
    yield* w.press(testId('ask-entry'))
    yield* mentioned(w)
  })

describe('an edge swipe on the iPhone goes back as ‹ does', () => {
  it.effect(
    'from a mentioned seed to its ask, from a zoomed image to the ask, and from the ask to the queue',
    () =>
      onIPhone((w) =>
        Effect.gen(function* () {
          yield* openLinkedAsk(w)
          yield* w.press(role('button', 'old-work'))
          yield* w.replyTo(
            w.home(personal).request('seed_get', (command) => command['seed_id'] === 's-abcdef'),
            {
              event: 'seed_error',
              message: 'Unavailable',
            },
          )
          yield* w.expect(role('button', '‹ Ask')).toExist()

          yield* swipe(w, role('button', '‹ Ask'), 240)
          yield* mentioned(w)
          yield* w.expect(role('button', '‹ Queue')).toExist()

          yield* w.press(role('imagebutton', 'Open the board full screen'))
          yield* swipe(w, testId('zoom'), 240)
          yield* w.expect(testId('zoom')).toBeAbsent()
          yield* w.expect(role('button', '‹ Queue')).toExist()

          yield* swipe(w, role('button', '‹ Queue'), 240)
          assert.strictEqual(yield* w.screenHeader(), 'Queue')
        }),
      ),
  )

  it.effect('from a session to the queue, hiding the keyboard as ‹ Queue does', () =>
    onIPhone((w) =>
      Effect.gen(function* () {
        yield* w
          .home(personal)
          .sessions([{ ...session('a', 'Land the fix', 'waiting', minutesAgo(2)), terminalId: 't-a' }])
        yield* w.press(Locator.text('Land the fix', { exact: true }))
        w.device.showKeyboard(300)
        yield* w.expect(role('button', 'Hide')).toExist()
        yield* swipe(w, testId('terminal'), 240)
        assert.strictEqual(yield* w.screenHeader(), 'Queue')
        yield* w.press(Locator.text('Land the fix', { exact: true }))
        yield* w.expect(role('button', 'Hide')).toBeAbsent()
      }),
    ),
  )

  it.effect('stays when the swipe ends short and slow, or starts away from the left edge', () =>
    onIPhone((w) =>
      Effect.gen(function* () {
        yield* openLinkedAsk(w)
        const back = role('button', '‹ Queue')

        yield* swipe(w, back, 120, 0.2)
        yield* w.expectIgnored()
        yield* w.expect(back).toExist()

        yield* startSwipe(w, back, 120)
        yield* w.expectIgnored()
        yield* w.expect(back).toExist()

        yield* swipe(w, back, 80, 0.8)
        assert.strictEqual(yield* w.screenHeader(), 'Queue')
      }),
    ),
  )

  it.effect('takes no swipe on a tab, where there is nothing to go back to', () =>
    onIPhone((w) =>
      Effect.gen(function* () {
        yield* w.press(role('tab', 'Garden'))
        const thrown = yield* Effect.exit(startSwipe(w, role('header', 'Garden'), 8))
        assert.isTrue(thrown._tag === 'Failure', 'a tab takes a swipe')
      }),
    ),
  )
})
