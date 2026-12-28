import { Locator, TestHost } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import { homeNotebookApi } from 'attn-phone-core/link'
import { Effect } from 'effect'
import { minutesAgo, nth, personal, phone, role, seed, session, testId, textbox, type World } from './world'

const pier = { ...session('s1', 'North pier', 'working'), terminalId: 't1' }
const tide = { ...session('s2', 'Tide tables', 'waiting', minutesAgo(5)), terminalId: 't2' }

const onIPad = <E>(body: (w: World) => Effect.Effect<void, E, TestHost.TestHost>) =>
  phone({ pairings: [personal], platform: 'ios' }, (w) =>
    Effect.gen(function* () {
      yield* w.home(personal).welcome(homeNotebookApi)
      yield* w.home(personal).sessions([pier, tide])
      yield* w.home(personal).garden([seed('s-aaaaaa', 'Paint the boat'), seed('s-bbbbbb', 'Mend the net')])
      yield* w.window(1210)
      yield* body(w)
    }),
  )

const entry = (title: string): Locator.Locator => ({
  description: `the row ${title}`,
  all: (root) =>
    ['queue-entry', 'seed-entry', 'notebook-file', 'notebook-folder']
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
    ])
    yield* listed(w, 'notebook_notes', '', [])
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
