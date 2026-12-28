import { Locator, type TestHost } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import type { PhoneAsk } from 'attn-phone-core/asks/ask'
import { toBase64 } from 'attn-phone-core/bytes'
import { homeArtifactsApi } from 'attn-phone-core/link'
import { sha256 } from '@noble/hashes/sha2.js'
import { bytesToHex } from '@noble/hashes/utils.js'
import { Effect } from 'effect'
import { answeredScript, layerScript } from './artifactPage'
import { light } from './ui'
import { now, nth, personal, phone, role, testId, textbox, type World } from './world'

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
}

const headingAsk: PhoneAsk = {
  ...boardAsk,
  parts: [
    ...boardAsk.parts,
    {
      markdown: null,
      amendedAt: null,
      question: {
        key: 'q2',
        kind: 'text',
        prompt: 'What should the heading say?',
        context: null,
        choices: [],
        recommended: null,
        default: null,
        when: [],
        number: null,
      },
    },
  ],
}

const onPhone = <E>(
  body: (w: World) => Effect.Effect<void, E, TestHost.TestHost>,
  api = homeArtifactsApi,
  ask = boardAsk,
) =>
  phone({ pairings: [personal] }, (w) =>
    Effect.gen(function* () {
      yield* w.home(personal).welcome(api)
      yield* w.online(personal)
      yield* w.home(personal).asks([ask])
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

const nonceOf = (html: string) => /"nonce":"([0-9a-f]+)"/.exec(html)?.[1] ?? ''

const chips = {
  text: 'oma ×3',
  path: 'div.as > span.mchips > span.mchip',
  box: { x: 694, y: 380, width: 54, height: 18 },
  window: { width: 390, height: 760 },
}

const title = { ...chips, text: 'Machines', path: 'main > h1', box: { x: 16, y: 20, width: 200, height: 32 } }

const picked = (nonce: string, pick: object = chips) => JSON.stringify({ nonce, pick })

const openWithReceiver = (w: World, receiver: boolean | undefined) =>
  Effect.gen(function* () {
    yield* w.press(role('link', 'the board'))
    yield* serve(w, '<!doctype html><p>board</p>', { version: 1 })
    yield* w
      .home(personal)
      .artifactChanged(
        artifactId,
        receiver === undefined
          ? { version: 1, withdrawn: false }
          : { version: 1, withdrawn: false, receiver },
      )
    return nonceOf((yield* page(w)).html)
  })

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
          yield* w.expect(Locator.inside(testId('artifact-answer'), testId('ask-send'))).toExist()
          yield* w
            .expect(Locator.inside(testId('artifact-answer-questions'), testId('ask-send')))
            .toBeAbsent()
          yield* w.press(role('radio', 'Grid'))
          assert.deepStrictEqual(w.sent('ask_answer').at(-1)?.command, {
            cmd: 'ask_answer',
            ask_id: 'a-board',
            answers: [{ key: 'q1', picked: ['Grid'] }],
            note: '',
            artifacts_seen: [{ artifact_id: artifactId, version: 1 }],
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

  it.effect(
    'collects comments on what the user taps in a box attn draws, and sends them to the receiver as one batch',
    () =>
      onPhone((w) =>
        Effect.gen(function* () {
          const nonce = yield* openWithReceiver(w, true)
          assert.match(nonce, /^[0-9a-f]{32}$/)
          yield* w.press(role('button', 'Comment'))
          assert.strictEqual(w.injected().at(-1), layerScript('armed'))
          yield* w.expect(Locator.text('Tap the part of the artifact you want to comment on.')).toExist()

          yield* w.artifactPage(picked(nonce))
          yield* w.expect(Locator.text('On “oma ×3”')).toExist()
          assert.strictEqual(w.injected().at(-1), layerScript('marked'))
          yield* w.type(textbox('Comment'), 'what is the x2, x3 in the machines?')
          yield* w.press(role('button', 'Add'))
          assert.strictEqual(w.injected().at(-1), layerScript('armed'))
          yield* w.expect(Locator.text('1. On “oma ×3”: what is the x2, x3 in the machines?')).toExist()

          yield* w.artifactPage(picked(nonce, title))
          yield* w.type(textbox('Comment'), 'call them hosts')
          yield* w.press(role('button', 'Add'))
          yield* w.expect(Locator.text('2. On “Machines”: call them hosts')).toExist()
          yield* w.press(role('button', 'Remove comment 2'))
          yield* w.expect(Locator.text('2. On “Machines”: call them hosts')).toBeAbsent()
          yield* w.press(role('button', 'Hide'))
          assert.strictEqual(w.injected().at(-1), layerScript('off'))
          yield* w.press(role('button', 'Comment'))
          yield* w.expect(Locator.text('1. On “oma ×3”: what is the x2, x3 in the machines?')).toExist()

          yield* w.press(role('button', 'Send 1 comment'))
          assert.strictEqual(w.injected().at(-1), layerScript('held'))
          yield* w.artifactPage(picked(nonce, title))
          yield* w.expect(testId('comment-picked')).toBeAbsent()
          const sent = w.home(personal).request('artifact_comment')
          assert.deepStrictEqual(sent.command, {
            cmd: 'artifact_comment',
            artifact_id: artifactId,
            window: { width: 390, height: 760 },
            comments: [
              {
                version: 1,
                text: 'oma ×3',
                path: 'div.as > span.mchips > span.mchip',
                box: { x: 694, y: 380, width: 54, height: 18 },
                words: 'what is the x2, x3 in the machines?',
              },
            ],
          })
          yield* w.replyTo(sent, {
            event: 'artifact_comment_result',
            artifact_id: artifactId,
            error: 'the session that published this artifact has ended',
          })
          yield* w.expect(Locator.text('the session that published this artifact has ended')).toExist()
          yield* w.expect(Locator.text('1. On “oma ×3”: what is the x2, x3 in the machines?')).toExist()
          assert.strictEqual(w.injected().at(-1), layerScript('armed'))

          yield* w.press(role('button', 'Send 1 comment'))
          yield* w.replyTo(w.home(personal).request('artifact_comment'), {
            event: 'artifact_comment_result',
            artifact_id: artifactId,
          })
          yield* w.expect(testId('artifact-comments')).toBeAbsent()
          assert.strictEqual(w.injected().at(-1), layerScript('off'))
          assert.deepStrictEqual(yield* w.texts(testId('comments-sent')), ['Sent 1 comment.'])
          yield* w.press(role('button', 'Comment'))
          yield* w.expect(testId('comment')).toBeAbsent()
          yield* w.expect(testId('comments-sent')).toBeAbsent()
        }),
      ),
  )

  it.effect('sends each comment with the version it was picked on, though a newer one loads mid-batch', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        const first = yield* openWithReceiver(w, true)
        yield* w.press(role('button', 'Comment'))
        yield* w.artifactPage(picked(first))
        yield* w.type(textbox('Comment'), 'what is the x2, x3 in the machines?')
        yield* w.press(role('button', 'Add'))
        yield* w.expect(Locator.text('1. On “oma ×3”: what is the x2, x3 in the machines?')).toExist()

        yield* w.home(personal).artifactChanged(artifactId, { version: 2, withdrawn: false, receiver: true })
        yield* w.press(role('button', 'New version 2'))
        yield* serve(w, '<!doctype html><p>second board</p>', { version: 2 })
        yield* w.fire(testId('artifact'), 'loadingFinish', {})
        yield* w.artifactPage(picked(nonceOf((yield* page(w)).html), title))
        yield* w.type(textbox('Comment'), 'call them hosts')
        yield* w.press(role('button', 'Add'))
        yield* w.expect(Locator.text('1. On “oma ×3” (v1): what is the x2, x3 in the machines?')).toExist()
        yield* w.expect(Locator.text('2. On “Machines” (v2): call them hosts')).toExist()

        yield* w.press(role('button', 'Send 2 comments'))
        const sent = w.home(personal).request('artifact_comment').command
        assert.notProperty(sent, 'version')
        assert.deepStrictEqual(
          (sent['comments'] as ReadonlyArray<{ readonly version: number; readonly words: string }>).map(
            ({ version, words }) => [version, words],
          ),
          [
            [1, 'what is the x2, x3 in the machines?'],
            [2, 'call them hosts'],
          ],
        )
      }),
    ),
  )

  it.effect(
    'tells the home which version of the artifact the user last saw, after the screen closed and the agent published another',
    () =>
      onPhone((w) =>
        Effect.gen(function* () {
          yield* openWithReceiver(w, undefined)
          yield* w.home(personal).artifactChanged(artifactId, { version: 2, withdrawn: false })
          yield* w.press(role('button', 'New version 2'))
          yield* serve(w, '<!doctype html><p>second board</p>', { version: 2 })
          yield* w.expect(Locator.text('Version 2')).toExist()
          yield* w.home(personal).artifactChanged(artifactId, { version: 3, withdrawn: false })
          yield* w.expect(role('button', 'New version 3')).toExist()

          yield* w.press(role('button', 'Done'))
          yield* w.press(role('radio', 'Grid'))
          assert.deepStrictEqual(w.sent('ask_answer').at(-1)?.command, {
            cmd: 'ask_answer',
            ask_id: 'a-board',
            answers: [{ key: 'q1', picked: ['Grid'] }],
            note: '',
            artifacts_seen: [{ artifact_id: artifactId, version: 2 }],
          })
        }),
      ),
  )

  it.effect('names no artifact in the answer of a user who opened none', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        yield* w.press(role('radio', 'Grid'))
        assert.deepStrictEqual(w.sent('ask_answer').at(-1)?.command, {
          cmd: 'ask_answer',
          ask_id: 'a-board',
          answers: [{ key: 'q1', picked: ['Grid'] }],
          note: '',
        })
      }),
    ),
  )

  it.effect('offers comments only while the home says they have a receiver', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        yield* openWithReceiver(w, undefined)
        yield* w.expect(role('button', 'Comment')).toBeAbsent()
        yield* w.home(personal).artifactChanged(artifactId, { version: 1, withdrawn: false, receiver: false })
        yield* w.expect(role('button', 'Comment')).toBeAbsent()
        yield* w.home(personal).artifactChanged(artifactId, { version: 1, withdrawn: false, receiver: true })
        yield* w.press(role('button', 'Comment'))
        yield* w.expect(testId('artifact-comments')).toExist()
        yield* w.home(personal).artifactChanged(artifactId, { version: 1, withdrawn: false, receiver: false })
        yield* w.expect(testId('artifact-comments')).toBeAbsent()
        yield* w.expect(role('button', 'Comment')).toBeAbsent()
        assert.strictEqual(w.injected().at(-1), layerScript('off'))
      }),
    ),
  )

  it.effect("takes a pick only in comment mode, carrying the nonce of the page's current load", () =>
    onPhone((w) =>
      Effect.gen(function* () {
        const first = yield* openWithReceiver(w, true)
        yield* w.artifactPage(picked(first))
        yield* w.press(role('button', 'Comment'))
        yield* w.expect(testId('comment-picked')).toBeAbsent()

        yield* w.artifactPage(JSON.stringify({ pick: chips }))
        yield* w.artifactPage(picked('0'.repeat(32)))
        yield* w.expect(testId('comment-picked')).toBeAbsent()

        yield* w.home(personal).artifactChanged(artifactId, { version: 2, withdrawn: false, receiver: true })
        yield* w.press(role('button', 'New version 2'))
        yield* serve(w, '<!doctype html><p>second board</p>', { version: 2 })
        const second = nonceOf((yield* page(w)).html)
        assert.notStrictEqual(second, first)
        yield* w.fire(testId('artifact'), 'loadingFinish', {})
        assert.strictEqual(w.injected().at(-1), layerScript('armed'))
        yield* w.artifactPage(picked(first))
        yield* w.expect(testId('comment-picked')).toBeAbsent()

        yield* w.artifactPage(picked(second))
        yield* w.expect(Locator.text('On “oma ×3”')).toExist()
      }),
    ),
  )

  it.effect('moves the comment being written, with its words, to the next thing the user taps', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        const nonce = yield* openWithReceiver(w, true)
        yield* w.press(role('button', 'Comment'))
        yield* w.artifactPage(picked(nonce))
        yield* w.type(textbox('Comment'), 'make it bigger')
        yield* w.artifactPage(picked(nonce, title))
        yield* w.expect(Locator.text('On “Machines”')).toExist()
        yield* w.expect(Locator.text('On “oma ×3”')).toBeAbsent()
        assert.strictEqual(w.injected().at(-1), layerScript('marked'))
        yield* w.press(role('button', 'Add'))
        yield* w.expect(Locator.text('1. On “Machines”: make it bigger')).toExist()
      }),
    ),
  )

  it.effect(
    'drops the comment being written when the user leaves comment mode, and keeps those gathered',
    () =>
      onPhone((w) =>
        Effect.gen(function* () {
          const nonce = yield* openWithReceiver(w, true)
          yield* w.press(role('button', 'Comment'))
          yield* w.artifactPage(picked(nonce))
          yield* w.type(textbox('Comment'), 'what is the x2?')
          yield* w.press(role('button', 'Add'))
          yield* w.artifactPage(picked(nonce, title))
          yield* w.type(textbox('Comment'), 'smaller')
          yield* w.press(role('button', 'Hide'))
          assert.strictEqual(w.injected().at(-1), layerScript('off'))

          yield* w.press(role('button', 'Comment'))
          assert.strictEqual(w.injected().at(-1), layerScript('armed'))
          yield* w.expect(testId('comment-picked')).toBeAbsent()
          yield* w.expect(Locator.text('Tap the part of the artifact you want to comment on.')).toExist()
          yield* w.expect(Locator.text('1. On “oma ×3”: what is the x2?')).toExist()
          yield* w.artifactPage(picked(nonce, title))
          assert.strictEqual(yield* w.prop(textbox('Comment'), 'value'), '')
        }),
      ),
  )

  it.effect('sends the comment being written with those gathered when the user taps Send', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        const nonce = yield* openWithReceiver(w, true)
        yield* w.press(role('button', 'Comment'))
        yield* w.artifactPage(picked(nonce))
        yield* w.type(textbox('Comment'), 'what is the x2?')
        yield* w.expect(role('button', 'Send 1 comment')).toExist()
        yield* w.press(role('button', 'Add'))
        yield* w.artifactPage(picked(nonce, title))
        yield* w.type(textbox('Comment'), 'smaller')

        yield* w.press(role('button', 'Send 2 comments'))
        const sent = w.home(personal).request('artifact_comment')
        assert.deepStrictEqual(
          (sent.command['comments'] as ReadonlyArray<{ readonly text: string; readonly words: string }>).map(
            ({ text, words }) => [text, words],
          ),
          [
            ['oma ×3', 'what is the x2?'],
            ['Machines', 'smaller'],
          ],
        )
        yield* w.replyTo(sent, {
          event: 'artifact_comment_result',
          artifact_id: artifactId,
          error: 'the session that published this artifact has ended',
        })
        yield* w.expect(Locator.text('2. On “Machines”: smaller')).toExist()
        yield* w.expect(testId('comment-picked')).toBeAbsent()
      }),
    ),
  )

  it.effect('keeps the comment box above the keyboard', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        const nonce = yield* openWithReceiver(w, true)
        yield* w.press(role('button', 'Comment'))
        yield* w.artifactPage(picked(nonce))
        w.device.showKeyboard(300)
        yield* w.settle
        assert.strictEqual(yield* w.prop(testId('artifact-screen'), 'paddingBottom'), 300)
      }),
    ),
  )
})

const proposes = (w: World, nonce: string, id: number, answer: object) =>
  Effect.gen(function* () {
    yield* w.artifactPage(JSON.stringify({ nonce, answer: { id, ...answer } }))
    return w.injected().at(-1)
  })

const checkedIn = (w: World, locator: Locator.Locator) =>
  Effect.map(
    w.prop(locator, 'accessibilityState'),
    (state) => (state as { readonly checked?: boolean } | undefined)?.checked,
  )

describe('an answer an artifact proposes on the phone', () => {
  it.effect(
    'shows as a chip; only a tap on it opens the answer sheet, filled in and marked proposed, and only Send sends',
    () =>
      onPhone((w) =>
        Effect.gen(function* () {
          const nonce = yield* openWithReceiver(w, undefined)
          assert.strictEqual(
            yield* proposes(w, nonce, 1, { question: 'q1', choice: 'List' }),
            answeredScript(1, null),
          )
          yield* w.expect(role('button', 'Proposed answer: List ›')).toExist()
          assert.strictEqual(
            yield* proposes(w, nonce, 2, { question: 'q1', choice: 'Grid' }),
            answeredScript(2, null),
          )
          yield* w.expect(role('button', 'Proposed answer: Grid ›')).toExist()
          assert.strictEqual(yield* w.prop(testId('artifact-proposal'), 'backgroundColor'), light.waiting)
          yield* w.expect(testId('artifact-answer')).toBeAbsent()
          assert.deepStrictEqual(w.sent('ask_answer'), [])

          yield* w.press(role('button', 'Proposed answer: Grid ›'))
          yield* w.expect(testId('artifact-answer')).toExist()
          assert.isTrue(yield* checkedIn(w, role('radio', 'Grid')))
          yield* w.expect(testId('ask-proposed')).toExist()
          yield* w.expect(testId('artifact-proposal')).toBeAbsent()
          assert.deepStrictEqual(w.sent('ask_answer'), [])

          yield* w.press(testId('ask-send'))
          assert.deepStrictEqual(w.sent('ask_answer').at(-1)?.command, {
            cmd: 'ask_answer',
            ask_id: 'a-board',
            answers: [{ key: 'q1', picked: ['Grid'], artifact: { artifact_id: artifactId, version: 1 } }],
            note: '',
            artifacts_seen: [{ artifact_id: artifactId, version: 1 }],
          })
        }),
      ),
  )

  it.effect("never replaces the user's own answer, and taking it keeps theirs to restore", () =>
    onPhone(
      (w) =>
        Effect.gen(function* () {
          const nonce = yield* openWithReceiver(w, undefined)
          yield* w.press(role('button', 'Answer'))
          yield* w.press(role('radio', 'Grid'))
          yield* w.type(textbox('What should the heading say?'), 'Pick one')
          yield* proposes(w, nonce, 1, { question: 'q1', choice: 'List' })
          assert.isTrue(yield* checkedIn(w, role('radio', 'Grid')))
          yield* w.expect(role('button', 'The page proposes List: take it')).toExist()

          yield* w.press(role('button', 'Hide'))
          yield* w.press(role('button', 'Proposed answer: List ›'))
          yield* w.expect(testId('artifact-answer')).toExist()
          assert.isTrue(yield* checkedIn(w, role('radio', 'Grid')), 'the chip does not replace their pick')
          yield* w.press(role('button', 'The page proposes List: take it'))
          assert.isTrue(yield* checkedIn(w, role('radio', 'List')))
          yield* w.expect(testId('ask-proposed')).toExist()

          yield* w.press(role('button', 'Restore your answer: Grid'))
          assert.isTrue(yield* checkedIn(w, role('radio', 'Grid')))
          yield* w.expect(testId('ask-restore')).toBeAbsent()
          yield* w.press(role('button', 'The page proposes List: take it'))

          yield* proposes(w, nonce, 2, { question: 'q2', text: 'Two layouts' })
          assert.strictEqual(yield* w.prop(textbox('What should the heading say?'), 'value'), 'Pick one')
          yield* w.press(testId('ask-send'))
          assert.deepStrictEqual(w.sent('ask_answer').at(-1)?.command, {
            cmd: 'ask_answer',
            ask_id: 'a-board',
            answers: [
              { key: 'q1', picked: ['List'], artifact: { artifact_id: artifactId, version: 1 } },
              { key: 'q2', picked: [], text: 'Pick one' },
            ],
            note: '',
            artifacts_seen: [{ artifact_id: artifactId, version: 1 }],
          })
        }),
      homeArtifactsApi,
      headingAsk,
    ),
  )

  it.effect("offers nothing to take when the user's own answer already holds the proposal", () =>
    onPhone(
      (w) =>
        Effect.gen(function* () {
          const nonce = yield* openWithReceiver(w, undefined)
          yield* w.press(role('button', 'Answer'))
          yield* w.press(role('radio', 'List'))
          yield* w.type(textbox('What should the heading say?'), 'Two layouts')
          yield* proposes(w, nonce, 1, { question: 'q1', choice: 'List' })
          yield* proposes(w, nonce, 2, { question: 'q2', text: 'Two layouts' })
          yield* w.expect(testId('ask-proposal')).toBeAbsent()
          yield* w.press(role('button', 'Hide'))
          yield* w.expect(testId('artifact-proposal')).toBeAbsent()
        }),
      homeArtifactsApi,
      headingAsk,
    ),
  )

  it.effect('sends a choice the user picks themselves as theirs, though the page proposed it', () =>
    onPhone(
      (w) =>
        Effect.gen(function* () {
          const nonce = yield* openWithReceiver(w, undefined)
          yield* proposes(w, nonce, 1, { question: 'q1', choice: 'List' })
          yield* w.press(role('button', 'Proposed answer: List ›'))
          yield* w.press(role('radio', 'Grid'))
          yield* w.press(role('radio', 'List'))
          yield* w.expect(testId('ask-proposed')).toBeAbsent()
          yield* w.press(testId('ask-send'))
          assert.deepStrictEqual(w.sent('ask_answer').at(-1)?.command, {
            cmd: 'ask_answer',
            ask_id: 'a-board',
            answers: [{ key: 'q1', picked: ['List'] }],
            note: '',
            artifacts_seen: [{ artifact_id: artifactId, version: 1 }],
          })
        }),
      homeArtifactsApi,
      headingAsk,
    ),
  )

  it.effect("belongs to the page's load that proposed it and goes with that load", () =>
    onPhone((w) =>
      Effect.gen(function* () {
        const first = yield* openWithReceiver(w, undefined)
        yield* proposes(w, first, 1, { question: 'q1', choice: 'List' })
        yield* w.expect(testId('artifact-proposal')).toExist()

        yield* w.home(personal).artifactChanged(artifactId, { version: 2, withdrawn: false })
        yield* w.press(role('button', 'New version 2'))
        yield* serve(w, '<!doctype html><p>second board</p>', { version: 2 })
        const second = nonceOf((yield* page(w)).html)
        yield* w.expect(testId('artifact-proposal')).toBeAbsent()
        const injected = w.injected().length
        yield* w.artifactPage(
          JSON.stringify({ nonce: first, answer: { id: 2, question: 'q1', choice: 'Grid' } }),
        )
        assert.strictEqual(w.injected().length, injected, 'a load no longer shown hears nothing back')
        yield* w.expect(testId('artifact-proposal')).toBeAbsent()

        assert.strictEqual(
          yield* proposes(w, second, 1, { question: 'q1', choice: 'Grid' }),
          answeredScript(1, null),
        )
        yield* w.press(role('button', 'Proposed answer: Grid ›'))
        yield* w.press(testId('ask-send'))
        assert.deepStrictEqual(w.sent('ask_answer').at(-1)?.command, {
          cmd: 'ask_answer',
          ask_id: 'a-board',
          answers: [{ key: 'q1', picked: ['Grid'], artifact: { artifact_id: artifactId, version: 2 } }],
          note: '',
          artifacts_seen: [{ artifact_id: artifactId, version: 2 }],
        })
      }),
    ),
  )

  it.effect('refuses what the answer sheet cannot take, telling the page why', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        const nonce = yield* openWithReceiver(w, undefined)
        assert.strictEqual(
          yield* proposes(w, nonce, 1, { question: 'q9', choice: 'Grid' }),
          answeredScript(1, 'the ask has no question "q9"; its questions are "q1"'),
        )
        assert.strictEqual(
          yield* proposes(w, nonce, 2, { question: 'q1', choice: 'Table' }),
          answeredScript(2, 'question q1 has no choice "Table"; its choices are "Grid", "List"'),
        )
        assert.strictEqual(
          yield* proposes(w, nonce, 3, { question: 'q1', text: 'Grid' }),
          answeredScript(3, 'question q1 takes a choice: pass choice'),
        )
        assert.strictEqual(
          yield* proposes(w, nonce, 4, { question: 'q1' }),
          answeredScript(4, 'window.attn.answer takes {question, choice} or {question, text}, each a string'),
        )
        yield* w.expect(testId('artifact-proposal')).toBeAbsent()
        yield* w.expect(testId('artifact-answer')).toBeAbsent()

        yield* w.home(personal).asks([{ ...boardAsk, tooLarge: { bytes: 300_000, limit: 262_144 } }])
        assert.strictEqual(
          yield* proposes(w, nonce, 5, { question: 'q1', choice: 'Grid' }),
          answeredScript(5, 'the ask this page was opened from is too large to answer on the phone'),
        )
        yield* w.expect(testId('artifact-proposal')).toBeAbsent()
      }),
    ),
  )
})
