import { Locator, type TestHost } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import type { PhoneAsk } from 'attn-phone-core/asks/ask'
import { toBase64 } from 'attn-phone-core/bytes'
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

const onPhone = <E>(body: (w: World) => Effect.Effect<void, E, TestHost.TestHost>) =>
  phone({ pairings: [personal] }, (w) =>
    Effect.gen(function* () {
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
  }: { readonly version: number; readonly width?: number | null; readonly size?: number },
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
        sha256: 'not checked',
        states: ['a', 'b'],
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
          assert.strictEqual(
            shown.html,
            `<!doctype html><meta http-equiv="Content-Security-Policy" content="${policy}"><meta name="viewport" content="width=1200"><script>history.replaceState(null,'','#'+"b")</script>` +
              board
                .slice('<!doctype html>'.length)
                .replace('<meta name="viewport" content="width=device-width">', ''),
          )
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

  it.effect('shows an error in place of an artifact too large for the phone or one that fails to load', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        yield* w.press(role('link', 'the board'))
        yield* serve(w, '<p>huge</p>', { version: 1, size: 13 << 20 })
        yield* w
          .expect(
            Locator.text(
              'This artifact holds 13.0 MiB, and the phone shows at most 12.0 MiB. Open it in attn on your computer.',
            ),
          )
          .toExist()
        yield* w.expect(testId('artifact')).toBeAbsent()
        assert.strictEqual(asked(w).length, 1)
        yield* w.press(role('button', 'Done'))

        yield* w.press(role('link', 'the board'))
        yield* serve(w, '<p>board</p>', { version: 1 })
        yield* w.fire(testId('artifact'), 'loadingError', { description: 'net::ERR_FAILED' })
        yield* w.expect(testId('artifact')).toBeAbsent()
        yield* w.expect(Locator.text('The artifact did not load: net::ERR_FAILED')).toExist()
      }),
    ),
  )

  it.effect('names the setting when the home has artifacts off', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        const off =
          'Artifacts are off. Turn them on in Settings → Experimental → Artifacts (artifacts_enabled)'
        yield* w.press(role('link', 'the board'))
        yield* w.replyTo(w.home(personal).request('artifact_get'), {
          event: 'artifact_error',
          artifact_id: artifactId,
          message: off,
        })
        yield* w.expect(Locator.text(off)).toExist()
      }),
    ),
  )
})
