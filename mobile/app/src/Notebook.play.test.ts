import type { TestHost } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import { HomeGatewayFileKind } from 'attn-phone-core/homeGateway/generated'
import { homeNotebookApi, homeTreeApi } from 'attn-phone-core/link'
import { Effect } from 'effect'
import { TestClock } from 'effect/testing'
import type { SavedFile } from './savedFiles'
import { nth, now, personal, phone, role, testId, textbox, work, type World } from './world'

const changed = new Date(now - 5 * 60_000)

const note = (path: string, title = '') => ({
  path,
  is_folder: false,
  changed_at: changed,
  ...(title === '' ? {} : { title }),
})
const folder = (path: string) => ({ path, is_folder: true })

const lists = (w: World, cmd: string, entries: ReadonlyArray<object>, more = false, pairing = personal) =>
  w.replyTo(w.home(pairing).request(cmd), { event: 'notebook_result', entries, more })

const savedNote = (path: string, extra: Partial<SavedFile> = {}): SavedFile => ({
  name: path.slice(path.lastIndexOf('/') + 1),
  kind: HomeGatewayFileKind.Markdown,
  mediaType: 'text/plain',
  bytes: 200,
  copyMadeAt: null,
  notebookPath: path,
  path: `home/key/${path}`,
  uri: `file:///cache/${path}`,
  keptUntil: now + 7 * 24 * 60 * 60_000,
  ...extra,
})

const opens = (w: World, path: string, text: string, extra: Partial<SavedFile> = {}) =>
  Effect.gen(function* () {
    yield* w.tellFile({ _tag: 'Saved', file: savedNote(path, extra) })
    yield* w.answer(w.take('readFile'), text)
  })

const asked = (w: World) => w.openedLinks().map(({ link }) => link)

/** A home with `count` boards. The later a board's number, the later it was opened, but board 2 is the last one. */
const keptBoards = (count: number) => {
  const all = Array.from({ length: count }, (_, index) => index + 1)
  const opened = (board: number) =>
    new Date(now - (board === 2 ? 10 : count - board + 1) * 60_000).toISOString()
  return {
    module: 'draw',
    reset: true,
    source: {
      version: 'v1',
      files: { 'board.luau': 'return {}' },
      screens: [{ name: 'board', script: 'board.luau' }],
    },
    changes: [
      ...all.map((board) => ({ path: ['draw', 'boards', `b${board}`], value: { name: `Board ${board}` } })),
      {
        path: ['draw', 'last', 'opened'],
        value: Object.fromEntries(all.map((board) => [`b${board}`, opened(board)])),
      },
      { path: ['draw', 'last', 'board'], value: 'b2' },
      { path: ['draw', 'items', 'b1'], withheld: true },
    ],
  }
}

const watchedBoard = (w: World) =>
  w.sent().flatMap(({ command }) => (command.cmd === 'card_watch' ? [command] : []))

/** What the presses that opened the Board had it do, once its native view is there. */
const pressed = (w: World) =>
  Effect.gen(function* () {
    yield* w.home(personal).moduleChanged({ module: 'attn', reset: true })
    yield* w.fire(testId('chat-card-screen'), 'ready', {})
    return w.cardActions()
  })

const onNotebook = <E>(
  body: (w: World) => Effect.Effect<void, E, TestHost.TestHost>,
  api: number = homeNotebookApi,
) =>
  phone({ pairings: [personal] }, (w) =>
    Effect.gen(function* () {
      yield* w.home(personal).welcome(api)
      yield* w.online(personal)
      yield* w.press(role('tab', 'Notebook'))
      yield* body(w)
    }),
  )

describe('the Notebook on the phone', () => {
  it.effect('shows recent notes and folders, opens a folder in a folder, and finds the way back', () =>
    onNotebook((w) =>
      Effect.gen(function* () {
        yield* lists(w, 'notebook_folder', [folder('areas'), note('home.md', 'Home')])
        yield* lists(w, 'notebook_notes', [note('areas/garden/plan.md', 'The plan')])
        assert.deepStrictEqual(yield* w.texts(testId('notebook-file')), [
          'The planareas/garden/plan.md5m',
          'Homehome.md5m',
        ])

        yield* w.press(testId('notebook-folder'))
        assert.strictEqual(w.home(personal).request('notebook_folder').command['folder'], 'areas')
        yield* w.press(role('button', '‹ Back'))
        yield* w.press(testId('notebook-folder'))
        yield* lists(w, 'notebook_folder', [folder('areas/garden')], true)
        yield* w.expect(testId('notebook')).toHaveText(/holds more than the phone lists/)
        yield* w.press(testId('notebook-folder'))
        yield* lists(w, 'notebook_folder', [])
        assert.strictEqual(yield* w.screenHeader(), 'garden')
        yield* w.expect(testId('notebook')).toHaveText(/This folder is empty/)
      }),
    ),
  )

  it.effect('searches once the typing rests, and shows only what fits the words that stand there', () =>
    onNotebook((w) =>
      Effect.gen(function* () {
        yield* lists(w, 'notebook_folder', [])
        yield* lists(w, 'notebook_notes', [note('home.md', 'Home')])
        yield* w.type(textbox('Search notes by name'), 'pl')
        yield* w.type(textbox('Search notes by name'), 'plan')
        yield* TestClock.adjust('250 millis')
        assert.deepStrictEqual(
          w.sent('notebook_notes').map(({ command }) => command['words']),
          ['', 'plan'],
        )
        yield* lists(w, 'notebook_notes', [note('areas/plan.md', 'The plan')])
        assert.deepStrictEqual(yield* w.texts(testId('notebook-file')), ['The planareas/plan.md5m'])

        yield* w.type(textbox('Search notes by name'), 'planet')
        yield* TestClock.adjust('250 millis')
        yield* lists(w, 'notebook_notes', [])
        yield* w.expect(testId('notebook')).toHaveText(/No note has “planet” in its name/)
      }),
    ),
  )

  it.effect('opens a note, follows its links through several notes, and goes back through them', () =>
    onNotebook((w) =>
      Effect.gen(function* () {
        yield* lists(w, 'notebook_folder', [note('home.md', 'Home')])
        yield* lists(w, 'notebook_notes', [])
        yield* w.press(testId('notebook-file'))
        yield* opens(
          w,
          'home.md',
          '---\ntags: [start]\n---\n# Home\n\n[The plan](areas/plan.md#why) and [the site](https://attn.codes)',
        )
        yield* w.expect(testId('file-frontmatter')).toHaveText('tags: [start]')
        yield* w.press(role('link', 'The plan'))
        yield* opens(w, 'areas/plan.md', 'See [the sketch](../sketch.png) and [home](../home.md)')
        yield* w.press(role('link', 'the sketch'))
        assert.deepStrictEqual(asked(w), [
          { target: 'home.md', shownBy: { notebook: '' } },
          { target: 'areas/plan.md#why', shownBy: { notebook: 'home.md' } },
          { target: '../sketch.png', shownBy: { notebook: 'areas/plan.md' } },
        ])
        yield* w.press(role('button', '‹ Back'))
        yield* w.expect(role('link', 'the sketch')).toExist()
        yield* w.press(role('button', '‹ Back'))
        yield* w.expect(role('link', 'The plan')).toExist()
        yield* w.press(role('button', '‹ Back'))
        yield* w.expect(textbox('Search notes by name')).toExist()
      }),
    ),
  )

  it.effect('reads a whole .attndoc as a document whose links lead on', () =>
    onNotebook((w) =>
      Effect.gen(function* () {
        yield* lists(w, 'notebook_folder', [note('design.attndoc')])
        yield* lists(w, 'notebook_notes', [])
        yield* w.press(testId('notebook-file'))
        const bytes = 400_000
        const doc = {
          v: 1,
          blocks: [
            { id: 'b_1', t: 'h1', c: ['The design'] },
            { id: 'b_2', t: 'p', c: [['why it is so', [['link', 'why.md']]]] },
            { id: 'b_3', t: 'p', c: [['the plan', [['doc', 'areas/plan.md']]]] },
          ],
        }
        yield* w.tellFile({
          _tag: 'Saved',
          file: savedNote('design.attndoc', { kind: HomeGatewayFileKind.Text, bytes }),
        })
        const read = w.take('readFile')
        assert.strictEqual(read.atMost, bytes)
        yield* w.answer(read, JSON.stringify(doc))
        yield* w.expect(testId('file-attndoc')).toHaveText(/The design/)
        yield* w.press(role('link', 'why it is so'))
        assert.deepStrictEqual(asked(w).at(-1), {
          target: 'why.md',
          shownBy: { notebook: 'design.attndoc' },
        })
        yield* w.press(role('button', '‹ Back'))
        yield* w.press(role('link', 'the plan'))
        assert.deepStrictEqual(asked(w).at(-1), { target: 'areas/plan.md', shownBy: { notebook: '' } })
      }),
    ),
  )

  it.effect('says that an older attn on the computer needs an update, and asks it nothing', () =>
    onNotebook(
      (w) =>
        Effect.gen(function* () {
          yield* w
            .expect(testId('notebook-away'))
            .toHaveText(
              'attn on Mac · personal is too old to show its Notebook on a phone. Update it to the latest attn.',
            )
          assert.deepStrictEqual(w.sent('notebook_folder'), [])
        }),
      homeTreeApi,
    ),
  )

  it.effect('keeps its lists while the computer is away, asks again when it is back, and tries again', () =>
    onNotebook((w) =>
      Effect.gen(function* () {
        yield* lists(w, 'notebook_folder', [folder('areas')])
        yield* lists(w, 'notebook_notes', [])
        yield* w.home(personal).offline()
        yield* w
          .expect(testId('notebook-away'))
          .toHaveText('Mac · personal is offline. This list is from before.')
        yield* w.expect(testId('notebook-folder')).toExist()

        yield* w.home(personal).welcome(homeNotebookApi)
        yield* w.online(personal)
        yield* lists(w, 'notebook_notes', [])
        yield* w.replyTo(w.home(personal).request('notebook_folder'), {
          event: 'notebook_result',
          entries: [],
          more: false,
          error: 'The disk is gone.',
        })
        yield* w.press(role('button', 'Try again'))
        yield* lists(w, 'notebook_folder', [folder('new')])
        assert.deepStrictEqual(yield* w.texts(testId('notebook-folder')), ['new›'])

        yield* w.type(textbox('Search notes by name'), 'tax')
        yield* TestClock.adjust('250 millis')
        yield* lists(w, 'notebook_notes', [note('tax.md')])
        yield* w.home(personal).offline()
        yield* w.type(textbox('Search notes by name'), 'garden')
        assert.deepStrictEqual(yield* w.texts(testId('notebook-file')), [])
      }),
    ),
  )

  it.effect('shows one paired profile at a time, and never lists one under the other', () =>
    phone({ pairings: [personal, work] }, (w) =>
      Effect.gen(function* () {
        for (const pairing of [personal, work]) yield* w.home(pairing).welcome(homeNotebookApi)
        yield* w.online(personal, work)
        yield* w.press(role('tab', 'Notebook'))
        yield* lists(w, 'notebook_notes', [note('mine.md')])
        const late = w.home(personal).request('notebook_folder')
        yield* w.press(role('button', 'Mac · work'))
        assert.deepStrictEqual(yield* w.texts(testId('notebook-file')), [])
        yield* lists(w, 'notebook_folder', [note('theirs.md')], false, work)
        yield* w.replyTo(late, { event: 'notebook_result', entries: [note('mine.md')], more: false })
        assert.deepStrictEqual(yield* w.texts(testId('notebook-file')), ['theirs5m'])
        yield* w.press(nth(testId('notebook-file'), 0))
        assert.strictEqual(w.openedLinks()[0]!.pairingId, work.id)
      }),
    ),
  )

  it.effect('lists the boards by last use, the first few until the person asks for all, and opens one', () =>
    onNotebook((w) =>
      Effect.gen(function* () {
        yield* lists(w, 'notebook_folder', [])
        yield* lists(w, 'notebook_notes', [note('home.md', 'Home')])
        yield* w.home(personal).sessions([], [], [], true)
        assert.deepStrictEqual(watchedBoard(w), [{ cmd: 'card_watch', module: 'draw' }])
        yield* w.home(personal).moduleChanged(keptBoards(5))
        assert.deepStrictEqual(yield* w.texts(testId('notebook-board')), [
          'Board 210m',
          'Board 51m',
          'Board 42m',
        ])

        yield* w.press(testId('notebook-more-boards'))
        assert.deepStrictEqual(yield* w.texts(testId('notebook-board')), [
          'Board 210m',
          'Board 51m',
          'Board 42m',
          'Board 33m',
          'Board 15m',
        ])
        yield* w.expect(testId('notebook-more-boards')).toBeAbsent()

        const name = { path: ['draw', 'boards', 'b5'], value: { name: 'Sums' } }
        yield* w.home(personal).moduleChanged({ module: 'draw', changes: [name] })
        assert.strictEqual((yield* w.texts(testId('notebook-board')))[1], 'Sums1m')
        yield* w.press(nth(testId('notebook-board'), 1))
        assert.deepStrictEqual(yield* pressed(w), ['open:b5'])
      }),
    ),
  )

  it.effect(
    'opens one new board, named by its time, for each press, however often its screen is drawn anew',
    () =>
      onNotebook((w) =>
        Effect.gen(function* () {
          yield* w.home(personal).sessions([], [], [], true)
          yield* w.home(personal).moduleChanged(keptBoards(0))
          yield* w.expect(testId('notebook-board')).toBeAbsent()
          yield* w.press(role('button', 'New'))
          const [first] = yield* pressed(w)
          assert.match(first!, /^new:[A-Z][a-z]{2} \d{1,2} [A-Z][a-z]{2}, \d\d:\d\d$/)
          yield* w.fire(testId('chat-card-screen'), 'ready', {})
          yield* w.home(personal).sessions([])
          yield* w.home(personal).sessions([], [], [], true)
          yield* w.home(personal).moduleChanged(keptBoards(0))
          assert.deepStrictEqual(yield* pressed(w), [first])

          yield* w.press(role('button', '‹ Back'))
          yield* w.press(role('button', 'New'))
          assert.strictEqual((yield* pressed(w)).length, 2)
        }),
      ),
  )

  it.effect('keeps the boards in sight while the home is away, and offers no new one until it is back', () =>
    onNotebook((w) =>
      Effect.gen(function* () {
        yield* w.home(personal).sessions([], [], [], true)
        yield* w.home(personal).moduleChanged(keptBoards(1))
        yield* w.home(personal).offline()
        assert.deepStrictEqual(yield* w.texts(testId('notebook-board')), ['Board 11m'])
        const newBoard = role('button', 'New')
        assert.deepStrictEqual(yield* w.prop(newBoard, 'accessibilityState'), { disabled: true })
        yield* w.home(personal).welcome(homeNotebookApi)
        yield* w.online(personal)
        yield* w.home(personal).sessions([], [], [], true)
        assert.deepStrictEqual(yield* w.prop(newBoard, 'accessibilityState'), { disabled: false })
      }),
    ),
  )

  it.effect('finds a board by its name beside the notes, and changes it there', () =>
    onNotebook((w) =>
      Effect.gen(function* () {
        yield* w.home(personal).sessions([], [], [], true)
        yield* w.home(personal).moduleChanged(keptBoards(5))
        yield* w.type(textbox('Search notes and boards by name'), '5 BOARD')
        assert.deepStrictEqual(yield* w.texts(testId('notebook-board')), ['Board 51m'])
        yield* w.press(role('button', 'Options of Board 5'))
        yield* w.expect(role('button', 'Delete')).toExist()
        yield* w.type(textbox('Search notes and boards by name'), 'planet')
        yield* w.expect(testId('notebook-board')).toBeAbsent()
      }),
    ),
  )

  it.effect('renames a board in the list, and says when its home did not', () =>
    onNotebook((w) =>
      Effect.gen(function* () {
        yield* w.home(personal).sessions([], [], [], true)
        yield* w.home(personal).moduleChanged(keptBoards(2))
        const field = textbox('Name of the board')
        const names = (name: string) =>
          Effect.gen(function* () {
            yield* w.press(role('button', 'Options of Board 1'))
            yield* w.press(role('button', 'Rename'))
            yield* w.type(field, name)
          })
        yield* names('  ')
        assert.deepStrictEqual(yield* w.prop(role('button', 'Save'), 'accessibilityState'), {
          disabled: true,
        })
        yield* w.press(role('button', 'Cancel'))
        yield* w.expect(field).toBeAbsent()
        assert.isFalse(w.sent().some(({ command }) => command.cmd === 'module_write'))

        yield* names('Sums')
        yield* w.fire(field, 'submit', {})
        const write = w.home(personal).request('module_write')
        assert.deepInclude(write.command, {
          module: 'draw',
          path: ['boards', 'b1', 'name'],
          value: 'Sums',
        })
        yield* w.replyTo(write, { event: 'module_result', outcome: 'refused', reason: 'the disk is full' })
        yield* w.expect(role('alert', 'Not renamed: the disk is full')).toExist()
        yield* w.expect(field).toBeAbsent()
      }),
    ),
  )

  it.effect('deletes a board and all that belongs to it once the person agrees, the board itself first', () =>
    onNotebook((w) =>
      Effect.gen(function* () {
        yield* w.home(personal).sessions([], [], [], true)
        yield* w.home(personal).moduleChanged(keptBoards(2))
        const pages = { path: ['draw', 'pages', 'b2'], value: { 'b2/9': { place: 1 } } }
        yield* w.home(personal).moduleChanged({ module: 'draw', changes: [pages] })
        const writes = () => w.sent().filter(({ command }) => command.cmd === 'module_write')
        yield* w.press(role('button', 'Options of Board 2'))
        yield* w.press(role('button', 'Delete'))
        const first = w.take('confirm')
        assert.deepStrictEqual(first.question, {
          title: 'Delete “Board 2”?',
          lead: 'Deletes its 2 pages and everything on them. This cannot be undone.',
          yes: 'Delete board',
        })
        yield* w.answer(first, false)
        assert.strictEqual(writes().length, 0)

        yield* w.press(role('button', 'Delete'))
        yield* w.answer(w.take('confirm'), true)
        const removed: Array<unknown> = []
        for (let left = 7; left > 0; left--) {
          const write = w.home(personal).request('module_write')
          assert.notProperty(write.command, 'value')
          removed.push(write.command['path'])
          yield* w.replyTo(write, { event: 'module_result', outcome: 'ok' })
        }
        assert.deepStrictEqual(removed, [
          ['boards', 'b2'],
          ['items', 'b2'],
          ['items', 'b2/9'],
          ['pages', 'b2'],
          ['last', 'opened', 'b2'],
          ['last', 'pages', 'b2'],
          ['last', 'board'],
        ])
        assert.strictEqual(writes().length, 7)
        yield* w
          .home(personal)
          .moduleChanged({ module: 'draw', changes: [{ path: ['draw', 'boards', 'b2'] }] })
        assert.strictEqual((yield* w.texts(testId('notebook-board'))).length, 1)
        yield* w.expect(role('alert')).toBeAbsent()
      }),
    ),
  )

  it.effect(
    'goes on deleting a board after the person leaves the Notebook, with a page it got meanwhile',
    () =>
      onNotebook((w) =>
        Effect.gen(function* () {
          yield* w.home(personal).sessions([], [], [], true)
          yield* w.home(personal).moduleChanged(keptBoards(2))
          yield* w.press(role('button', 'Options of Board 1'))
          yield* w.press(role('button', 'Delete'))
          yield* w.answer(w.take('confirm'), true)
          yield* w.press(role('tab', 'Queue'))
          const removed: Array<unknown> = []
          for (let left = 6; left > 0; left--) {
            const write = w.home(personal).request('module_write')
            removed.push(write.command['path'])
            yield* w.replyTo(write, { event: 'module_result', outcome: 'ok' })
            if (removed.length > 1) continue
            const pages = { path: ['draw', 'pages', 'b1'], value: { 'b1/7': { place: 1 } } }
            const { changes, ...sent } = keptBoards(2)
            yield* w.home(personal).moduleChanged({ ...sent, changes: [...changes.slice(1), pages] })
          }
          assert.deepStrictEqual(removed, [
            ['boards', 'b1'],
            ['items', 'b1'],
            ['items', 'b1/7'],
            ['pages', 'b1'],
            ['last', 'opened', 'b1'],
            ['last', 'pages', 'b1'],
          ])
        }),
      ),
  )

  it.effect('says that a rename without an answer may not be done, in the Notebook of its home only', () =>
    phone({ pairings: [personal, work] }, (w) =>
      Effect.gen(function* () {
        for (const pairing of [personal, work]) yield* w.home(pairing).welcome(homeNotebookApi)
        yield* w.online(personal, work)
        yield* w.press(role('tab', 'Notebook'))
        for (const pairing of [personal, work]) yield* w.home(pairing).sessions([], [], [], true)
        yield* w.home(personal).moduleChanged(keptBoards(1))
        yield* w.press(role('button', 'Options of Board 1'))
        yield* w.press(role('button', 'Rename'))
        yield* w.type(textbox('Name of the board'), 'Sums')
        yield* w.press(role('button', 'Save'))
        yield* w.press(role('button', 'Mac · work'))
        yield* w.home(work).moduleChanged(keptBoards(1))
        yield* w.refuse(w.home(personal).request('module_write'), 'Mac went offline')
        yield* w.expect(testId('notebook-board')).toExist()
        yield* w.expect(role('alert')).toBeAbsent()
        yield* w.press(role('button', 'Mac · personal'))
        yield* w.expect(role('alert', 'The board may not be renamed: Mac went offline')).toExist()
      }),
    ),
  )

  it.effect('removes nothing more of a board that its home refuses to delete, and says so', () =>
    onNotebook((w) =>
      Effect.gen(function* () {
        yield* w.home(personal).sessions([], [], [], true)
        yield* w.home(personal).moduleChanged(keptBoards(2))
        const writes = () => w.sent().filter(({ command }) => command.cmd === 'module_write')
        yield* w.press(role('button', 'Options of Board 1'))
        yield* w.press(role('button', 'Delete'))
        yield* w.answer(w.take('confirm'), true)
        const write = w.home(personal).request('module_write')
        yield* w.refuse(write, 'Mac went offline')
        assert.strictEqual(writes().length, 1)
        yield* TestClock.adjust('2 seconds')
        assert.strictEqual(writes().length, 2)
        const again = w.home(personal).request('module_write')
        assert.deepStrictEqual(again.command['path'], ['boards', 'b1'])
        yield* w.replyTo(again, { event: 'module_result', outcome: 'refused', reason: 'the disk is full' })
        yield* TestClock.adjust('10 seconds')
        assert.strictEqual(writes().length, 2)
        yield* w.expect(role('alert', '“Board 1” was not deleted: the disk is full')).toExist()
      }),
    ),
  )

  it.effect(
    'opens the Board of a home that shows it, to change it there, and says when it is turned off',
    () =>
      onNotebook((w) =>
        Effect.gen(function* () {
          const screen = testId('chat-card-screen')
          yield* w.expect(role('button', 'New')).toBeAbsent()
          yield* w.home(personal).sessions([], [], [], true)
          yield* w.home(personal).moduleChanged(keptBoards(1))
          yield* w.press(testId('notebook-board'))
          yield* w.expect(role('tab', 'Notebook')).toBeAbsent()
          yield* w.home(personal).moduleChanged({ module: 'attn', reset: true })
          yield* w.home(personal).moduleChanged(keptBoards(1))
          yield* w.fire(screen, 'ready', {})
          const wants = [['items', 'b1']]
          const asks = (ask: object) => w.fire(screen, 'ask', { asks: JSON.stringify([ask]) })
          yield* asks({ id: 'w-1', wants })
          yield* w
            .home(personal)
            .moduleChanged({ module: 'draw', changes: [{ path: ['draw', 'items', 'b1'] }] })
          yield* asks({ id: 'p-1', path: ['items', 'b1', 'pen-1'], value: { x: 1 } })
          assert.deepInclude(w.home(personal).request('module_write').command, {
            module: 'draw',
            path: ['items', 'b1', 'pen-1'],
            value: { x: 1 },
          })
          const watched = w.sent().filter(({ command }) => command.cmd === 'card_watch')
          assert.deepStrictEqual(watched.at(-1)?.command, {
            cmd: 'card_watch',
            module: 'draw',
            subjects: [{ hand: true, board: 'b1' }],
            wants,
          })
          w.device.setAppState('background')
          yield* w.settle
          w.device.setAppState('active')
          yield* w.settle
          yield* w.expect(screen).toExist()
          assert.strictEqual(w.cardViews(), 1)
          yield* w.home(personal).sessions([])
          yield* w.expect(screen).toBeAbsent()
          yield* w.press(role('button', '‹ Back'))
          yield* w.expect(role('tab', 'Notebook')).toExist()
        }),
      ),
  )
})
