import { Locator, TestHost } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import type { PhoneAsk } from 'attn-phone-core/asks/ask'
import { HomeGatewayFileKind } from 'attn-phone-core/homeGateway/generated'
import { homeCommentsApi } from 'attn-phone-core/link'
import { Effect } from 'effect'
import {
  layOutViewsAround,
  minutesAgo,
  nth,
  now,
  personal,
  phone,
  role,
  seed,
  session,
  testId,
  textbox,
  type World,
} from './world'

const pier = { ...session('s1', 'North pier', 'working'), terminalId: 't1' }
const tide = { ...session('s2', 'Tide tables', 'waiting', minutesAgo(5)), terminalId: 't2' }

const ask = (id: string, subject: string): PhoneAsk => ({
  id,
  sessionId: 's1',
  subject,
  parts: [],
  createdAt: now,
  seedSlug: '',
  seedTitle: '',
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

const onIPad = <E>(body: (w: World) => Effect.Effect<void, E, TestHost.TestHost>) =>
  phone({ pairings: [personal], platform: 'ios' }, (w) =>
    Effect.gen(function* () {
      yield* w.home(personal).welcome(homeCommentsApi)
      yield* w.home(personal).sessions([pier, tide])
      yield* w.home(personal).garden([seed('s-aaaaaa', 'Paint the boat'), seed('s-bbbbbb', 'Mend the net')])
      yield* w.window(1210)
      yield* body(w)
    }),
  )

const entry = (title: string): Locator.Locator => ({
  description: `the row ${title}`,
  all: (root) =>
    ['queue-entry', 'ask-entry', 'seed-entry', 'notebook-file', 'notebook-folder']
      .flatMap((id) => testId(id).all(root))
      .filter((node) => Locator.textOf(node as never).includes(title)),
})

const isMarked = (w: World, title: string) =>
  Effect.map(
    w.prop(entry(title), 'accessibilityState'),
    (state) => (state as { selected?: boolean } | undefined)?.selected === true,
  )

type Swiped = { readonly handlers?: Record<string, unknown>; readonly parent?: Swiped }

const takesSwipe = (w: World, on: Locator.Locator) =>
  Effect.map(w.all(on), ([node]) => {
    for (let view = node as Swiped | undefined; view; view = view.parent)
      if (view.handlers?.['panStart']) return true
    return false
  })

type Animated = Locator.Firable & {
  readonly handlers?: Record<string, unknown>
  readonly props: { readonly animation?: Record<string, { readonly value: unknown }> }
}

const isAnimated = (node: object): node is Animated =>
  (node as Partial<Animated>).handlers?.['animationEnd'] !== undefined

const animationTargets = (w: World) =>
  new Map(
    w.play.root
      .all({ description: 'animated views', all: (root) => Locator.elements(root) })
      .filter(isAnimated)
      .map((view) => [
        view,
        JSON.stringify(Object.values(view.props?.animation ?? {}).map(({ value }) => value)),
      ]),
  )

const endMovedOnly = (w: World, before: ReturnType<typeof animationTargets>) =>
  Effect.gen(function* () {
    const moved = [...animationTargets(w)].filter(([view, target]) => before.get(view) !== target)
    assert.isNotEmpty(moved)
    for (const [view] of moved) Locator.fire(view, 'animationEnd', {})
    yield* w.settle
  })

const swipesBack = (w: World, on: Locator.Locator) =>
  Effect.gen(function* () {
    const gesture = { x0: 385, y0: 400, moveY: 400, dy: 0, vx: 0, vy: 0, numberActiveTouches: 1 }
    yield* w.play.fire(on, 'panStart', { ...gesture, moveX: 397, dx: 12 })
    yield* w.settle
    const before = animationTargets(w)
    yield* w.play.fire(on, 'panEnd', { ...gesture, moveX: 1085, dx: 700 })
    yield* w.expectIgnored()
    yield* endMovedOnly(w, before)
  })

const listed = (w: World, cmd: string, asked: string, entries: ReadonlyArray<object>) =>
  w.replyTo(
    w
      .home(personal)
      .request(
        cmd,
        (command) =>
          ('folder' in command ? command.folder : 'words' in command ? command.words : '') === asked,
      ),
    { event: 'notebook_result', entries, more: false },
  )

const openNotebook = (w: World) =>
  Effect.gen(function* () {
    yield* w.press(role('tab', 'Notebook'))
    yield* listed(w, 'notebook_folder', '', [
      { path: 'plans', is_folder: true },
      { path: 'tides.md', is_folder: false },
      { path: 'ropes.md', is_folder: false },
      { path: 'sails.md', is_folder: false },
    ])
    yield* listed(w, 'notebook_notes', '', [])
  })

const arrives = (w: World, path: string, text: string) =>
  Effect.gen(function* () {
    yield* w.tellFile({
      _tag: 'Saved',
      file: {
        name: path,
        kind: HomeGatewayFileKind.Markdown,
        mediaType: 'text/plain',
        bytes: text.length,
        copyMadeAt: null,
        notebookPath: path,
        path: `home/key/${path}`,
        uri: `file:///cache/${path}`,
        keptUntil: now + 60_000,
      },
    })
    yield* w.answer(w.take('readFile'), text)
  })

describe('the columns of a wide window', () => {
  it.effect('keep the list and the tabs beside what it opens, and mark its row', () =>
    onIPad((w) =>
      Effect.gen(function* () {
        yield* w.expect(testId('nothing-open')).toExist()
        yield* w.press(entry('North pier'))
        yield* w.expect(testId('terminal')).toExist()
        yield* w.expect(entry('Tide tables')).toExist()
        yield* w.expect(role('tab', 'Garden')).toExist()
        yield* w.expect(testId('nothing-open')).toBeAbsent()
        assert.isTrue(yield* isMarked(w, 'North pier'))
        assert.isFalse(yield* isMarked(w, 'Tide tables'))
      }),
    ),
  )

  it.effect('put the next thing in the place of everything open, and keep the open one on a second tap', () =>
    onIPad((w) =>
      Effect.gen(function* () {
        yield* w.press(entry('North pier'))
        yield* w.press(role('button', 'Files'))
        yield* w.press(entry('Tide tables'))
        assert.isTrue(yield* isMarked(w, 'Tide tables'))
        assert.deepStrictEqual(
          w.terminals().map(({ terminalId, closed }) => [terminalId, closed]),
          [],
        )
        const [terminal] = yield* w.all(testId('terminal'))
        yield* w.press(entry('Tide tables'))
        assert.strictEqual((yield* w.all(testId('terminal')))[0], terminal)
        yield* w.press(role('button', '‹ Queue'))
        yield* w.expect(testId('nothing-open')).toExist()
        assert.isFalse(yield* isMarked(w, 'Tide tables'))
      }),
    ),
  )

  it.effect('come and go with the width, and keep the open screen, its words and the list', () =>
    onIPad((w) =>
      Effect.gen(function* () {
        yield* w.press(entry('North pier'))
        yield* w.type(textbox('Reply to the agent'), 'half a mess')
        const [terminal] = yield* w.all(testId('terminal'))
        const [list] = yield* w.all(entry('Tide tables'))
        yield* w.window(500)
        yield* w.expect(entry('Tide tables')).toBeAbsent()
        yield* w.expect(role('tab', 'Garden')).toBeAbsent()
        assert.strictEqual((yield* w.all(testId('terminal')))[0], terminal)
        assert.strictEqual((yield* w.all(textbox('Reply to the agent'))).length, 1)
        yield* w.window(1210)
        assert.strictEqual((yield* w.all(testId('terminal')))[0], terminal)
        assert.strictEqual((yield* w.all(entry('Tide tables')))[0], list)
        assert.strictEqual(
          String((yield* w.all(textbox('Reply to the agent')))[0]!.props?.['value']),
          'half a mess',
        )
      }),
    ),
  )

  it.effect('show each note tapped in the list, one after another, and keep a comment begun on one', () =>
    onIPad((w) =>
      Effect.gen(function* () {
        yield* openNotebook(w)
        yield* w.press(entry('tides'))
        yield* w.press(entry('ropes'))
        yield* arrives(w, 'ropes.md', 'Splice the ropes.')
        yield* w.expect(testId('file-markdown')).toHaveText('Splice the ropes.')
        yield* w.type(textbox('Comment'), 'Which ro')
        yield* w.press(entry('sails'))
        yield* arrives(w, 'sails.md', 'Patch the sails.')
        yield* w.expect(testId('file-markdown')).toHaveText('Patch the sails.')
        assert.isTrue(yield* isMarked(w, 'sails'))
        assert.isFalse(yield* isMarked(w, 'ropes'))
        assert.strictEqual(yield* w.prop(textbox('Comment'), 'value'), '')
        yield* w.press(entry('ropes'))
        yield* arrives(w, 'ropes.md', 'Splice the ropes.')
        yield* w.expect(testId('file-markdown')).toHaveText('Splice the ropes.')
        assert.strictEqual(yield* w.prop(textbox('Comment'), 'value'), 'Which ro')
        assert.deepStrictEqual(
          w.openedLinks().map(({ link }) => link.target),
          ['tides.md', 'ropes.md', 'sails.md', 'ropes.md'],
        )
      }),
    ),
  )

  it.effect('put a note tapped in the list in the place of one and of the note its link opened', () =>
    onIPad((w) =>
      Effect.gen(function* () {
        yield* openNotebook(w)
        yield* w.press(entry('tides'))
        yield* arrives(w, 'tides.md', 'See [the boat](boat.md)')
        yield* w.press(role('link', 'the boat'))
        yield* arrives(w, 'boat.md', 'Paint the boat.')
        yield* w.press(entry('ropes'))
        yield* arrives(w, 'ropes.md', 'Splice the ropes.')
        yield* w.expect(testId('file-markdown')).toHaveText('Splice the ropes.')
        yield* w.press(role('button', '‹ Back'))
        yield* w.expect(testId('nothing-open')).toExist()
      }),
    ),
  )

  it.effect('show each ask and each seed tapped in the list, one after another', () =>
    onIPad((w) =>
      Effect.gen(function* () {
        yield* w.home(personal).asks([ask('a1', 'Which rope?'), ask('a2', 'Which sail?')])
        for (const subject of ['Which rope?', 'Which sail?', 'Which rope?']) {
          yield* w.press(entry(subject))
          yield* w.expect(testId('ask-screen')).toHaveText(new RegExp(subject.replace('?', '\\?')))
          assert.isTrue(yield* isMarked(w, subject))
        }
        yield* w.press(role('tab', 'Garden'))
        for (const [title, id] of [
          ['Paint the boat', 's-aaaaaa'],
          ['Mend the net', 's-bbbbbb'],
          ['Paint the boat', 's-aaaaaa'],
        ] as const) {
          yield* w.press(entry(title))
          assert.strictEqual(w.sent('seed_get').at(-1)?.command['seed_id'], id)
          assert.isTrue(yield* isMarked(w, title))
        }
      }),
    ),
  )

  it.effect('open and close a Notebook folder at the left, and leave the note open', () =>
    onIPad((w) =>
      Effect.gen(function* () {
        yield* openNotebook(w)
        yield* w.press(entry('tides'))
        const [note] = yield* w.all(testId('file-screen'))
        yield* w.press(entry('plans'))
        yield* listed(w, 'notebook_folder', 'plans', [{ path: 'plans/boat.md', is_folder: false }])
        yield* w.expect(entry('boat')).toExist()
        assert.strictEqual((yield* w.all(testId('file-screen')))[0], note)
        yield* w.press(nth(role('button', '‹ Back'), 0))
        yield* w.expect(entry('boat')).toBeAbsent()
        assert.strictEqual((yield* w.all(testId('file-screen')))[0], note)
        assert.isTrue(yield* isMarked(w, 'tides'))
      }),
    ),
  )

  it.effect('leave a Notebook folder at the left without a swipe back', () =>
    onIPad((w) =>
      Effect.gen(function* () {
        yield* openNotebook(w)
        yield* w.press(entry('plans'))
        yield* listed(w, 'notebook_folder', 'plans', [{ path: 'plans/boat.md', is_folder: false }])
        assert.isFalse(yield* takesSwipe(w, entry('boat')))
      }),
    ),
  )

  it.effect('hear the keyboard in a session after a swipe back to it', () =>
    onIPad((w) =>
      Effect.gen(function* () {
        yield* layOutViewsAround(w, entry('North pier'), 1210)
        yield* w.press(entry('North pier'))
        yield* w.press(role('button', 'Files'))
        yield* swipesBack(w, role('button', '‹ Back'))
        yield* w.expect(role('button', '‹ Back')).toBeAbsent()
        w.device.showKeyboard(300)
        yield* w.expect(role('button', 'Hide')).toExist()
      }),
    ),
  )

  it.effect('show the session of a tapped notification beside the Queue', () =>
    onIPad((w) =>
      Effect.gen(function* () {
        yield* w.press(role('tab', 'Garden'))
        yield* w.press(entry('Mend the net'))
        assert.isTrue(yield* isMarked(w, 'Mend the net'))
        yield* w.tap({
          homeId: personal.homeId,
          profileId: personal.profileId,
          sessionId: 's2',
          askId: '',
          call: 'c1',
        })
        yield* w.expect(testId('terminal')).toExist()
        assert.isTrue(yield* isMarked(w, 'Tide tables'))
      }),
    ),
  )
})
