import { Locator, type TestHost } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import type { PhoneAsk } from 'attn-phone-core/asks/ask'
import type { GardenSeed } from 'attn-phone-core/garden/seed'
import { HomeGatewayFileKind } from 'attn-phone-core/homeGateway/generated'
import { homeFilesApi } from 'attn-phone-core/link'
import { Effect } from 'effect'
import type { OpenedFile, SavedFile } from './savedFiles'
import { now, nth, personal, phone, role, session, testId, type World } from './world'

const hash = 'a'.repeat(64)

const linking: PhoneAsk = {
  id: 'a-files',
  sessionId: 's1',
  subject: 'Is the run right?',
  parts: [
    {
      markdown: [
        'Watch [the run](run.mp4), read [the plan](docs/plan.md) and [the notes](studio:~/notes.txt).',
        `Your [upload](/home/v/.attn/file-cache/files/p-1/${hash}/budget.pdf) is in.`,
        'The [site](https://attn.codes) says more.',
      ].join('\n\n'),
      question: null,
      amendedAt: null,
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
  files: [
    { text: 'run.mp4', machine: 'studio', path: '/work/run.mp4' },
    { text: 'docs/plan.md', machine: 'studio', path: '/work/docs/plan.md' },
    { text: 'studio:~/notes.txt', machine: 'studio', path: '~/notes.txt' },
    {
      text: `/home/v/.attn/file-cache/files/p-1/${hash}/budget.pdf`,
      machine: 'studio',
      path: `/home/v/.attn/file-cache/files/p-1/${hash}/budget.pdf`,
    },
  ],
  commands: [],
  runsAt: null,
  commandBlocks: null,
}

const run: OpenedFile = {
  name: 'run.mp4',
  kind: HomeGatewayFileKind.Video,
  mediaType: 'video/mp4',
  bytes: 5_200_000,
  copyMadeAt: null,
}

const day = 24 * 60 * 60_000

const saved = (file: OpenedFile): SavedFile => ({
  ...file,
  path: `home/key/${file.name}`,
  uri: `file:///cache/${file.name}`,
  keptUntil: now + 7 * day,
})

const onPhone = <E>(
  body: (w: World) => Effect.Effect<void, E, TestHost.TestHost>,
  { api = homeFilesApi, platform = 'android' }: { api?: number; platform?: 'android' | 'ios' } = {},
) =>
  phone({ pairings: [personal], platform }, (w) =>
    Effect.gen(function* () {
      yield* w.home(personal).welcome(api)
      yield* w.online(personal)
      yield* w.home(personal).asks([linking])
      yield* w.press(nth(testId('ask-entry'), 0))
      yield* body(w)
    }),
  )

const says = (w: World, text: string | RegExp) =>
  Effect.map(w.texts(testId('file-screen')), ([screen = '']) =>
    typeof text === 'string' ? assert.include(screen, text) : assert.match(screen, text),
  )

describe('files that an ask links, on the phone', () => {
  it.effect('shows a video arrive, plays the saved file with the system player, and offers it again', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        yield* w.press(role('link', 'the run'))
        assert.deepStrictEqual(
          w.openedLinks().map(({ pairingId, link }) => ({ pairingId, ...link })),
          [{ pairingId: personal.id, target: 'run.mp4', shownBy: { ask_id: 'a-files' } }],
        )
        yield* says(w, 'Opening…')
        yield* w.tellFile({ _tag: 'Receiving', file: run, received: 1_300_000 })
        yield* says(w, '1.3 MB of 5.2 MB')
        yield* w.tellFile({ _tag: 'Saved', file: saved(run) })
        const played = w.take('showFile')
        assert.deepStrictEqual(
          [played.how, played.path, played.mediaType],
          ['play', 'home/key/run.mp4', 'video/mp4'],
        )
        yield* w.answer(played, true)
        yield* says(w, /This phone keeps the file until \w+, November 9/)
        assert.isFalse(w.openedLinks()[0]!.open)

        yield* w.press(role('button', 'Play'))
        yield* w.answer(w.take('showFile'), true)
        yield* w.press(role('button', 'Share…'))
        assert.strictEqual(w.take('shareFile').path, 'home/key/run.mp4')
      }),
    ),
  )

  it.effect('says that iPhone plays no WebM, and offers to share it', () =>
    onPhone(
      (w) =>
        Effect.gen(function* () {
          yield* w.press(role('link', 'the run'))
          yield* w.tellFile({
            _tag: 'Saved',
            file: saved({ ...run, name: 'run.webm', mediaType: 'video/webm' }),
          })
          yield* w.answer(w.take('showFile'), false)
          yield* says(w, 'iPhone plays no WebM video.')
          yield* w.expect(role('button', 'Share…')).toExist()
        }),
      { platform: 'ios' },
    ),
  )

  it.effect('reads markdown and says which copy it is and when it was made', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        yield* w.press(role('link', 'the plan'))
        yield* w.tellFile({
          _tag: 'Saved',
          file: saved({
            name: 'plan.md',
            kind: HomeGatewayFileKind.Markdown,
            mediaType: 'text/markdown',
            bytes: 30,
            copyMadeAt: now - 60_000,
          }),
        })
        yield* w.answer(w.take('readFile'), '# Ship it\n\nSee [the rest](rest.md).')
        yield* w.expect(Locator.text('Ship it')).toExist()
        yield* says(w, /plan\.md opened from the copy made \d+:59/)

        yield* w.press(role('link', 'the rest'))
        yield* says(w, 'Follow this link on your computer.')
      }),
    ),
  )

  it.effect('shows the source of a page and runs none of it', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        const source = '<script>alert(1)</script>'
        yield* w.press(role('link', 'the notes'))
        yield* w.tellFile({
          _tag: 'Saved',
          file: saved({
            name: 'page.html',
            kind: HomeGatewayFileKind.Text,
            mediaType: 'text/html',
            bytes: source.length,
            copyMadeAt: null,
          }),
        })
        yield* w.answer(w.take('readFile'), source)
        assert.deepStrictEqual(yield* w.texts(testId('file-text')), [source])
        yield* w.expect(Locator.inside(testId('file-screen'), Locator.tag('html-webview'))).toBeAbsent()
      }),
    ),
  )

  it.effect('names a file the person brought, and never its place in a cache', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        assert.deepStrictEqual(yield* w.texts(nth(testId('ask-file'), 3)), ['upload budget.pdf'])
        yield* w.press(role('link', 'upload'))
        assert.strictEqual(yield* w.screenHeader(), 'budget.pdf')
      }),
    ),
  )

  it.effect('goes on when the home is back, and asks before it opens a refused file again', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        yield* w.press(role('link', 'the run'))
        yield* w.tellFile({ _tag: 'Receiving', file: run, received: 1_300_000 })
        yield* w.tellFile({
          _tag: 'Failed',
          message: 'the connection to Mac dropped (close code 1006)',
          refused: false,
        })
        yield* w.home(personal).offline()
        yield* says(w, 'The connection to Mac dropped. The file goes on from here when it is back.')
        yield* w.expect(role('button', 'Try again')).toBeAbsent()
        assert.isFalse(w.openedLinks()[0]!.open)

        yield* w.home(personal).welcome(homeFilesApi)
        yield* w.online(personal)
        assert.deepStrictEqual(
          w.openedLinks().map(({ open }) => open),
          [false, true],
        )
        yield* w.tellFile({ _tag: 'Failed', message: 'run.mp4 is gone', refused: true })
        yield* says(w, 'run.mp4 is gone')
        yield* w.press(role('button', 'Try again'))
        assert.strictEqual(w.openedLinks().length, 3)

        yield* w.press(role('button', '‹ Back'))
        assert.isFalse(w.openedLinks()[2]!.open)
      }),
    ),
  )

  it.effect('says that an older home needs an update, and still opens a web page', () =>
    onPhone(
      (w) =>
        Effect.gen(function* () {
          yield* w.press(role('link', 'the run'))
          yield* says(w, 'attn on Mac is too old to open files on a phone. Update it to the latest attn.')
          assert.strictEqual(w.openedLinks().length, 0)
          yield* w.press(role('button', '‹ Back'))
          yield* w.press(role('link', 'site'))
          yield* w.expect(testId('file-screen')).toBeAbsent()
        }),
      { api: homeFilesApi - 1 },
    ),
  )

  it.effect('opens what an agent links in a chat, and shows a dropped file by its name', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        const chat = { ...session('s-1', 'Fix the gap', 'waiting', now - 60_000), kind: 'chat' as const }
        yield* w.home(personal).welcome(homeFilesApi)
        yield* w.home(personal).sessions([chat])
        yield* w.press(Locator.text('Fix the gap'))
        yield* w.showChat({
          status: { _tag: 'Live' },
          state: { status: 'idle' },
          rows: [
            {
              _tag: 'user',
              id: 'u',
              entry: 1,
              text: `Compare \`/home/v/.attn/file-cache/files/p-1/${hash}/budget.pdf\``,
            },
            {
              _tag: 'assistant',
              id: 'm-2',
              text: `Read \`/home/v/.attn/file-cache/files/p-1/${hash}/budget.pdf\`. Here is [the run](out/run.mp4) and ![the graph](graph.svg).`,
            },
          ],
          older: { more: false, reading: false },
          unfolded: new Map(),
          waiting: { calls: [], known: true },
        })
        yield* w.fire(testId('chat-feed'), 'layout', { layout: { x: 0, y: 0, width: 390, height: 2000 } })
        yield* w.fire(testId('chat-feed'), 'contentSizeChange', { width: 390, height: 2000 })
        yield* w.expect(Locator.text('Compare budget.pdf')).toExist()
        assert.isEmpty((yield* w.texts(testId('chat-feed'))).filter((text) => text.includes('file-cache')))

        const shownBy = { session_id: 's-1', entry_id: 'm-2' }
        yield* w.press(role('link', 'the run'))
        assert.deepStrictEqual(w.openedLinks().at(-1)!.link, { target: 'out/run.mp4', shownBy })
        yield* w.press(role('button', '‹ Back'))
        yield* w.press(role('link', 'the graph'))
        assert.deepStrictEqual(w.openedLinks().at(-1)!.link, { target: 'graph.svg', shownBy })
      }),
    ),
  )

  it.effect("opens the files of a seed's own folder", () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        const seed: GardenSeed = {
          id: 's-run',
          slug: 'run',
          title: 'Record the run',
          status: 'growing',
          tender: null,
          claimed: false,
          ready: false,
          plotId: null,
          waitsFor: [],
          progress: null,
          checks: null,
          stateChangedAt: now - 60_000,
          reason: null,
          wait: null,
        }
        yield* w.home(personal).welcome(homeFilesApi)
        yield* w.home(personal).sessions([])
        yield* w.home(personal).garden([seed])
        yield* w.press(role('tab', 'Garden'))
        yield* w.press(role('button', seed.title))
        yield* w.seedDetail(
          w.home(personal).request('seed_get', (command) => command['seed_id'] === seed.id),
          {
            seed,
            body: 'See [the run](run.mp4) and [the site](https://attn.codes).',
            bodyTooLarge: null,
            bodyDocJson: null,
            bodyDocSha256: null,
            bodyDocTooLarge: null,
            checks: [],
            children: [],
            log: [],
            logTotal: 0,
          },
        )
        yield* w.press(role('link', 'the run'))
        assert.deepStrictEqual(w.openedLinks().at(-1)!.link, {
          target: 'run.mp4',
          shownBy: { seed_id: 's-run' },
        })
      }),
    ),
  )

  it.effect('removes old files each time the app comes to the front', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        w.device.setAppState('background')
        yield* w.settle
        w.device.setAppState('active')
        yield* w.settle
        assert.deepStrictEqual(w.filesKeptFor(), [[personal.id]])
      }),
    ),
  )
})
