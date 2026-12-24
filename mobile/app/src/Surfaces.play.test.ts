import { Locator, type TestHost } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import type { PhoneAsk } from 'attn-phone-core/asks/ask'
import type { ChatView } from 'attn-phone-core/chat/chat'
import { HomeGatewayFileKind } from 'attn-phone-core/homeGateway/generated'
import { homeSurfacesApi } from 'attn-phone-core/link'
import { Effect } from 'effect'
import { minutesAgo, now, nth, personal, phone, role, session, testId, textbox, type World } from './world'

const surfaceId = 'sf-7k3f9m'

const ask = (markdown: string): PhoneAsk => ({
  id: 'a-release',
  sessionId: 's1',
  subject: 'Ship 0.19 today?',
  parts: [
    { markdown, question: null, amendedAt: null },
    { markdown: 'Then decide.', question: null, amendedAt: null },
    {
      markdown: null,
      amendedAt: null,
      question: {
        key: 'q1',
        kind: 'one',
        prompt: 'Ship it?',
        context: null,
        choices: [
          { label: 'Ship today', description: null },
          { label: 'Wait', description: null },
        ],
        recommended: null,
        default: null,
        when: [],
        number: null,
      },
    },
  ],
  createdAt: now - 60_000,
  seedSlug: null,
  seedTitle: null,
  crewMember: null,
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

const linking = ask(`Go through [the checks](attn://surface/${surfaceId}#first).`)

type Sent = Readonly<Record<string, unknown>>
const node = (k: string, parent: string, at: string, p: Sent = {}): Sent => ({ k, p, parent, at })

const checks = {
  review: node('steps', '', 'a', { actions: { submit: 'done' } }),
  smoke: node('col', 'review', 'a', { head: 'Smoke test' }),
  verdict: node('choice', 'smoke', 'a', { options: ['Passed', 'Failed'] }),
  notes: node('field', 'smoke', 'b', { label: 'Notes' }),
  migration: node('col', 'review', 'b', { head: 'Migration' }),
}

const board = {
  todo: node('col', '', 'a', { head: 'Todo', drop: 'move' }),
  done: node('col', '', 'b', { head: 'Done', drop: 'move' }),
  one: node('card', 'todo', 'a', { drag: true }),
  oneText: node('md', 'one', 'a', { text: 'Changelog' }),
  two: node('card', 'done', 'a', { drag: true }),
  twoText: node('md', 'two', 'a', { text: 'Tern' }),
}

const onAsk = <E>(
  body: (w: World) => Effect.Effect<void, E, TestHost.TestHost>,
  { shown = linking, api = homeSurfacesApi }: { readonly shown?: PhoneAsk; readonly api?: number } = {},
) =>
  phone({ pairings: [personal] }, (w) =>
    Effect.gen(function* () {
      yield* w.home(personal).welcome(api)
      yield* w.online(personal)
      yield* w.home(personal).asks([shown])
      yield* w.press(nth(testId('ask-entry'), 0))
      yield* body(w)
    }),
  )

const shows = (w: World, nodes: Readonly<Record<string, Sent>>, title = 'Release checks') =>
  w.home(personal).surfaceChanged(surfaceId, { status: 'open', title, nodes })

const button = (label: string) => role('button', label)
const sees = (w: World, text: string) => w.expect(Locator.text(text)).toExist()
const lacks = (w: World, text: string) => w.expect(Locator.text(text)).toBeAbsent()
const inSurface = (locator: Locator.Locator) => Locator.inside(testId('surface'), locator)
const off = (w: World, locator: Locator.Locator) =>
  Effect.map(
    w.prop(locator, 'accessibilityState'),
    (state) => (state as { readonly disabled?: boolean } | undefined)?.disabled === true,
  )

const ran = (w: World) =>
  w.sent('surface_action').map(({ command: { surface, node_id, action, args } }) => ({
    surface,
    node_id,
    action,
    args,
  }))
const settle = (w: World, result: Sent) =>
  w.replyTo(w.home(personal).request('surface_action'), { event: 'surface_action_result', ...result })

describe('a surface an ask links', () => {
  it.effect('stands below the text that links it, and is filled in, sent and closed with the ask', () =>
    onAsk((w) =>
      Effect.gen(function* () {
        yield* sees(w, 'Loading')
        yield* shows(w, checks)
        const texts = yield* w.texts(testId('ask-screen'))
        const order = ['Go through the checks', 'Release checks', '1 of 2', 'Then decide.', 'Ship it?'].map(
          (text) => texts[0]!.indexOf(text),
        )
        assert.notInclude(order, -1)
        assert.deepStrictEqual(
          order,
          order.slice().sort((a, b) => a - b),
        )

        yield* w.press(role('radio', 'Passed'))
        yield* w.type(textbox('Notes'), 'all green')
        yield* w.press(button('Keep & next'))
        yield* sees(w, '2 of 2')
        yield* w.press(button('Skip'))
        yield* sees(w, '1. Smoke test')
        yield* w.press(button('Send answers'))
        assert.deepStrictEqual(ran(w), [
          {
            surface: surfaceId,
            node_id: 'review',
            action: 'done',
            args: {
              items: {
                smoke: { verdict: 'kept', values: { verdict: 'Passed', notes: 'all green' } },
                migration: { verdict: 'skipped', values: {} },
              },
              values: { verdict: 'Passed', notes: 'all green' },
            },
          },
        ])
        assert.isTrue(yield* off(w, button('Sending…')))
        yield* settle(w, { outcome: 'ok' })
        yield* sees(w, 'Sent.')
        assert.deepStrictEqual(w.sent('ask_answer'), [])

        yield* w.press(button('‹ Queue'))
        assert.deepStrictEqual(w.surfaceWatches(), [`open ${surfaceId}`, `close ${surfaceId}`])
      }),
    ),
  )

  it.effect(
    'keeps what the person typed over a refusal, a lost answer, a new tree and a send that worked',
    () =>
      onAsk((w) =>
        Effect.gen(function* () {
          const form = {
            f: node('form', '', 'a', { submit: 'Ship' }),
            tag: node('field', 'f', 'a', { label: 'Tag' }),
            why: node('field', 'f', 'b', { label: 'Why' }),
          }
          const typed = (label: string) => w.prop(textbox(label), 'value')
          yield* shows(w, form)
          yield* w.type(textbox('Tag'), 'v2')
          yield* w.type(textbox('Why'), 'ready')
          yield* w.press(button('Ship'))
          yield* settle(w, { outcome: 'refused', reason: 'v2 is taken' })
          yield* sees(w, 'v2 is taken')
          assert.strictEqual(yield* typed('Tag'), 'v2')

          yield* w.press(button('Ship'))
          yield* w.refuse(w.home(personal).request('surface_action'), 'the connection dropped')
          yield* sees(w, 'No answer came back, so this may not have arrived.')

          const { why: _, ...without } = form
          yield* shows(w, { ...without, note: node('text', '', 'b', { text: 'One less' }) })
          assert.strictEqual(yield* typed('Tag'), 'v2')
          yield* shows(w, form)
          assert.strictEqual((yield* typed('Why')) ?? '', '')

          yield* w.type(textbox('Why'), 'ready')
          yield* w.press(button('Ship'))
          yield* settle(w, { outcome: 'ok' })
          yield* w.press(button('Ship'))
          const [last] = ran(w).slice(-1)
          assert.deepStrictEqual(last?.args, { values: { tag: 'v2', why: 'ready' } })
        }),
      ),
  )

  it.effect('says which answers are not sent beside the Send of the ask, until they are', () =>
    onAsk((w) =>
      Effect.gen(function* () {
        const unsent = 'The answers in Release checks are not sent yet.'
        yield* shows(w, {
          ...checks,
          loud: node('check', '', 'b', { label: 'Loud' }),
          search: node('field', '', 'c', { label: 'Search' }),
        })
        yield* w.press(role('checkbox', 'Loud'))
        yield* w.type(textbox('Search'), 'ios')
        yield* w.press(button('Item 2'))
        yield* w.press(button('Item 1'))
        yield* lacks(w, unsent)

        yield* w.press(role('radio', 'Passed'))
        yield* sees(w, unsent)
        yield* w.press(role('radio', 'Ship today'))
        assert.deepStrictEqual(w.sent('ask_answer'), [])
        assert.isFalse(yield* off(w, testId('ask-send')))

        yield* w.press(button('Keep & next'))
        yield* w.press(button('Skip'))
        yield* w.press(button('Send answers'))
        yield* settle(w, { outcome: 'refused', reason: 'Not now' })
        yield* sees(w, unsent)
        yield* w.press(button('Send answers'))
        yield* settle(w, { outcome: 'ok' })
        yield* lacks(w, unsent)

        yield* w.press(role('radio', 'Wait'))
        assert.strictEqual(w.sent('ask_answer').length, 1)
      }),
    ),
  )

  it.effect('shows the last tree with its buttons off while the home is not connected', () =>
    onAsk((w) =>
      Effect.gen(function* () {
        yield* shows(w, { go: node('button', '', 'a', { label: 'Deploy', actions: { press: 'go' } }) })
        assert.isFalse(yield* off(w, inSurface(button('Deploy'))))
        yield* w.home(personal).offline()
        assert.isTrue(yield* off(w, inSurface(button('Deploy'))))
      }),
    ),
  )

  const told = [
    ['closed', 'This surface has closed.'],
    ['too large', 'This surface is too large for the phone. Open it on your computer.'],
    ['off', 'This surface opens in attn on your computer.'],
  ] as const
  it.effect.each(told)('says so when the surface is %s, and leaves the ask readable', ([status, says]) =>
    onAsk((w) =>
      Effect.gen(function* () {
        yield* shows(w, checks)
        yield* w.home(personal).surfaceChanged(surfaceId, { status })
        yield* sees(w, says)
        yield* lacks(w, '1 of 2')
        yield* sees(w, 'Then decide.')
      }),
    ),
  )

  it.effect('says to open it on the computer when the home is too old', () =>
    onAsk((w) => sees(w, 'This surface opens in attn on your computer.'), { api: homeSurfacesApi - 1 }),
  )

  it.effect('says which part to open on the computer, and draws the rest', () =>
    onAsk((w) =>
      Effect.gen(function* () {
        yield* shows(w, {
          new: node('gauge', '', 'a'),
          said: node('text', '', 'b', { text: 'The rest' }),
        })
        yield* sees(w, 'Open this part on your computer.')
        yield* sees(w, 'The rest')
      }),
    ),
  )

  it.effect('draws a long table and a long list a part at a time, and the rest when asked', () =>
    onAsk((w) =>
      Effect.gen(function* () {
        yield* shows(w, {
          runs: node('table', '', 'a', {
            head: ['Run'],
            rows: Array.from({ length: 300 }, (_, row) => [`run ${row}`]),
          }),
        })
        yield* sees(w, 'run 24')
        yield* lacks(w, 'run 25')
        yield* w.press(button('Show more (275 left)'))
        yield* sees(w, 'run 99')
        yield* w.press(button('Show more (200 left)'))
        yield* sees(w, 'run 299')

        const lines = Array.from({ length: 30 }, (_, line) => [
          `l${line}`,
          node('text', 'log', String(line).padStart(2, '0'), { text: `line ${line}.` }),
        ])
        yield* shows(w, { log: node('col', '', 'a', { list: true }), ...Object.fromEntries(lines) })
        yield* lacks(w, 'line 25.')
        yield* w.press(button('Show more (5 left)'))
        yield* sees(w, 'line 29.')
      }),
    ),
  )

  it.effect('opens the file of a node and shows its pictures, as files that the surface shows', () =>
    onAsk((w) =>
      Effect.gen(function* () {
        yield* shows(w, {
          picture: node('media', '', 'a', { src: '/shots/a.png', alt: 'The board' }),
          report: node('card', '', 'b', { file: '/reports/a.pdf' }),
          text: node('text', 'report', 'a', { text: 'Report' }),
        })
        yield* w.tellFile({
          _tag: 'Saved',
          file: {
            name: 'a.png',
            kind: HomeGatewayFileKind.Picture,
            mediaType: 'image/png',
            bytes: 3,
            copyMadeAt: null,
            path: 'a.png',
            uri: 'file:///a.png',
            keptUntil: now + 1000,
          },
        })
        yield* w.expect(testId('surface-picture')).toExist()
        yield* w.press(testId('surface/report'))
        assert.deepStrictEqual(
          w.openedLinks().map(({ link }) => link),
          [
            { target: '/shots/a.png', shownBy: { surface_id: surfaceId } },
            { target: '/reports/a.pdf', shownBy: { surface_id: surfaceId } },
          ],
        )
      }),
    ),
  )
})

describe('dragging a node of a surface', () => {
  const finger = (x: number, y: number) => ({ x0: 20, y0: 130, moveX: x, moveY: y })
  const carry = (w: World, y: number) =>
    Effect.gen(function* () {
      yield* w.fire(testId('surface/one'), 'longPress', {})
      yield* w.fire(testId('surface'), 'panStart', finger(20, 130))
      yield* w.fire(testId('surface'), 'pan', finger(20, y))
    })
  const onBoard = (body: (w: World) => Effect.Effect<void, any, TestHost.TestHost>) =>
    onAsk((w) =>
      Effect.gen(function* () {
        yield* w.stands('surface/todo', { x: 0, y: 100, width: 300, height: 100 })
        yield* w.stands('surface/one', { x: 10, y: 120, width: 280, height: 60 })
        yield* w.stands('surface/done', { x: 0, y: 300, width: 300, height: 100 })
        yield* w.stands('surface/two', { x: 10, y: 320, width: 280, height: 60 })
        yield* shows(w, board)
        yield* body(w)
      }),
    )
  const order = (w: World) =>
    Effect.map(w.texts(testId('surface')), ([text]) =>
      ['Todo', 'Done', 'Changelog', 'Tern'].sort((a, b) => text!.indexOf(a) - text!.indexOf(b)),
    )

  it.effect('sends the node and what it landed before, and shows it there until the answer', () =>
    onBoard((w) =>
      Effect.gen(function* () {
        yield* carry(w, 330)
        yield* w.expect(testId('surface-lifted')).toExist()
        yield* w.fire(testId('surface'), 'panEnd', finger(20, 330))
        assert.deepStrictEqual(ran(w), [
          { surface: surfaceId, node_id: 'done', action: 'move', args: { dragged: 'one', before: 'two' } },
        ])
        assert.deepStrictEqual(yield* order(w), ['Todo', 'Done', 'Changelog', 'Tern'])

        yield* settle(w, { outcome: 'refused', reason: 'Done is frozen' })
        assert.deepStrictEqual(yield* order(w), ['Todo', 'Changelog', 'Done', 'Tern'])
        yield* sees(w, 'Done is frozen')
      }),
    ),
  )

  it.effect('leaves a long press on the text of a card to the card', () =>
    onAsk((w) =>
      Effect.gen(function* () {
        yield* shows(w, {
          card: node('card', '', 'a', { drag: true }),
          row: node('row', 'card', 'a'),
          name: node('text', 'row', 'a', { text: 'Changelog' }),
          below: node('text', '', 'b', { text: 'Two left' }),
        })
        assert.isFalse(yield* w.prop(Locator.text('Changelog'), 'selectable'))
        assert.isTrue(yield* w.prop(Locator.text('Two left'), 'selectable'))
      }),
    ),
  )

  it.effect('sends nothing for a drop outside a node that takes one', () =>
    onBoard((w) =>
      Effect.gen(function* () {
        yield* carry(w, 600)
        yield* w.fire(testId('surface'), 'panEnd', finger(20, 600))
        assert.deepStrictEqual(ran(w), [])
        yield* w.expect(testId('surface-lifted')).toBeAbsent()
      }),
    ),
  )
})

describe('a surface linked elsewhere', () => {
  const said: ChatView = {
    status: { _tag: 'Live' },
    state: { status: 'idle' },
    rows: [
      {
        _tag: 'assistant',
        id: 'a',
        text: `One needs you: [the photo](attn://surface/${surfaceId}).`,
      },
      { _tag: 'turn', id: 't', entry: 1, at: minutesAgo(5), ms: 1000 },
    ],
    older: { more: false, reading: false },
    unfolded: new Map(),
    waiting: { calls: [], known: true },
  }

  it.effect('stands in the chat below the message, and its link opens it on its own page', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).welcome(homeSurfacesApi)
        yield* w.home(personal).sessions([
          {
            ...session('s-1', 'Fact sheets', 'waiting', minutesAgo(4)),
            kind: 'chat',
            agent: 'claude',
            agentName: 'Claude Code',
          },
        ])
        yield* w.press(Locator.text('Fact sheets'))
        yield* w.showChat(said)
        yield* w.fire(testId('chat-feed'), 'layout', { layout: { x: 0, y: 0, width: 390, height: 2000 } })
        yield* w.fire(testId('chat-feed'), 'contentSizeChange', { width: 390, height: 2000 })
        const photo = {
          buy: node('button', '', 'a', { label: 'Buy it', actions: { press: 'buy' } }),
          tag: node('field', '', 'b', { label: 'Tag' }),
        }
        yield* shows(w, photo, 'Photo')
        yield* w.type(textbox('Tag'), 'alps')
        yield* w.press(button('Buy it'))
        assert.deepStrictEqual(ran(w), [{ surface: surfaceId, node_id: 'buy', action: 'buy', args: {} }])

        yield* w.press(role('link', 'the photo'))
        yield* shows(w, photo, 'Photo')
        assert.strictEqual(yield* w.prop(textbox('Tag'), 'value'), 'alps')
      }),
    ),
  )
})
