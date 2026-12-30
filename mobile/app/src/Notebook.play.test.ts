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

  it.effect(
    'opens the Board of a home that shows it, to change it there, and says when it is turned off',
    () =>
      onNotebook((w) =>
        Effect.gen(function* () {
          const screen = testId('chat-card-screen')
          yield* w.expect(role('button', 'Open the Board')).toBeAbsent()
          yield* w.home(personal).sessions([], [], [], true)
          yield* w.press(role('button', 'Open the Board'))
          yield* w.expect(role('tab', 'Notebook')).toBeAbsent()
          yield* w.home(personal).moduleChanged({ module: 'attn', reset: true })
          const source = {
            version: 'v1',
            files: { 'board.luau': 'return {}' },
            screens: [{ name: 'board', script: 'board.luau' }],
          }
          yield* w.home(personal).moduleChanged({ module: 'draw', source, reset: true })
          yield* w.fire(screen, 'ready', {})
          const wants = [['items', 'p1']]
          yield* w.fire(screen, 'ask', {
            asks: JSON.stringify([
              { id: 'w-1', wants },
              { id: 'p-1', path: ['items', 'p1', 'pen-1'], value: { x: 1 } },
            ]),
          })
          assert.deepInclude(w.home(personal).request('module_write').command, {
            module: 'draw',
            path: ['items', 'p1', 'pen-1'],
            value: { x: 1 },
          })
          const watched = w.sent().filter(({ command }) => command.cmd === 'card_watch')
          assert.deepStrictEqual(watched.at(-1)?.command, {
            cmd: 'card_watch',
            module: 'draw',
            subjects: [{ hand: true }],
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
