import { Keyboard } from '@effect/ui-native/kit'
import { Locator, Scene } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import type { PhoneAsk } from 'attn-phone-core/asks/ask'
import { Effect } from 'effect'
import {
  AppMessage,
  AppNoDeps,
  GetAskSeedMentions,
  GetSeed,
  LoadImage,
  imageKey,
  swipeBackWidths,
} from './App'
import type { AppModel } from './model'
import {
  link,
  minutesAgo,
  now,
  online,
  personal,
  press,
  role,
  session,
  sessions,
  testId,
  type S,
} from './scenes'
import { TerminalIsland } from './terminal/Island'

const iPhoneWidth = 390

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

const startSwipe = (s: S, on: Locator.Locator, x0: number) => s.fire(on, 'panStart', gesture(x0, 12, 0))

const swipe = (s: S, on: Locator.Locator, dx: number, vx = 0) => {
  startSwipe(s, on, 8)
  return s.fire(on, 'panEnd', gesture(8, dx, vx))
}

const onIPhone = (model: AppModel) =>
  Effect.gen(function* () {
    const s = yield* Scene.make(AppNoDeps, {})
    return s
      .given({ ...model, homes: model.homes.map((home) => ({ ...home, api: 9 })) })
      .subscription(swipeBackWidths.key, AppMessage.MeasuredSwipeBack({ width: iPhoneWidth }))
  })

const mentioned = (s: S, version: number) =>
  s.resolve(
    GetAskSeedMentions.make({ pairingId: personal.id, askId: linked.id, version }),
    AppMessage.SucceededGetAskSeedMentions({
      pairingId: personal.id,
      askId: linked.id,
      version,
      mentions: [{ text: 'old-work', seed_id: 's-abcdef' }],
    }),
  )

const openLinkedAsk = (s: S) => {
  s.subscription(link(personal), AppMessage.ReceivedAsks({ pairingId: personal.id, asks: [linked] })).resolve(
    LoadImage.make({ pairingId: personal.id, askId: linked.id, src: 'shots/board.png' }),
    AppMessage.SucceededLoadImage({ key: imageKey(personal.id, linked.id, 'shots/board.png'), url: board }),
  )
  press(s, testId('ask-entry'))
  return mentioned(s, 1)
}

const screenHeader = (s: S) => Locator.textOf(s.all(role('header'))[0]!)

describe('an edge swipe on the iPhone goes back as ‹ does', () => {
  it.effect(
    'from a mentioned seed to its ask, from a zoomed image to the ask, and from the ask to the queue',
    () =>
      Effect.gen(function* () {
        const s = yield* onIPhone(online(personal))
        openLinkedAsk(s)
        press(s, role('button', 'old-work')).resolve(
          GetSeed.make({ pairingId: personal.id, seedId: 's-abcdef' }),
          AppMessage.FailedGetSeed({ pairingId: personal.id, seedId: 's-abcdef', message: 'Unavailable' }),
        )
        s.expect(role('button', '‹ Ask')).toExist()

        swipe(s, role('button', '‹ Ask'), 240)
        mentioned(s, 2)
        s.expect(role('button', '‹ Queue')).toExist()

        press(s, role('imagebutton', 'Open the board full screen'))
        swipe(s, testId('zoom'), 240)
        s.expect(testId('zoom')).toBeAbsent()
        s.expect(role('button', '‹ Queue')).toExist()

        swipe(s, role('button', '‹ Queue'), 240)
        assert.strictEqual(screenHeader(s), 'Queue')
      }),
  )

  it.effect('from a session to the queue, hiding the keyboard as ‹ Queue does', () =>
    Effect.gen(function* () {
      const s = yield* onIPhone(online(personal))
      s.subscription(
        link(personal),
        sessions(personal, [
          { ...session('a', 'Land the fix', 'waiting', minutesAgo(2)), terminalId: 't-a' },
        ]),
      )
      press(s, Locator.text('Land the fix', { exact: true })).expectMount(
        TerminalIsland({ pairingId: personal.id, terminalId: 't-a', scrollToBottom: null }),
      )
      swipe(s, testId('terminal'), 240).expectExact(Keyboard.Dismiss.make())
      s.resolve(Keyboard.Dismiss.make(), undefined)
      assert.strictEqual(screenHeader(s), 'Queue')
    }),
  )

  it.effect('stays when the swipe ends short and slow, or starts away from the left edge', () =>
    Effect.gen(function* () {
      const s = yield* onIPhone(online(personal))
      openLinkedAsk(s)
      const back = role('button', '‹ Queue')

      swipe(s, back, 120, 0.2).expectIgnored()
      s.expect(back).toExist()

      startSwipe(s, back, 120).expectIgnored()
      s.expect(back).toExist()

      swipe(s, back, 80, 0.8)
      assert.strictEqual(screenHeader(s), 'Queue')
    }),
  )

  it.effect('takes no swipe on a tab, where there is nothing to go back to', () =>
    Effect.gen(function* () {
      const s = yield* onIPhone(online(personal))
      press(s, role('tab', 'Garden'))
      assert.throws(() => startSwipe(s, role('header', 'Garden'), 8))
    }),
  )
})
