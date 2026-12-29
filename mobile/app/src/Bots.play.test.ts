import { Locator } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import type { PhoneAsk } from 'attn-phone-core/asks/ask'
import type { ChatView } from 'attn-phone-core/chat/chat'
import type { ChatRow } from 'attn-phone-core/chat/rows'
import type { QueueSession } from 'attn-phone-core/queue'
import { Effect } from 'effect'
import { TestClock } from 'effect/testing'
import { layOutViewsAround, now, personal, phone, role, session, testId, type World } from './world'

const bot = (id: string, name: string, over: Partial<QueueSession> = {}): QueueSession => ({
  ...session(id, name, 'idle'),
  kind: 'chat',
  bot: `b-${id}`,
  description: `What ${name} is for`,
  ...over,
})

const choice: PhoneAsk['parts'][number] = {
  markdown: null,
  amendedAt: null,
  question: {
    key: 'q1',
    kind: 'one',
    prompt: 'From which account?',
    context: null,
    choices: [
      { label: 'Savings', description: null },
      { label: 'Household', description: null },
    ],
    recommended: null,
    default: null,
    when: [],
    number: null,
  },
}

const question = (id: string, sessionId: string, over: Partial<PhoneAsk> = {}): PhoneAsk => ({
  id,
  sessionId,
  subject: 'Pay the rent?',
  parts: [choice],
  createdAt: now,
  seedSlug: null,
  seedTitle: null,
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
  ...over,
})

const spoken = (w: World) =>
  Effect.map(w.all(testId('bot-entry')), (rows) =>
    rows.map(({ props = {} }) => {
      const { text } = props['accessibilityValue'] as { readonly text: string }
      return `${props['accessibilityLabel']}: ${text}`
    }),
  )

const count = (w: World, locator: Locator.Locator) => Effect.map(w.all(locator), (nodes) => nodes.length)

const atHome = <E>(api: number, body: (w: World) => Effect.Effect<void, E, any>) =>
  phone({ pairings: [personal] }, (w) =>
    Effect.gen(function* () {
      yield* w.home(personal).welcome(api)
      yield* body(w)
    }),
  )

describe('the bots in the queue', () => {
  it.effect('stand once each, by name, in their own section, with what goes on and what waits', () =>
    atHome(52, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).sessions([
          bot('mira', 'Mira', { state: 'working', running: 1 }),
          session('fix', 'Fix the total', 'working'),
          bot('iris', 'iris', {
            lastLine: 'The rent is paid.',
            lastLineAt: now - 3 * 3_600_000,
            unread: 2,
          }),
          bot('ada', 'Ada', { running: 3 }),
        ])
        assert.deepStrictEqual(yield* spoken(w), [
          'Open Ada: working in the background',
          'Open iris: 2 unread messages',
          'Open Mira: busy',
        ])
        assert.strictEqual((yield* w.texts(testId('queue-entry'))).length, 1)
        assert.strictEqual(yield* count(w, testId('busy-dots')), 1)
        assert.strictEqual(yield* count(w, testId('running-glow')), 2)
        assert.deepStrictEqual(yield* w.texts(testId('bot-unread')), ['2'])

        const [ada, iris] = yield* w.texts(testId('bot-entry'))
        assert.include(ada, 'What Ada is for')
        assert.include(iris, 'The rent is paid.')
        assert.include(iris, '3h')
      }),
    ),
  )

  it.effect('follow the home without their chat being opened', () =>
    atHome(52, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).sessions([bot('iris', 'Iris', { unread: 1 })])
        assert.deepStrictEqual(yield* spoken(w), ['Open Iris: 1 unread message'])

        yield* w
          .home(personal)
          .sessions([bot('iris', 'Iris', { running: 1, lastLine: 'On it.', lastLineAt: now })])
        assert.deepStrictEqual(yield* spoken(w), ['Open Iris: working in the background'])
        assert.strictEqual(yield* count(w, testId('bot-unread')), 0)
        assert.include((yield* w.texts(testId('bot-entry')))[0], 'On it.')

        yield* w.home(personal).sessions([bot('iris', 'Iris')])
        assert.strictEqual(yield* count(w, testId('running-glow')), 0)
      }),
    ),
  )

  it.effect('show the question mark instead of the number while a worker of the bot asks', () =>
    atHome(52, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).sessions([bot('iris', 'Iris', { unread: 4, running: 1 })])
        yield* w.home(personal).asks([question('a-1', 'a-worker', { bot: 'b-iris' })])
        assert.deepStrictEqual(yield* spoken(w), ['Open Iris: working in the background, a question for you'])
        assert.strictEqual(yield* count(w, testId('bot-question')), 1)
        assert.strictEqual(yield* count(w, testId('bot-unread')), 0)

        yield* w.home(personal).asks([])
        assert.deepStrictEqual(yield* w.texts(testId('bot-unread')), ['4'])
      }),
    ),
  )

  it.effect('stand in their section with an older home, which tells less of them', () =>
    atHome(49, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).sessions([bot('iris', 'Iris', { description: null, state: 'working' })])
        yield* w.home(personal).asks([question('a-1', 'iris')])
        assert.deepStrictEqual(yield* spoken(w), ['Open Iris: busy, a question for you'])
        assert.strictEqual(yield* count(w, testId('running-glow')), 0)
      }),
    ),
  )
})

const asks = (ask: string): ChatRow => ({
  _tag: 'card',
  id: `card-${ask}`,
  entry: 2,
  module: 'bots',
  screen: 'question',
  subject: { ask },
  text: 'Pay the rent?',
})

const chatOf = (rows: ReadonlyArray<ChatRow>, more: Partial<ChatView> = {}): ChatView => ({
  status: { _tag: 'Live' },
  state: { status: 'idle', bot: true },
  rows,
  older: { more: false, reading: false },
  unfolded: new Map(),
  waiting: { calls: [], known: true },
  ...more,
})

const light = testId('card-light')
const goToQuestion = role('button', 'Go to the question')

const inIris = <E>(body: (w: World) => Effect.Effect<void, E, any>) =>
  atHome(52, (w) =>
    Effect.gen(function* () {
      yield* w.home(personal).sessions([bot('iris', 'Iris', { description: 'Keeps the house' })])
      yield* w.press(role('button', 'Open Iris'))
      yield* body(w)
    }),
  )

describe('the chat of a bot', () => {
  it.effect('names the bot and what it is for, without files, a tree or a context meter', () =>
    inIris((w) =>
      Effect.gen(function* () {
        const state = {
          status: 'idle',
          bot: true,
          context: 5_000,
          contextWindow: 200_000,
          branches: 3,
        } as const
        yield* w.showChat(chatOf([], { state }))
        const header = (yield* w.texts(testId('chat-header')))[0]
        assert.include(header, 'Iris')
        assert.include(header, 'Keeps the house')
        for (const gone of [
          role('button', 'Files'),
          testId('chat-tree-button'),
          testId('chat-meter'),
          goToQuestion,
        ])
          assert.strictEqual(yield* count(w, gone), 0)
      }),
    ),
  )

  it.effect('goes to the card of its oldest question and lights it up, however far back it stands', () =>
    inIris((w) =>
      Effect.gen(function* () {
        yield* w
          .home(personal)
          .asks([
            question('a-2', 'other', { bot: 'b-iris', createdAt: now + 1 }),
            question('a-1', 'worker', { bot: 'b-iris' }),
          ])
        yield* w.showChat(chatOf([asks('a-2')], { older: { more: true, reading: false } }))
        yield* w.press(goToQuestion)
        assert.deepStrictEqual(w.chats()[0]!.told, ['readOlder'])
        assert.strictEqual(yield* count(w, light), 0)

        yield* w.showChat(chatOf([asks('a-1'), asks('a-2')]))
        assert.strictEqual(yield* count(w, light), 1)

        yield* w.home(personal).asks([question('a-2', 'other', { bot: 'b-iris' })])
        assert.strictEqual(yield* count(w, goToQuestion), 1)
        yield* w.home(personal).asks([])
        assert.strictEqual(yield* count(w, goToQuestion), 0)
      }),
    ),
  )

  it.effect('takes the answer in the card of the question, and stays in the chat', () =>
    inIris((w) =>
      Effect.gen(function* () {
        const rent = question('a-1', 'worker', {
          bot: 'b-iris',
          seedTitle: 'Sort the bills',
          parts: [choice],
        })
        yield* w.home(personal).asks([rent])
        yield* w.showChat(chatOf([asks('a-1')]))
        const card = (yield* w.texts(testId('chat-question')))[0]
        for (const words of ['Sort the bills', 'Pay the rent?', 'From which account?'])
          assert.include(card, words)

        yield* w.expect(testId('ask-send')).toBeAbsent()
        yield* w.press(role('button', 'Other answer to From which account?'))
        yield* w.expect(testId('ask-send')).toExist()

        yield* w.press(Locator.inside(testId('chat-question'), role('radio', 'Household')))
        const answer = w.sent('ask_answer')[0]?.command
        assert.deepInclude(answer, { ask_id: 'a-1' })
        assert.include(JSON.stringify(answer), 'Household')
        yield* w.replyTo(w.home(personal).request('ask_answer'), { event: 'ask_answer_result' })
        yield* w.home(personal).asks([])
        yield* w.expect(testId('chat-question')).toBeAbsent()
        yield* w.expect(testId('chat-card')).toExist()
        yield* w.expect(testId('chat-header')).toExist()
      }),
    ),
  )

  it.effect('opens at the card from the question in the queue, and from its notification', () =>
    atHome(52, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).sessions([bot('iris', 'Iris')])
        yield* w
          .home(personal)
          .asks([question('a-1', 'worker', { bot: 'b-iris', seedTitle: 'Pay the rent' })])
        assert.include((yield* w.texts(testId('ask-entry')))[0], 'Pay the rent · Iris')
        yield* w.press(testId('ask-entry'))
        yield* w.showChat(chatOf([asks('a-1')]))
        assert.strictEqual(yield* count(w, light), 1)

        yield* w.press(role('button', 'Back'))
        yield* w.tap({
          homeId: personal.homeId,
          profileId: personal.profileId,
          sessionId: '',
          askId: 'a-1',
          call: '',
        })
        yield* w.showChat(chatOf([asks('a-1')]))
        assert.strictEqual(yield* count(w, light), 1)
      }),
    ),
  )

  it.effect('is the only page left over the queue when a notification brought it there', () =>
    atHome(52, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).sessions([bot('iris', 'Iris')])
        yield* layOutViewsAround(w, testId('bot-entry'))
        yield* w.tap({
          homeId: personal.homeId,
          profileId: personal.profileId,
          sessionId: '',
          askId: 'a-1',
          call: '',
        })
        yield* w.home(personal).asks([question('a-1', 'worker', { bot: 'b-iris' })])
        assert.deepStrictEqual(w.play.root.all(role('header', 'Pay the rent?')), [])
      }),
    ),
  )

  it.effect('is left by one press on Back, also when the home tells news while it slides in', () =>
    atHome(52, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).sessions([bot('iris', 'Iris')])
        yield* layOutViewsAround(w, testId('bot-entry'))
        yield* w.tap({
          homeId: personal.homeId,
          profileId: personal.profileId,
          sessionId: '',
          askId: 'a-1',
          call: '',
        })
        yield* w.endSlides
        yield* w.home(personal).asks([question('a-1', 'worker', { bot: 'b-iris' })])
        yield* w.pressMidSlide(role('button', 'Back'))
        yield* w.home(personal).sessions([bot('iris', 'Iris', { unread: 1 })])
        yield* w.endSlides
        assert.strictEqual(yield* w.screenHeader(), 'Queue')
      }),
    ),
  )

  it.effect('opens at the card from a notification that came before the home had answered', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.tap({
          homeId: personal.homeId,
          profileId: personal.profileId,
          sessionId: '',
          askId: 'a-1',
          call: '',
        })
        yield* w.home(personal).welcome(52)
        yield* w.home(personal).sessions([bot('iris', 'Iris')])
        yield* w.home(personal).asks([question('a-1', 'worker', { bot: 'b-iris' })])
        yield* w.showChat(chatOf([asks('a-1')]))
        assert.strictEqual(yield* count(w, light), 1)
        yield* w.press(role('button', 'Back'))
        assert.strictEqual(yield* w.screenHeader(), 'Queue')
      }),
    ),
  )

  it.effect(
    'shows large dots below its words until it is done with the user’s message, in place of the time it works',
    () =>
      inIris((w) =>
        Effect.gen(function* () {
          const state = { status: 'working', since: now, bot: true } as const
          const asked: ChatRow = { _tag: 'user', id: 'u', entry: 1, at: now, text: 'Is the rent paid?' }
          yield* w.showChat(chatOf([asked], { state }))
          yield* w.expect(testId('chat-reply-comes')).toExist()
          yield* w.expect(testId('chat-working')).toBeAbsent()
          yield* w.showChat(
            chatOf([asked, { _tag: 'assistant', id: 'a', text: 'Yes', streaming: true }], { state }),
          )
          yield* w.expect(testId('chat-reply-comes')).toExist()
          yield* w.expect(Locator.text('Yes')).toExist()

          const said = [
            asked,
            { _tag: 'assistant', id: 'a', text: 'Yes' },
            { _tag: 'turn', id: 't', entry: 2, at: now },
          ] as const
          yield* w.showChat(chatOf(said, { state: { status: 'idle', bot: true } }))
          yield* w.expect(testId('chat-reply-comes')).toBeAbsent()

          yield* w.showChat(chatOf(said, { state }))
          yield* w.expect(testId('chat-reply-comes')).toBeAbsent()
        }),
      ),
  )

  it.effect('has no card for what the bot only tells, which opens on a page of its own', () =>
    inIris((w) =>
      Effect.gen(function* () {
        yield* w.press(role('button', 'Back'))
        yield* w.home(personal).asks([
          question('a-1', 'iris', {
            bot: 'b-iris',
            subject: 'The bins are out',
            parts: [{ markdown: 'Both of them.', amendedAt: null, question: null }],
          }),
        ])
        assert.deepStrictEqual(yield* spoken(w), ['Open Iris: idle'])
        yield* w.press(testId('ask-entry'))
        yield* w.expect(testId('ask-screen')).toExist()
      }),
    ),
  )

  it.effect('stands beside the queue on an iPad, where a press on a question lights up its card', () =>
    atHome(52, (w) =>
      Effect.gen(function* () {
        yield* w.window(1210)
        yield* w.home(personal).sessions([bot('iris', 'Iris')])
        yield* w
          .home(personal)
          .asks([
            question('a-1', 'worker', { bot: 'b-iris', subject: 'Pay the rent?' }),
            question('a-2', 'worker', { bot: 'b-iris', subject: 'Call the plumber?' }),
          ])
        const chat = chatOf([asks('a-1'), asks('a-2')])
        yield* w.press(role('button', 'Open Iris'))
        yield* w.showChat(chat)
        assert.strictEqual(yield* count(w, light), 0)
        for (const subject of ['Pay the rent?', 'Call the plumber?']) {
          yield* w.press(Locator.inside(testId('ask-entry'), Locator.text(subject)))
          yield* w.showChat(chat)
          assert.strictEqual(yield* count(w, light), 1, subject)
          yield* TestClock.adjust('5 seconds')
          assert.strictEqual(yield* count(w, light), 0)
        }
      }),
    ),
  )
})
