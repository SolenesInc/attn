import { Locator, type TestHost } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import type { PhoneAsk } from 'attn-phone-core/asks/ask'
import type { ChatView } from 'attn-phone-core/chat/chat'
import { HomeGatewayFileKind } from 'attn-phone-core/homeGateway/generated'
import { homeSurfacesApi } from 'attn-phone-core/link'
import { Effect } from 'effect'
import {
  minutesAgo,
  now,
  nth,
  personal,
  phone,
  role,
  seed,
  session,
  testId,
  textbox,
  type World,
} from './world'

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

  it.effect('says under a field why its text was not sent, and sends it as its type once it fits', () =>
    onAsk((w) =>
      Effect.gen(function* () {
        const shown = (label: string) => w.prop(textbox(label), 'value')
        yield* shows(w, {
          f: node('form', '', 'a', { submit: 'Save' }),
          name: node('field', 'f', 'a', { label: 'Name', required: true, hint: 'Shown in the list' }),
          cap: node('field', 'f', 'b', { label: 'Cap', type: 'integer', min: 1, max: 9 }),
          ratio: node('field', 'f', 'c', { label: 'Ratio', type: 'number' }),
          alone: node('field', '', 'b', { label: 'Memory', type: 'size', actions: { submit: 'limit' } }),
        })
        yield* sees(w, 'Shown in the list')
        yield* w.type(textbox('Cap'), '12')
        yield* w.type(textbox('Ratio'), 'half')
        yield* w.press(button('Save'))
        for (const why of ['Enter a value', 'Must be between 1 and 9', 'Enter a number']) yield* sees(w, why)
        assert.deepStrictEqual(ran(w), [])
        assert.deepStrictEqual(w.focused(), ['Name'])
        assert.strictEqual(yield* shown('Cap'), '12')
        yield* w.type(textbox('Cap'), '7')
        yield* lacks(w, 'Must be between 1 and 9')
        yield* sees(w, 'Enter a value')
        yield* w.type(textbox('Name'), 'Ada')
        yield* w.type(textbox('Ratio'), '')
        yield* w.press(button('Save'))
        assert.deepStrictEqual(ran(w)[0]?.args, { values: { name: 'Ada', cap: 7, ratio: '' } })
        yield* settle(w, { outcome: 'ok' })

        yield* w.type(textbox('Memory'), '60')
        yield* w.fire(textbox('Memory'), 'submit', {})
        yield* sees(w, 'Enter a size, such as 60GB')
        yield* w.type(textbox('Memory'), '60 GB')
        yield* w.fire(textbox('Memory'), 'submit', {})
        assert.deepStrictEqual(ran(w)[1]?.args, { text: '60 GB', value: 60_000_000_000 })
      }),
    ),
  )

  it.effect('lets a tall field take lines of text, and sends them with its own button', () =>
    onAsk((w) =>
      Effect.gen(function* () {
        yield* shows(w, {
          note: node('field', '', 'a', { label: 'Summary', lines: 3, actions: { submit: 'note' } }),
        })
        assert.strictEqual(yield* w.prop(textbox('Summary'), 'multiline'), true)
        yield* w.type(textbox('Summary'), 'one\ntwo')
        yield* w.press(inSurface(button('Send')))
        assert.deepStrictEqual(ran(w)[0]?.args, { text: 'one\ntwo' })
      }),
    ),
  )

  it.effect('steps go back to the item whose field does not fit, and give that field the keyboard', () =>
    onAsk((w) =>
      Effect.gen(function* () {
        yield* shows(w, {
          s: node('steps', '', 'a'),
          one: node('col', 's', 'a', { head: 'First' }),
          age: node('field', 'one', 'a', { label: 'Age', type: 'integer', required: true }),
          two: node('col', 's', 'b', { head: 'Second' }),
        })
        yield* w.press(button('Keep & next'))
        yield* w.press(button('Review & send'))
        yield* w.press(button('Send answers'))
        yield* sees(w, '1 of 2')
        yield* sees(w, 'Enter a whole number')
        assert.deepStrictEqual(w.focused(), ['Age'])
        assert.deepStrictEqual(ran(w), [])
      }),
    ),
  )

  it.effect('keeps the step the person sees when the program adds one before it', () =>
    onAsk((w) =>
      Effect.gen(function* () {
        yield* shows(w, checks)
        yield* sees(w, '1 of 2')
        const lint = { lint: node('col', 'review', 'V', { head: 'Lint' }) }
        yield* shows(w, { ...checks, ...lint })
        yield* sees(w, '2 of 3')
        yield* w.press(button('Keep & next'))
        yield* sees(w, '3 of 3')
        const docs = { docs: node('col', 'review', 'W', { head: 'Docs' }) }
        yield* shows(w, { ...checks, ...lint, ...docs })
        yield* sees(w, '4 of 4')
        yield* w.press(button('Skip'))
        yield* w.press(button('Send answers'))
        const [last] = ran(w).slice(-1)
        assert.deepStrictEqual(
          Object.entries(
            (last!.args as { readonly items: Record<string, { readonly verdict: string }> }).items,
          )
            .map(([id, { verdict }]) => `${id} ${verdict}`)
            .sort(),
          ['docs unseen', 'lint unseen', 'migration skipped', 'smoke kept'],
        )
      }),
    ),
  )

  it.effect.each(['form', 'steps'])(
    'puts back a pick the program does not take, and leaves it out of what the %s sends',
    (around) =>
      onAsk((w) =>
        Effect.gen(function* () {
          yield* shows(w, {
            f: node(around, '', 'a', { submit: 'Read' }),
            item: node('col', 'f', 'a'),
            ink: node('choice', 'item', 'a', {
              options: ['Teal', 'Ochre'],
              value: 'Teal',
              actions: { change: 'pick' },
            }),
            tags: node('choice', 'item', 'b', {
              options: ['core', 'apps'],
              multiple: true,
              actions: { change: 'tag' },
            }),
            draft: node('choice', 'item', 'c', { options: ['Gray', 'Green'], value: 'Gray' }),
          })
          const picked = (locator: Locator.Locator) =>
            Effect.map(
              w.prop(locator, 'accessibilityState'),
              (state) => (state as { readonly checked?: boolean }).checked,
            )
          const submitted = Effect.gen(function* () {
            if (around === 'steps') yield* w.press(button('Review & send'))
            yield* w.press(button('Read'))
            const [last] = ran(w).slice(-1)
            yield* settle(w, { outcome: 'ok' })
            if (around === 'steps') yield* w.press(button('Answer again'))
            return (last!.args as { readonly values: unknown }).values
          })
          const refused = { outcome: 'refused', reason: 'Ink unavailable' }
          const unknown = { outcome: 'unknown', reason: 'Ink unavailable' }

          for (const failed of [refused, unknown]) {
            yield* w.press(role('radio', 'Ochre'))
            assert.isTrue(yield* picked(role('radio', 'Ochre')))
            yield* w.press(role('radio', 'Green'))
            yield* settle(w, failed)
            yield* sees(w, 'Ink unavailable')
            assert.isTrue(yield* picked(role('radio', 'Teal')))
            assert.isFalse(yield* picked(role('radio', 'Ochre')))
            assert.deepStrictEqual(yield* submitted, { ink: 'Teal', tags: [], draft: 'Green' })
          }

          yield* w.press(role('checkbox', 'core'))
          yield* settle(w, { outcome: 'ok' })
          for (const [option, failed] of [
            ['apps', refused],
            ['core', unknown],
          ] as const) {
            yield* w.press(role('checkbox', option))
            yield* settle(w, failed)
            assert.isTrue(yield* picked(role('checkbox', 'core')))
            assert.isFalse(yield* picked(role('checkbox', 'apps')))
          }
          yield* w.press(role('radio', 'Ochre'))
          yield* settle(w, { outcome: 'ok' })
          yield* w.press(role('radio', 'Teal'))
          yield* settle(w, refused)
          assert.deepStrictEqual(yield* submitted, { ink: 'Ochre', tags: ['core'], draft: 'Green' })
        }),
      ),
  )

  it.effect('empties a field on ok only of the text it sent, and only in the node that sent it', () =>
    onAsk((w) =>
      Effect.gen(function* () {
        const f = node('form', '', 'a', { submit: 'Read' })
        const entry = node('field', 'f', 'a', { label: 'Entry', clears: true, actions: { submit: 'send' } })
        const held = () => w.prop(textbox('Entry'), 'value')
        const send = (text: string) =>
          Effect.andThen(w.type(textbox('Entry'), text), w.fire(textbox('Entry'), 'submit', {}))
        yield* shows(w, { f, entry })
        yield* send('First')
        yield* w.type(textbox('Entry'), 'Second')
        yield* settle(w, { outcome: 'ok' })
        assert.strictEqual(yield* held(), 'Second')
        yield* w.press(button('Read'))
        const [read] = ran(w).slice(-1)
        assert.deepStrictEqual(read?.args, { values: { entry: 'Second' } })
        yield* settle(w, { outcome: 'ok' })

        yield* send('Third')
        yield* settle(w, { outcome: 'refused', reason: 'Not now' })
        assert.strictEqual(yield* held(), 'Third')
        yield* send('Third')
        yield* settle(w, { outcome: 'ok' })
        assert.strictEqual(yield* held(), '')

        yield* send('Same')
        const before = w.home(personal).request('surface_action')
        yield* shows(w, { f })
        yield* shows(w, { f, entry })
        yield* send('Same')
        yield* w.replyTo(before, { event: 'surface_action_result', outcome: 'ok' })
        assert.strictEqual(yield* held(), 'Same')
        yield* settle(w, { outcome: 'ok' })
        assert.strictEqual(yield* held(), '')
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

  const withGarden = (w: World) =>
    w.home(personal).garden([seed('s-4n8r2k', 'Fix the rounding'), seed('s-7k3f9m', 'Ship it')])
  const copyId = (id: string) => role('link', `Copy ${id}`)
  const takesCopy = (w: World, text: string) =>
    Effect.gen(function* () {
      const copy = w.take('copy')
      assert.strictEqual(copy.text, text)
      yield* w.answer(copy, undefined)
    })
  const at = { x: 120, y: 300 }

  it.effect('copies an id in its labels on a tap, offers that on a hold, and leaves a link to open', () =>
    onAsk((w) =>
      Effect.gen(function* () {
        yield* withGarden(w)
        const labels = {
          said: node('text', '', 'a', { text: 'Now s-4n8r2k' }),
          badge: node('badge', '', 'a', { text: 's-4n8r2k' }),
          facts: node('facts', '', 'a', { rows: [['Seed', 's-4n8r2k']] }),
          items: node('items', '', 'a', { label: 'Seeds', rows: [['s-4n8r2k', 'Ready to ship']] }),
          table: node('table', '', 'a', { head: ['Seed'], rows: [['s-4n8r2k']] }),
          media: node('media', '', 'a', { src: '/tmp/a.png', caption: 'From s-4n8r2k' }),
        }
        for (const [id, label] of Object.entries(labels)) {
          yield* shows(w, { [id]: label })
          yield* w.press(inSurface(copyId('s-4n8r2k')))
          yield* takesCopy(w, 's-4n8r2k')
          yield* w.expect(testId('copy-feedback')).toHaveText('Seed id copied')
        }
        yield* w.fire(copyId('s-4n8r2k'), 'longPress', at)
        yield* w.press(role('menuitem', 'Copy ID'))
        yield* takesCopy(w, 's-4n8r2k')

        yield* shows(w, {
          md: node('md', '', 'a', { text: 'See [the total](attn://seed/s-4n8r2k)' }),
          typed: node('field', '', 'b', { label: 'Tag', value: 's-7k3f9m' }),
        })
        yield* w.expect(copyId('s-7k3f9m')).toBeAbsent()
        yield* w.press(role('link', 'the total'))
        assert.strictEqual(w.home(personal).request('seed_get').command['seed_id'], 's-4n8r2k')
        assert.deepStrictEqual(ran(w), [])
      }),
    ),
  )

  it.effect('presses a control on a tap on the id it says, and offers the id on a hold', () =>
    onAsk((w) =>
      Effect.gen(function* () {
        yield* withGarden(w)
        yield* shows(w, {
          go: node('button', '', 'a', { label: 'Close s-4n8r2k', actions: { press: 'close' } }),
          card: node('card', '', 'b', { actions: { press: 'open' } }),
          said: node('text', 'card', 'a', { text: 'Then s-7k3f9m' }),
          inner: node('button', 'card', 'b', { label: 'Skip s-4n8r2k', actions: { press: 'skip' } }),
        })
        const card = Locator.inside(testId('surface/card'), nth(role('button'), 0))
        for (const [control, id] of [
          [button('Close s-4n8r2k'), 's-4n8r2k'],
          [card, 's-7k3f9m'],
        ] as const) {
          yield* w.fire(control, 'longPress', at)
          yield* w.press(role('menuitem', 'Copy ID'))
          yield* takesCopy(w, id)
        }
        yield* w.fire(button('Close s-4n8r2k'), 'accessibilityAction', { actionName: 's-4n8r2k' })
        yield* takesCopy(w, 's-4n8r2k')
        yield* w.expect(copyId('s-7k3f9m')).toBeAbsent()
        assert.deepStrictEqual(ran(w), [])

        yield* w.press(button('Close s-4n8r2k'))
        yield* w.press(card)
        assert.deepStrictEqual(
          ran(w).map(({ action }) => action),
          ['close', 'open'],
        )
      }),
    ),
  )

  it.effect('lifts a card by an id in it, and copies the id on a tap', () =>
    onAsk((w) =>
      Effect.gen(function* () {
        yield* withGarden(w)
        yield* shows(w, { ...board, oneId: node('text', 'one', 'b', { text: 's-4n8r2k' }) })
        yield* w.press(copyId('s-4n8r2k'))
        yield* takesCopy(w, 's-4n8r2k')
        yield* w.fire(copyId('s-4n8r2k'), 'longPress', at)
        yield* w.expect(testId('surface-lifted')).toExist()
        yield* w.expect(Locator.inside(testId('surface-lifted'), copyId('s-4n8r2k'))).toBeAbsent()
        yield* w.expect(testId('reference-menu')).toBeAbsent()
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
