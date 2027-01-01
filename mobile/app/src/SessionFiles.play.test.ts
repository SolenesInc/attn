import { Locator, type TestHost } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import type { ChatRow } from 'attn-phone-core/chat/rows'
import { HomeGatewayFileKind } from 'attn-phone-core/homeGateway/generated'
import { homeCommentsApi, homeSessionFilesApi } from 'attn-phone-core/link'
import type { QueueSession } from 'attn-phone-core/queue'
import { Effect } from 'effect'
import type { KeptComment } from './model'
import { minutesAgo, now, nth, personal, phone, role, session, testId, textbox, type World } from './world'

const folder = '/Users/me/shop'
const plan = `${folder}/docs/plan.md`
const main = `${folder}/main.go`

const inTerminal: QueueSession = {
  ...session('s-1', 'Fix the shop', 'waiting', minutesAgo(4)),
  terminalId: 't-1',
}
const inChat: QueueSession = { ...inTerminal, kind: 'chat', terminalId: null }

const files = [
  { path: plan, how: 'edited', at: new Date(minutesAgo(3)) },
  { path: main, how: 'shown', at: new Date(minutesAgo(5)) },
  { path: '/Users/me/notes/list.txt', how: 'named', at: new Date(minutesAgo(65)) },
]

const lists = (w: World, extra: object = {}) =>
  w.replyTo(w.home(personal).request('session_files'), {
    event: 'session_files_result',
    folder,
    files,
    more: false,
    ...extra,
  })

const inSession = <E>(
  body: (w: World) => Effect.Effect<void, E, TestHost.TestHost>,
  { api = homeSessionFilesApi, shown = inTerminal, comments = [] as ReadonlyArray<KeptComment> } = {},
) =>
  phone({ pairings: [personal], comments }, (w) =>
    Effect.gen(function* () {
      yield* w.home(personal).welcome(api)
      yield* w.home(personal).sessions([shown])
      yield* w.press(Locator.text(shown.title))
      yield* body(w)
    }),
  )

const opensFiles = role('button', 'Files')
const comment = textbox('Comment')

const receives = (w: World, name: string, sessionPath: string, text: string) =>
  Effect.gen(function* () {
    yield* w.tellFile({
      _tag: 'Saved',
      file: {
        name,
        kind: HomeGatewayFileKind.Markdown,
        mediaType: 'text/plain',
        bytes: text.length,
        copyMadeAt: null,
        sessionPath,
        path: `home/key/${name}`,
        uri: `file:///cache/${name}`,
        keptUntil: now + 60_000,
      },
    })
    yield* w.answer(w.take('readFile'), text)
  })

const openedFile = (w: World) => {
  const { target, shownBy } = w.openedLinks().at(-1)!.link
  return { target, shownBy }
}

const kept: KeptComment = {
  kind: 'comment',
  id: 'c-1',
  file: { pairingId: personal.id, sessionId: 's-1', target: plan },
  text: 'From before',
  passage: null,
  at: now,
  refusal: '',
}

describe('the files of a session', () => {
  it.effect('lists what the session showed, and opens a file by its whole path', () =>
    inSession((w) =>
      Effect.gen(function* () {
        yield* lists(w)
        yield* w.press(opensFiles)
        const rows = testId('session-file')
        yield* w.expect(nth(rows, 0)).toHaveText(/plan\.md.*Edited · docs.*3m/)
        yield* w.expect(nth(rows, 1)).toHaveText(/main\.go.*Shown.*5m/)
        yield* w.expect(nth(rows, 2)).toHaveText(/list\.txt.*Named · \/Users\/me\/notes.*1h/)
        yield* w.press(nth(rows, 0))
        assert.deepStrictEqual(openedFile(w), { target: plan, shownBy: { session_id: 's-1' } })
      }),
    ),
  )

  it.effect('asks again when the session has stopped working, and not while it works', () =>
    inSession((w) =>
      Effect.gen(function* () {
        yield* lists(w)
        const asks = () => w.sent('session_files').length
        assert.strictEqual(asks(), 1)
        yield* w.home(personal).sessions([{ ...inTerminal, state: 'working' }])
        assert.strictEqual(asks(), 1)
        yield* w.home(personal).sessions([inTerminal])
        assert.strictEqual(asks(), 2)
      }),
    ),
  )

  it.effect('keeps the list it has when the home goes away, and says so', () =>
    inSession((w) =>
      Effect.gen(function* () {
        yield* lists(w)
        yield* w.press(opensFiles)
        yield* lists(w)
        yield* w.home(personal).offline()
        yield* w
          .expect(testId('session-files-away'))
          .toHaveText('Mac · personal is offline. This list is from before.')
        yield* w.expect(nth(testId('session-file'), 0)).toHaveText(/plan\.md/)
      }),
    ),
  )

  it.effect('says what the home refused, and asks again on a press', () =>
    inSession((w) =>
      Effect.gen(function* () {
        yield* w.press(opensFiles)
        yield* lists(w, { files: [], error: 'this session is closed' })
        yield* w.expect(testId('session-files')).toHaveText(/this session is closed/)
        const before = w.sent('session_files').length
        yield* w.press(role('button', 'Try again'))
        assert.strictEqual(w.sent('session_files').length, before + 1)
      }),
    ),
  )

  it.effect('says that an older attn on the computer needs an update, and asks it for nothing', () =>
    inSession(
      (w) =>
        Effect.gen(function* () {
          yield* w.press(opensFiles)
          yield* w
            .expect(testId('session-files-away'))
            .toHaveText(
              'attn on Mac · personal is too old to list a session’s files on a phone. Update it to the latest attn.',
            )
          assert.deepStrictEqual(w.sent('session_files'), [])
        }),
      { api: homeCommentsApi },
    ),
  )

  it.effect('sends a comment on a file to its session, and says who got it', () =>
    inSession((w) =>
      Effect.gen(function* () {
        yield* lists(w)
        yield* w.press(opensFiles)
        yield* w.press(nth(testId('session-file'), 0))
        yield* receives(w, 'plan.md', plan, '# Plan\n\nSow in May.')
        yield* w.replyTo(w.home(personal).request('file_comments'), {
          event: 'file_comments_result',
          threads: [],
          goes_to: ['Fix the shop'],
        })
        yield* w.expect(testId('comment-to')).toHaveText('To Fix the shop')
        assert.strictEqual(yield* w.prop(comment, 'placeholder'), 'Comment on the whole file')
        yield* w.press(nth(testId('passage'), 1))
        yield* w.type(comment, 'Or June?')
        yield* w.press(role('button', 'Send comment'))
        const { command } = w.sent('file_comment')[0]!
        assert.deepStrictEqual(
          { ...command, id: '' },
          {
            cmd: 'file_comment',
            id: '',
            shown_by: { session_id: 's-1' },
            target: plan,
            text: 'Or June?',
            passage: 'Sow in May.',
            is_passage_unique: true,
          },
        )
        yield* w.replyTo(w.home(personal).request('file_comment'), {
          event: 'file_comment_result',
          sent_to: ['Fix the shop'],
          is_on_passage: true,
          is_on_file: true,
        })
        yield* w.expect(testId('comment-said')).toHaveText('Sent to Fix the shop.')
      }),
    ),
  )

  it.effect('names a comment that waits for its home in Queue, and opens its file from there', () =>
    phone({ pairings: [personal], comments: [kept] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).offline()
        yield* w.expect(testId('unsent-comment')).toHaveText('A comment on plan is sent when Mac is back.')
        yield* w.press(testId('unsent-comment'))
        yield* w.home(personal).welcome(homeSessionFilesApi)
        yield* w.home(personal).sessions([inTerminal])
        assert.strictEqual(w.sent('file_comment').length, 1)
        assert.deepStrictEqual(openedFile(w), { target: plan, shownBy: { session_id: 's-1' } })
      }),
    ),
  )
})

describe('a path that a session wrote', () => {
  const tap = (w: World, rows: ReadonlyArray<string>, row: number, word: string) =>
    w.page(personal, 't-1', {
      t: 'tap',
      near: { rows, spots: [{ row, at: rows[row]!.indexOf(word) }] },
      named: null,
    })

  it.effect('opens from a tap in the terminal, also when it is broken over two rows', () =>
    inSession((w) =>
      Effect.gen(function* () {
        yield* lists(w)
        yield* tap(w, ['│ I wrote docs/pl │', '│ an.md for you   │'], 1, 'an.md')
        assert.deepStrictEqual(openedFile(w), { target: plan, shownBy: { session_id: 's-1' } })
      }),
    ),
  )

  it.effect('leaves a tap on a file that the session did not show to the terminal', () =>
    inSession((w) =>
      Effect.gen(function* () {
        yield* lists(w)
        yield* tap(w, ['see docs/other.md'], 0, 'other')
        assert.deepStrictEqual(w.openedLinks(), [])
        yield* w.expect(testId('terminal')).toExist()
      }),
    ),
  )

  it.effect('opens from the words and the code of a chat, and leaves other names as text', () =>
    inSession(
      (w) =>
        Effect.gen(function* () {
          yield* lists(w)
          const said: ChatRow = {
            _tag: 'assistant',
            id: 'a',
            text: 'I changed docs/plan.md and `main.go:12`, not other.go.',
          }
          yield* w.showChat({
            status: { _tag: 'Live' },
            state: { status: 'idle' },
            rows: [said],
            older: { more: false, reading: false },
            unfolded: new Map(),
            waiting: { calls: [], known: true },
          })
          const feed = testId('chat-feed')
          yield* w.fire(feed, 'layout', { layout: { x: 0, y: 0, width: 390, height: 2000 } })
          yield* w.fire(feed, 'contentSizeChange', { width: 390, height: 2000 })
          yield* w.expect(role('link', 'other.go')).toBeAbsent()
          yield* w.press(role('link', 'main.go:12'))
          assert.deepStrictEqual(openedFile(w), { target: main, shownBy: { session_id: 's-1' } })
          w.device.pressBack()
          yield* w.settle
          yield* w.press(role('link', 'docs/plan.md'))
          assert.strictEqual(openedFile(w).target, plan)
        }),
      { shown: inChat },
    ),
  )
})
