import { Locator, TestHost } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import type { PhoneAsk } from 'attn-phone-core/asks/ask'
import type { GardenSeed, SeedDetail } from 'attn-phone-core/garden/seed'
import { Effect } from 'effect'
import {
  minutesAgo,
  now,
  nth,
  personal,
  phone,
  role,
  session,
  testId,
  textbox,
  type World,
  loadsAskImage,
} from './world'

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

const window = { x: 0, y: 0, width: 390, height: 844 }

type TreeNode = { readonly handlers?: Record<string, unknown>; readonly parent?: TreeNode }

const layOutViewsAround = (w: World, on: Locator.Locator) =>
  Effect.gen(function* () {
    const [node] = yield* w.all(on)
    const listening: Array<TreeNode> = []
    for (let view = node as TreeNode | undefined; view; view = view.parent)
      if (view.handlers?.['layout']) listening.push(view)
    for (const view of listening)
      yield* w.fire({ description: 'a view around it', all: () => [view as never] }, 'layout', {
        layout: window,
      })
  })

const swipe = (w: World, on: Locator.Locator, dx: number, vx = 0) =>
  Effect.gen(function* () {
    yield* layOutViewsAround(w, on)
    yield* startSwipe(w, on, 8)
    yield* w.fire(on, 'panEnd', gesture(8, dx, vx))
  })

const swipeBack = (w: World, on: Locator.Locator, dx: number, vx = 0) =>
  Effect.andThen(swipe(w, on, dx, vx), w.expectIgnored())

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
    yield* w.answer(w.take('fetchImage', loadsAskImage('shots/board.png')), board)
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

          yield* swipeBack(w, role('button', '‹ Ask'), 240)
          yield* w.expect(role('button', '‹ Queue')).toExist()

          yield* w.press(role('imagebutton', 'Open the board full screen'))
          yield* swipe(w, testId('zoom'), 240)
          yield* w.expect(testId('zoom')).toBeAbsent()
          yield* w.expect(role('button', '‹ Queue')).toExist()

          yield* swipeBack(w, role('button', '‹ Queue'), 240)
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
        yield* swipeBack(w, testId('terminal'), 240)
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

        yield* swipeBack(w, back, 120, 0.2)
        yield* w.expect(back).toExist()

        yield* startSwipe(w, back, 120)
        yield* w.expectIgnored()
        yield* w.expect(back).toExist()

        yield* swipeBack(w, back, 80, 0.8)
        assert.strictEqual(yield* w.screenHeader(), 'Queue')
      }),
    ),
  )

  it.effect('closes a full-screen view only when the swipe passes halfway from the left edge', () =>
    onIPhone((w) =>
      Effect.gen(function* () {
        yield* openLinkedAsk(w)
        yield* w.press(role('imagebutton', 'Open the board full screen'))
        const zoom = testId('zoom')

        yield* startSwipe(w, zoom, 8)
        yield* w.fire(zoom, 'panEnd', gesture(8, 120, 0.2))
        yield* w.expectIgnored()
        yield* w.expect(zoom).toExist()

        yield* startSwipe(w, zoom, 120)
        yield* w.expectIgnored()
        yield* w.expect(zoom).toExist()

        yield* startSwipe(w, zoom, 8)
        yield* w.fire(zoom, 'panEnd', gesture(8, 80, 0.8))
        yield* w.expect(zoom).toBeAbsent()
        yield* w.expect(role('button', '‹ Queue')).toExist()
      }),
    ),
  )

  it.effect('takes no swipe on a full-screen view on Android', () =>
    phone({ pairings: [personal], platform: 'android' }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).welcome(9)
        yield* w.online(personal)
        yield* openLinkedAsk(w)
        yield* w.press(role('imagebutton', 'Open the board full screen'))
        yield* w.expect(testId('zoom')).toExist()
        yield* startSwipe(w, testId('zoom'), 8)
        yield* w.expectIgnored()
        yield* w.fire(testId('zoom'), 'panEnd', gesture(8, 300, 0.8))
        yield* w.expectIgnored()
        yield* w.expect(testId('zoom')).toExist()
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

const seed = (index: number, fields: Partial<GardenSeed> = {}): GardenSeed => ({
  id: `s-${index}`,
  slug: `seed-${index}`,
  title: `Seed ${index}`,
  status: 'planted',
  tender: null,
  claimed: false,
  ready: true,
  plotId: null,
  waitsFor: [],
  progress: null,
  checks: null,
  stateChangedAt: now - index * 60_000,
  reason: null,
  wait: null,
  ...fields,
})

const garden = Array.from({ length: 120 }, (_, index) => seed(index))

const detailOf = (shown: GardenSeed, children: ReadonlyArray<GardenSeed> = []): SeedDetail => ({
  seed: shown,
  body: `About ${shown.title}.`,
  bodyTooLarge: null,
  bodyDocJson: null,
  bodyDocSha256: null,
  bodyDocTooLarge: null,
  checks: [],
  children,
  log: [],
  logTotal: 0,
})

const loadSeed = (w: World, detail: SeedDetail) =>
  w.seedDetail(
    w.home(personal).request('seed_get', (command) => command['seed_id'] === detail.seed.id),
    detail,
  )

const inGarden = <E>(
  platform: 'ios' | 'android',
  seeds: ReadonlyArray<GardenSeed>,
  body: (w: World) => Effect.Effect<void, E, TestHost.TestHost>,
) =>
  phone({ pairings: [personal], platform }, (w) =>
    Effect.gen(function* () {
      yield* w.home(personal).welcome(9)
      yield* w.home(personal).sessions([])
      yield* w.home(personal).garden(seeds)
      yield* w.press(role('tab', 'Garden'))
      yield* body(w)
    }),
  )

const exited = (w: World) => w.device.log().some((entry) => entry._tag === 'Exit')

const shownSeeds = (w: World) => w.texts(testId('seed-entry'))

const scrollFarDown = (w: World) =>
  w.fire(Locator.tag('scroll'), 'scroll', {
    x: 0,
    y: 80 * 68,
    width: 390,
    height: 700,
    contentWidth: 390,
    contentHeight: garden.length * 68,
  })

const openFarSeed = (w: World) =>
  Effect.gen(function* () {
    yield* scrollFarDown(w)
    const shown = yield* shownSeeds(w)
    assert.isFalse(
      shown.some((text) => text.includes('Seed 0 ')),
      'the first rows are still drawn after scrolling far down',
    )
    yield* w.press(nth(testId('seed-entry'), shown.length - 1))
    const get = w.home(personal).request('seed_get')
    yield* w.seedDetail(get, detailOf(garden.find((candidate) => candidate.id === get.command['seed_id'])!))
    yield* w.expect(role('button', '‹ Garden')).toExist()
    return shown
  })

describe('a covered screen keeps its place', () => {
  it.effect('the Garden is at the same rows after ‹ from a seed far down it', () =>
    inGarden('android', garden, (w) =>
      Effect.gen(function* () {
        const shown = yield* openFarSeed(w)
        yield* w.press(role('button', '‹ Garden'))
        assert.deepStrictEqual(yield* shownSeeds(w), shown)
        assert.strictEqual(w.sent('seed_get').length, 1)
      }),
    ),
  )

  it.effect('the Garden is at the same rows after Android Back from a seed far down it', () =>
    inGarden('android', garden, (w) =>
      Effect.gen(function* () {
        const shown = yield* openFarSeed(w)
        w.device.pressBack()
        yield* w.settle
        assert.deepStrictEqual(yield* shownSeeds(w), shown)
      }),
    ),
  )

  it.effect('the Garden is at the same rows after an edge swipe from a seed far down it', () =>
    inGarden('ios', garden, (w) =>
      Effect.gen(function* () {
        const shown = yield* openFarSeed(w)
        yield* swipeBack(w, role('button', '‹ Garden'), 240)
        assert.deepStrictEqual(yield* shownSeeds(w), shown)
      }),
    ),
  )

  it.effect('a plot under its child keeps the move being written and is not read again', () => {
    const child = seed(2, { plotId: 's-1' })
    const plot = seed(1, {
      progress: { total: 1, done: 0, withered: 0, growing: 0, parked: 0, ready: 1, blocked: 0 },
    })
    return inGarden('android', [plot, child], (w) =>
      Effect.gen(function* () {
        yield* w.press(role('button', 'Seed 1'))
        yield* loadSeed(w, detailOf(plot, [child]))
        yield* w.press(role('button', 'Park'))
        yield* w.type(textbox('What are you leaving it at?'), 'Half written')
        yield* w.press(role('button', 'Seed 2'))
        yield* loadSeed(w, detailOf(child))
        yield* w.expect(role('button', '‹ Seed 1')).toExist()
        yield* w.press(role('button', '‹ Seed 1'))
        assert.strictEqual(yield* w.prop(textbox('What are you leaving it at?'), 'value'), 'Half written')
        assert.deepStrictEqual(
          w.sent('seed_get').map(({ command }) => command['seed_id']),
          ['s-1', 's-2'],
        )
      }),
    )
  })
})

describe('the keyboard', () => {
  it.effect('closes when a screen opens over the one being typed in', () =>
    onIPhone((w) =>
      Effect.gen(function* () {
        yield* openLinkedAsk(w)
        w.device.showKeyboard(300)
        yield* w.settle
        assert.isTrue(yield* w.keyboardOpen)
        yield* w.press(role('button', 'old-work'))
        assert.isFalse(yield* w.keyboardOpen)
      }),
    ),
  )
})

describe('a leaving screen', () => {
  it.effect('keeps its back label while it slides out', () =>
    onIPhone((w) =>
      Effect.gen(function* () {
        yield* openLinkedAsk(w)
        yield* w.press(role('button', 'old-work'))
        yield* w.replyTo(
          w.home(personal).request('seed_get', (command) => command['seed_id'] === 's-abcdef'),
          { event: 'seed_error', message: 'Unavailable' },
        )
        yield* layOutViewsAround(w, role('button', '‹ Ask'))
        const drawn = () => w.play.root.all(role('button', /^‹/)).map((node) => Locator.textOf(node as never))
        yield* w.pressMidSlide(role('button', '‹ Ask'))
        assert.deepStrictEqual(drawn(), ['‹ Queue', '‹ Ask'])
        yield* w.endSlides
        assert.deepStrictEqual(drawn(), ['‹ Queue'])
      }),
    ),
  )
})

describe('tabs and Back', () => {
  it.effect('a tab press shows the tab’s first screen, and a press on the open tab leaves its seeds', () =>
    inGarden('android', garden, (w) =>
      Effect.gen(function* () {
        yield* w.press(role('button', 'Seed 3'))
        yield* loadSeed(w, detailOf(garden[3]!))
        yield* w.press(role('tab', 'Queue'))
        assert.strictEqual(yield* w.screenHeader(), 'Queue')
        yield* w.press(role('tab', 'Garden'))
        assert.strictEqual(yield* w.screenHeader(), 'Garden')

        yield* w.press(role('button', 'Seed 3'))
        yield* loadSeed(w, detailOf(garden[3]!))
        yield* w.press(role('tab', 'Garden'))
        assert.strictEqual(yield* w.screenHeader(), 'Garden')
        assert.isFalse(exited(w))
        w.device.pressBack()
        yield* w.settle
        assert.isTrue(exited(w), 'Back found a screen under the tab’s first screen')
      }),
    ),
  )

  it.effect('a notification opens its ask over the queue from deep in the Garden', () =>
    inGarden('android', garden, (w) =>
      Effect.gen(function* () {
        yield* w.press(role('button', 'Seed 3'))
        yield* loadSeed(w, detailOf(garden[3]!))
        yield* w.home(personal).asks([linked])
        yield* w.tap({
          homeId: personal.homeId,
          profileId: personal.profileId,
          sessionId: 's1',
          askId: linked.id,
          call: '',
        })
        yield* w.expect(role('header', 'Which store?')).toExist()
        w.device.pressBack()
        yield* w.settle
        assert.strictEqual(yield* w.screenHeader(), 'Queue')
      }),
    ),
  )

  it.effect('Android Back on a tab’s first screen leaves the app', () =>
    inGarden('android', garden, (w) =>
      Effect.gen(function* () {
        w.device.pressBack()
        yield* w.settle
        assert.isTrue(exited(w))
      }),
    ),
  )
})
