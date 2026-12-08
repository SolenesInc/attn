import { Locator, type TestHost } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import type { PhoneAsk } from 'attn-phone-core/asks/ask'
import { toBase64 } from 'attn-phone-core/bytes'
import { homeArtifactsApi } from 'attn-phone-core/link'
import { sha256 } from '@noble/hashes/sha2.js'
import { bytesToHex } from '@noble/hashes/utils.js'
import { Effect } from 'effect'
import { now, nth, personal, phone, role, testId, type World } from './world'

const policy = "default-src data: blob: 'unsafe-inline' 'unsafe-eval'; form-action 'none'; base-uri 'none'"
const artifactId = 'art-m0qake'

const boardAsk: PhoneAsk = {
  id: 'a-board',
  sessionId: 's1',
  subject: 'Which layout?',
  parts: [
    {
      markdown: `Both layouts are on [the board](attn://artifact/${artifactId}#b).`,
      question: null,
      amendedAt: null,
    },
    {
      markdown: null,
      amendedAt: null,
      question: {
        key: 'q1',
        kind: 'one',
        prompt: 'Which layout ships?',
        context: null,
        choices: [
          { label: 'Grid', description: null },
          { label: 'List', description: null },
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
}

const onPhone = <E>(body: (w: World) => Effect.Effect<void, E, TestHost.TestHost>, api = homeArtifactsApi) =>
  phone({ pairings: [personal] }, (w) =>
    Effect.gen(function* () {
      yield* w.home(personal).welcome(api)
      yield* w.online(personal)
      yield* w.home(personal).asks([boardAsk])
      yield* w.press(nth(testId('ask-entry'), 0))
      yield* body(w)
    }),
  )

const chunkBytes = 40 << 10

const serve = (
  w: World,
  html: string,
  {
    version,
    width = null,
    size,
    sha,
  }: {
    readonly version: number
    readonly width?: number | null
    readonly size?: number
    readonly sha?: string
  },
) =>
  Effect.gen(function* () {
    const bytes = new TextEncoder().encode(html)
    for (let offset = 0; offset < bytes.length; offset += chunkBytes) {
      const asked = w.home(personal).request('artifact_get', (command) => command['offset'] === offset)
      yield* w.replyTo(asked, {
        event: 'artifact_chunk',
        artifact_id: artifactId,
        version,
        offset,
        size: size ?? bytes.length,
        sha256: sha ?? bytesToHex(sha256(bytes)),
        ...(width === null ? {} : { width }),
        policy,
        data_base64: toBase64(bytes.subarray(offset, offset + chunkBytes)),
      })
    }
  })

const page = (w: World) =>
  Effect.map(
    w.prop(testId('artifact'), 'page'),
    (shown) => shown as { readonly html: string; readonly baseUrl: string },
  )

const asked = (w: World) => w.sent('artifact_get').map((sent) => sent.command)

describe('artifacts on the phone', () => {
  it.effect(
    "opens an ask's artifact fullscreen with the bytes the home sent, under the artifact policy, at its design width",
    () =>
      onPhone((w) =>
        Effect.gen(function* () {
          const board = `<!doctype html><html><head><meta name="viewport" content="width=device-width"></head><body><p>Grid and list</p><!--${'x'.repeat(50_000)}--></body></html>`
          yield* w.press(role('link', 'the board'))
          yield* w.expect(Locator.text('Loading the artifact…')).toExist()
          yield* serve(w, board, { version: 1, width: 1200 })
          assert.deepStrictEqual(asked(w), [
            { cmd: 'artifact_get', artifact_id: artifactId, offset: 0 },
            { cmd: 'artifact_get', artifact_id: artifactId, offset: chunkBytes, version: 1 },
          ])
          const shown = yield* page(w)
          assert.strictEqual(shown.baseUrl, `https://${artifactId}/`)
          assert.include(shown.html, `<meta http-equiv="Content-Security-Policy" content="${policy}">`)
          assert.include(shown.html, '<meta name="viewport" content="width=1200">')
          assert.notInclude(shown.html, 'width=device-width')
          assert.include(shown.html, `history.replaceState(null,'','#'+"b")`)
          assert.include(shown.html, '<p>Grid and list</p>')
          yield* w.expect(Locator.text('Version 1')).toExist()
          yield* w.expect(role('tab', 'Queue')).toBeAbsent()
          assert.deepStrictEqual(w.artifactWatches(), [`open ${artifactId}`])

          yield* w.press(role('button', 'Right arrow'))
          assert.match(w.injected().at(-1) ?? '', /"key":"ArrowRight","code":"ArrowRight"/)

          yield* w.press(role('button', 'Answer'))
          yield* w.press(role('radio', 'Grid'))
          assert.deepStrictEqual(w.sent('ask_answer').at(-1)?.command, {
            cmd: 'ask_answer',
            ask_id: 'a-board',
            answers: [{ key: 'q1', picked: ['Grid'] }],
            note: '',
          })

          yield* w.press(role('button', 'Done'))
          assert.deepStrictEqual(w.artifactWatches(), [`open ${artifactId}`, `close ${artifactId}`])
        }),
      ),
  )

  it.effect('keeps the version it opened and loads a newer one with one press, keeping the state', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        yield* w.press(role('link', 'the board'))
        yield* serve(w, '<!doctype html><p>first board</p>', { version: 1 })
        yield* w.home(personal).artifactChanged(artifactId, { version: 2, withdrawn: false })
        assert.include((yield* page(w)).html, 'first board')
        yield* w.press(role('button', 'New version 2'))
        assert.deepStrictEqual(asked(w).at(-1), {
          cmd: 'artifact_get',
          artifact_id: artifactId,
          offset: 0,
          version: 2,
        })
        yield* serve(w, '<!doctype html><p>second board</p>', { version: 2 })
        const shown = yield* page(w)
        assert.include(shown.html, 'second board')
        assert.include(shown.html, `history.replaceState(null,'','#'+"b")`)
        yield* w.expect(Locator.text('Version 2')).toExist()
        yield* w.expect(role('button', /New version/)).toBeAbsent()
      }),
    ),
  )

  it.effect(
    'shows an error in place of an artifact too large for the phone, damaged, refused or failing to load',
    () =>
      onPhone((w) =>
        Effect.gen(function* () {
          const failsInPlace = Effect.gen(function* () {
            yield* w.expect(testId('artifact-failure')).toExist()
            yield* w.expect(testId('artifact')).toBeAbsent()
            yield* w.press(role('button', 'Done'))
            yield* w.press(role('link', 'the board'))
          })
          yield* w.press(role('link', 'the board'))
          yield* serve(w, '<p>huge</p>', { version: 1, size: 13 << 20 })
          assert.strictEqual(asked(w).length, 1)
          yield* failsInPlace

          yield* serve(w, '<p>board</p>', { version: 1, sha: 'f'.repeat(64) })
          yield* failsInPlace

          yield* w.replyTo(w.home(personal).request('artifact_get'), {
            event: 'artifact_error',
            artifact_id: artifactId,
            message: 'the home refused',
          })
          yield* failsInPlace

          yield* serve(w, '<p>board</p>', { version: 1 })
          yield* w.fire(testId('artifact'), 'loadingError', { description: 'net::ERR_FAILED' })
          yield* w.expect(testId('artifact-failure')).toExist()
          yield* w.expect(testId('artifact')).toBeAbsent()
        }),
      ),
  )

  it.effect('loads again with Retry after the connection drops during a load', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        yield* w.press(role('link', 'the board'))
        yield* w.refuse(w.home(personal).request('artifact_get'), 'connection to Mac closed')
        yield* w.expect(testId('artifact-failure')).toExist()
        yield* w.press(role('button', 'Retry'))
        yield* serve(w, '<!doctype html><p>board</p>', { version: 1 })
        assert.include((yield* page(w)).html, '<p>board</p>')
      }),
    ),
  )

  it.effect('asks a home too old for artifacts for nothing and says to update it', () =>
    onPhone(
      (w) =>
        Effect.gen(function* () {
          yield* w.press(role('link', 'the board'))
          yield* w.expect(testId('artifact-failure')).toExist()
          assert.deepStrictEqual(asked(w), [])
        }),
      homeArtifactsApi - 1,
    ),
  )
})
