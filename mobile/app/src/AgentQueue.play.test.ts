import { Locator } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import type { PhoneAsk, Question } from 'attn-phone-core/asks/ask'
import { homeAskDismissApi } from 'attn-phone-core/link'
import type { QueueSession } from 'attn-phone-core/queue'
import { Effect } from 'effect'
import {
  layOutViewsAround,
  linux,
  minutesAgo,
  now,
  personal,
  phone,
  role,
  session,
  testId,
  type World,
} from './world'

const question: Question = {
  key: 'q1',
  kind: 'one',
  prompt: 'Go ahead?',
  context: null,
  choices: [
    { label: 'Yes', description: null },
    { label: 'No', description: null },
  ],
  recommended: 'Yes',
  default: null,
  when: [],
  number: null,
}

const ask = (
  id: string,
  sessionId: string,
  subject: string,
  minutes: number,
  asks: Question | null = question,
): PhoneAsk => ({
  id,
  sessionId,
  subject,
  parts: [{ markdown: `About ${subject}`, question: asks, amendedAt: null }],
  createdAt: minutesAgo(minutes),
  seedSlug: 'faster-builds',
  seedTitle: 'Faster builds',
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
})

const closed = (open: PhoneAsk): PhoneAsk => ({
  ...open,
  reply: { answers: [], note: '', files: [], dismissed: false, answeredAt: now },
})

const needing = (
  listed: QueueSession,
  minutes: number,
  asks: ReadonlyArray<string>,
  owes: boolean,
): QueueSession => ({
  ...listed,
  turnOwed: owes,
  needsYou: { since: minutesAgo(minutes), asks, settles: owes, priority: false },
})

const chat = (id: string, title: string, state: QueueSession['state']): QueueSession => ({
  ...session(id, title, state),
  kind: 'chat',
})

const format = ask('a-format', 'search', 'Which format?', 14)
const limit = ask('a-limit', 'search', 'Which limit?', 13)
const ship = ask('a-ship', 'kiln', 'Ship it?', 12)
const landed = ask('a-landed', 'kiln', 'Part 1 landed', 11, null)
const gone = ask('a-gone', 'ended', 'Keep the cache?', 3)

const search = (...asks: ReadonlyArray<string>) =>
  needing(session('search', 'Conversation search', 'waiting', minutesAgo(14)), 14, asks, true)
const kiln = (...asks: ReadonlyArray<string>) =>
  needing(chat('kiln', 'Kiln release', 'working'), 12, asks, false)
const guard = needing(session('guard', 'Release guard', 'needs_approval', minutesAgo(5)), 5, [], true)
const wave = needing(session('wave', 'Wave four', 'waiting', minutesAgo(2)), 2, [], true)
const settled = (listed: QueueSession): QueueSession => ({ ...listed, turnOwed: false, needsYou: null })

const home = (w: World) => w.home(personal)

const places = (w: World) => w.texts(testId('queue-place'))

const expectPlaces = (w: World, ...titles: ReadonlyArray<string>) =>
  Effect.map(places(w), (shown) => {
    assert.strictEqual(shown.length, titles.length, JSON.stringify(shown))
    titles.forEach((title, index) => assert.include(shown[index], title))
  })

const stop = (label: string) => role('button', label)

const isHere = (w: World, label: string) =>
  Effect.map(w.prop(stop(label), 'accessibilityState'), (state) =>
    assert.include(state, { selected: true }, label),
  )

const answers = (w: World) =>
  Effect.gen(function* () {
    yield* w.press(role('radio', /^Yes/))
    yield* w.replyTo(home(w).request('ask_answer'), { event: 'ask_answer_result' })
  })

const settles = (w: World) =>
  Effect.gen(function* () {
    yield* w.press(role('button', 'Settle'))
    yield* w.replyTo(home(w).request('session_settle'), { event: 'session_settle_result' })
  })

describe('the queue of a home with Queue v2 on', () => {
  it.effect('shows each agent once with its asks, and the other agents under it', () =>
    phone({ pairings: [personal, linux] }, (w) =>
      Effect.gen(function* () {
        yield* w.online(personal, linux)
        yield* home(w).queue([
          wave,
          kiln('a-ship', 'a-landed'),
          search('a-format', 'a-limit'),
          settled(session('done', 'Settled agent', 'waiting', minutesAgo(40))),
          settled(session('later', 'Snoozed agent', 'waiting', minutesAgo(50))),
          session('busy', 'Busy agent', 'working'),
        ])
        const later = ask('a-later', 'later', 'Ask me later?', 50)
        yield* home(w).asks([format, limit, ship, landed, gone, later])
        yield* w.home(linux).sessions([session('box', 'Box agent', 'waiting', minutesAgo(1))])
        yield* w.home(linux).asks([ask('a-box', 'box', 'Box ask?', 1)])

        yield* expectPlaces(w, 'Conversation search', 'Kiln release', 'Keep the cache?', 'Wave four')
        yield* w.expect(Locator.text('no agent · Faster builds')).toExist()
        assert.deepStrictEqual(yield* w.texts(role('header')), [
          'Queue',
          'QUEUE · 4',
          'ASKS · 1',
          'YOUR TURN · 1',
          'WORKING · 1',
          'OTHER AGENTS · 2',
        ])
        yield* w.expect(Locator.text('6 waiting')).toExist()

        yield* w.press(Locator.text('Snoozed agent'))
        yield* w.press(stop('Ask me later?'))
        yield* answers(w)
        yield* isHere(w, 'Which format?')
      }),
    ),
  )

  it.effect('leads from an ask to the next one, to the agent, and through the queue', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.online(personal)
        yield* home(w).welcome(homeAskDismissApi)
        yield* home(w).queue([search('a-format', 'a-limit'), kiln('a-ship', 'a-landed'), guard, wave])
        yield* home(w).asks([format, limit, ship, landed])

        yield* w.press(Locator.text('Conversation search'))
        yield* isHere(w, 'Which format?')
        assert.strictEqual((yield* w.all(testId('track-stop'))).length, 3)
        yield* w.expect(testId('more-waiting')).toHaveText('1 more waiting on this agent')
        yield* w.expect(role('button', 'Settle')).toBeAbsent()
        yield* answers(w)
        yield* isHere(w, 'Which limit?')
        yield* home(w).queue([search('a-limit'), kiln('a-ship', 'a-landed'), guard, wave])
        yield* home(w).asks([closed(format), limit, ship, landed])
        yield* w.expect(testId('more-waiting')).toBeAbsent()
        yield* w.expect(stop('Which format?')).toExist()

        yield* answers(w)
        yield* home(w).queue([search(), kiln('a-ship', 'a-landed'), guard, wave])
        yield* home(w).asks([closed(format), closed(limit), ship, landed])
        yield* isHere(w, 'Terminal')

        yield* settles(w)
        yield* home(w).queue([settled(search()), kiln('a-ship', 'a-landed'), guard, wave])
        yield* isHere(w, 'Ship it?')

        yield* answers(w)
        yield* isHere(w, 'Part 1 landed')
        yield* home(w).queue([settled(search()), kiln('a-landed'), guard, wave])
        yield* home(w).asks([closed(ship), landed])
        yield* w.press(testId('ask-dismiss'))
        yield* home(w).queue([settled(search()), settled(kiln()), guard, wave])
        yield* home(w).asks([closed(ship), closed(landed)])
        yield* w.replyTo(home(w).request('ask_dismiss'), { event: 'ask_dismiss_result' })
        yield* w.expect(Locator.text('Release guard')).toExist()

        yield* w.press(role('button', 'Settle'))
        yield* home(w).queue([settled(search()), settled(kiln()), settled(guard), wave])
        yield* w.replyTo(home(w).request('session_settle'), { event: 'session_settle_result' })
        yield* w.expect(Locator.text('Wave four')).toExist()
        yield* settles(w)
        yield* home(w).queue([settled(search()), settled(kiln()), settled(guard), settled(wave)])
        yield* w.expect(role('header', 'Queue')).toExist()
        yield* expectPlaces(w)
      }),
    ),
  )

  it.effect('settles an agent only without an open ask, and says why it could not', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.online(personal)
        yield* home(w).welcome(homeAskDismissApi)
        yield* home(w).queue([search('a-format')])
        yield* home(w).asks([format])
        yield* w.press(Locator.text('Conversation search'))
        yield* w.press(stop('Terminal'))
        yield* w.press(role('button', 'Settle'))
        yield* isHere(w, 'Which format?')
        assert.deepStrictEqual(w.sent('session_settle'), [])

        yield* answers(w)
        yield* home(w).queue([search()])
        yield* home(w).asks([closed(format)])
        yield* w.press(role('button', 'Settle'))
        assert.deepStrictEqual(
          w.sent('session_settle').map(({ command }) => command),
          [{ cmd: 'session_settle', session_id: 'search' }],
        )
        yield* w.refuse(home(w).request('session_settle'), 'Mac is not connected')
        yield* w.expect(Locator.text('Not settled: Mac is not connected')).toExist()
        yield* isHere(w, 'Terminal')
      }),
    ),
  )
})

const inQueue = (w: World) =>
  Effect.gen(function* () {
    yield* w.online(personal)
    yield* home(w).queue([search('a-format', 'a-limit'), kiln('a-ship'), wave])
    yield* home(w).asks([format, limit, ship])
  })

const choice = (label: string) => role('radio', label)

const isChosen = (w: World, label: string, checked: boolean) =>
  Effect.map(w.prop(choice(label), 'accessibilityState'), (state) =>
    assert.deepStrictEqual(state, { checked }, label),
  )

describe('where the phone goes after an agent is done', () => {
  it.effect('goes back to the queue once the user chose so, and stays with an agent that has more', () =>
    phone({ pairings: [personal], afterSettling: 'queue' }, (w) =>
      Effect.gen(function* () {
        yield* inQueue(w)
        yield* w.press(Locator.text('Conversation search'))
        yield* answers(w)
        yield* isHere(w, 'Which limit?')
        yield* home(w).queue([search('a-limit'), kiln('a-ship'), wave])
        yield* home(w).asks([closed(format), limit, ship])
        yield* w.press(stop('Terminal'))
        yield* w.press(role('button', 'Settle'))
        yield* isHere(w, 'Which limit?')
        yield* answers(w)
        yield* isHere(w, 'Terminal')
        yield* home(w).queue([search(), kiln('a-ship'), wave])
        yield* home(w).asks([closed(format), closed(limit), ship])
        yield* settles(w)
        yield* home(w).queue([settled(search()), kiln('a-ship'), wave])
        yield* expectPlaces(w, 'Kiln release', 'Wave four')

        yield* w.press(Locator.text('Kiln release'))
        yield* answers(w)
        yield* home(w).queue([settled(search()), settled(kiln()), wave])
        yield* home(w).asks([closed(ship)])
        yield* expectPlaces(w, 'Wave four')
      }),
    ),
  )

  it.effect('keeps the choice after the app closes', () =>
    Effect.gen(function* () {
      let kept: World['afterSettling'] extends () => infer Choice ? Choice : never = 'next'
      yield* phone({ pairings: [personal] }, (w) =>
        Effect.gen(function* () {
          yield* w.press(role('tab', 'Pairings'))
          yield* isChosen(w, 'Open the next agent', true)
          yield* isChosen(w, 'Go back to the queue', false)
          yield* w.press(choice('Go back to the queue'))
          yield* isChosen(w, 'Open the next agent', false)
          yield* isChosen(w, 'Go back to the queue', true)
          kept = w.afterSettling()
        }),
      )
      yield* phone({ pairings: [personal], afterSettling: kept }, (w) =>
        Effect.gen(function* () {
          yield* w.press(role('tab', 'Pairings'))
          yield* isChosen(w, 'Go back to the queue', true)
          yield* w.press(choice('Open the next agent'))
          assert.strictEqual(w.afterSettling(), 'next')
        }),
      )
    }),
  )

  it.effect('offers the choice only once a home is paired', () =>
    phone({ pairings: [] }, (w) =>
      Effect.gen(function* () {
        yield* w.press(role('tab', 'Pairings'))
        yield* w.expect(role('button', 'Scan a pairing code')).toExist()
        yield* w.expect(role('header', 'After you settle an agent')).toBeAbsent()
      }),
    ),
  )
})

describe('a page that gives way to the next one', () => {
  const drawn = (w: World, locator: Locator.Locator) => w.play.root.all(locator).length

  it.effect('keeps its sent form until the next question has come', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* inQueue(w)
        yield* layOutViewsAround(w, Locator.text('Conversation search'))
        yield* w.press(Locator.text('Conversation search'))
        yield* w.press(role('radio', /^Yes/))
        yield* home(w).asks([closed(format), limit, ship])
        yield* w.replyTo(home(w).request('ask_answer'), { event: 'ask_answer_result' })
        const pages = () => w.play.root.all(testId('ask-screen')).map((page) => Locator.textOf(page as never))
        assert.match(pages().at(-1) ?? '', /^Which format\?.*Yes.*Sending…/)
        yield* w.endSlides
        assert.match(pages().join(), /^Which limit\?/)
        yield* isHere(w, 'Which limit?')
      }),
    ),
  )

  it.effect('keeps its Settle button and its stops until the next agent has come', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.online(personal)
        yield* home(w).queue([search(), wave])
        yield* home(w).asks([closed(format)])
        yield* layOutViewsAround(w, Locator.text('Conversation search'))
        yield* w.press(Locator.text('Conversation search'))
        yield* w.press(role('button', 'Settle'))
        yield* home(w).queue([settled(search()), wave])
        yield* w.replyTo(home(w).request('session_settle'), { event: 'session_settle_result' })
        assert.strictEqual(drawn(w, role('button', 'Settle')), 2)
        assert.strictEqual(drawn(w, testId('track')), 1)
        yield* w.endSlides
        assert.strictEqual(drawn(w, role('button', 'Settle')), 1)
        yield* w.expect(Locator.text('Wave four')).toExist()
      }),
    ),
  )

  type Place = ReadonlyArray<Readonly<Record<'translateX' | 'translateY' | 'scale', number>>>
  type Moving = {
    readonly props?: { readonly animation?: { readonly transform?: { value: Place; from: Place } } }
  }

  const movesOf = (w: World) =>
    w.play.root
      .all({
        description: 'the pages',
        all: (root) =>
          Locator.elements(root).filter((node) => (node as Moving).props?.animation?.transform !== undefined),
      })
      .slice(-2)
      .map((node) => {
        const { from, value } = (node as Moving).props!.animation!.transform!
        return { from: Object.assign({}, ...from), to: Object.assign({}, ...value) }
      })
  const at = (translateX: number, translateY = 0, scale = 1) => ({ translateX, translateY, scale })

  it.effect('moves sideways between the stops of an agent, and up to show another agent', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* inQueue(w)
        yield* layOutViewsAround(w, Locator.text('Conversation search'))
        yield* w.press(Locator.text('Conversation search'))

        yield* w.pressMidSlide(stop('Which limit?'))
        assert.deepInclude(movesOf(w)[0], { from: at(390), to: at(0) })
        assert.deepInclude(movesOf(w)[1], { to: at(-390) })
        yield* w.endSlides

        yield* w.pressMidSlide(stop('Which format?'))
        assert.deepInclude(movesOf(w)[0], { from: at(-390), to: at(0) })
        assert.deepInclude(movesOf(w)[1], { to: at(390) })
        yield* w.endSlides

        yield* home(w).queue([search(), wave])
        yield* home(w).asks([closed(format), closed(limit)])
        yield* w.press(stop('Terminal'))
        yield* w.press(role('button', 'Settle'))
        yield* home(w).queue([settled(search()), wave])
        yield* w.replyTo(home(w).request('session_settle'), { event: 'session_settle_result' })
        assert.deepInclude(movesOf(w)[0], { from: at(0, 0, 0.96), to: at(0) })
        assert.deepInclude(movesOf(w)[1], { to: at(0, -984) })
      }),
    ),
  )
})
