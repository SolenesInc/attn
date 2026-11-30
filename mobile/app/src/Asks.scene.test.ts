import { Locator, Scene } from '@effect/ui/testing'
import { Linking } from '@effect/ui-native/kit'
import { assert, describe, it } from '@effect/vitest'
import type { Part, PhoneAsk, Question } from 'attn-phone-core/asks/ask'
import type { Pairing } from 'attn-phone-core/pairing'
import { Effect, Result } from 'effect'
import {
  AppMessage,
  AppNoDeps,
  CopyText,
  GetAskSeedMentions,
  GetSeed,
  LoadImage,
  SendAnswer,
  imageKey,
  type AppModel,
  notificationTaps,
} from './App'
import {
  link,
  linux,
  now,
  nth,
  online,
  personal,
  press,
  role,
  testId,
  textbox,
  texts,
  type,
  type S,
} from './scenes'

const choiceQuestion: Question = {
  key: 'q1',
  kind: 'one',
  prompt: 'Which store should keep the cache?',
  context: null,
  choices: [
    { label: 'Postgres', description: 'already deployed' },
    { label: 'Redis', description: 'one more service' },
  ],
  recommended: 'Postgres',
  default: null,
}

const ask = (
  id: string,
  minutesAgo: number,
  parts: ReadonlyArray<Omit<Part, 'amendedAt'> & { readonly amendedAt?: number }>,
  subject = 'Which store?',
): PhoneAsk => ({
  id,
  sessionId: 's1',
  subject,
  parts: parts.map((part) => ({ amendedAt: null, ...part })),
  createdAt: now - minutesAgo * 60_000,
  seedSlug: 'cache-store',
  seedTitle: 'Cache store',
  crewMember: null,
  chief: false,
  stranded: false,
  re: null,
  reply: null,
  tooLarge: null,
  files: [],
  commands: [],
  runsAt: null,
})

const diagram = 'graph TD\n  A-->B'
const storeAsk = ask('a-store', 5, [
  {
    markdown: `Deploys empty the cache.\n\n![the board](shots/board.png)\n\n\`\`\`mermaid\n${diagram}\n\`\`\``,
    question: null,
  },
  { markdown: null, question: choiceQuestion },
])

const board = 'data:image/png;base64,Ym9hcmQ='
const renderedSvg = '<svg viewBox="0 0 120 60" data-diagram="1"></svg>'

const arrive = (s: S, pairing: Pairing, asks: ReadonlyArray<PhoneAsk>) =>
  s.subscription(link(pairing), AppMessage.ReceivedAsks({ pairingId: pairing.id, asks }))

const loadImage = (s: S, askId: string, src: string, url: string) =>
  s.resolve(
    LoadImage.make({ pairingId: personal.id, askId, src }),
    AppMessage.SucceededLoadImage({ key: imageKey(personal.id, askId, src), url }),
  )

const renderDiagram = (s: S, answer: { readonly svg: string } | { readonly error: string }) =>
  s.fire(testId('diagram-renderer'), 'message', { data: JSON.stringify(answer) })

const loadStoreVisuals = (s: S) => {
  loadImage(s, 'a-store', 'shots/board.png', board)
  return renderDiagram(s, { svg: renderedSvg })
}

const openFirstAsk = (s: S) => press(s, nth(testId('ask-entry'), 0))

const sent = (pairingId: string, askId: string) => AppMessage.SucceededSendAnswer({ pairingId, askId })

const prop = (s: S, locator: Locator.Locator, name: string) => s.all(locator)[0]?.props?.[name]

const imageSource = (s: S, alt: string) => prop(s, role('image', alt), 'source')

const checked = (s: S, locator: Locator.Locator) =>
  (prop(s, locator, 'accessibilityState') as { readonly checked?: boolean } | undefined)?.checked

const scene = (model: AppModel) =>
  Effect.gen(function* () {
    const s = yield* Scene.make(AppNoDeps, {})
    return s.given(model)
  })

describe('asks on the phone', () => {
  it.effect('renders the diagrams of every ask one at a time', () =>
    Effect.gen(function* () {
      const s = yield* scene(online(personal))
      const first = ask('a-first', 2, [
        { markdown: '```mermaid\ngraph TD\n  A-->B\n```', question: null },
        { markdown: null, question: choiceQuestion },
      ])
      const second = ask('a-second', 1, [
        { markdown: '```mermaid\ngraph TD\n  C-->D\n```', question: null },
        { markdown: null, question: choiceQuestion },
      ])
      arrive(s, personal, [first, second])
      assert.strictEqual(s.all(testId('diagram-renderer')).length, 1)
      renderDiagram(s, { svg: '<svg viewBox="0 0 10 10"></svg>' })
      assert.strictEqual(s.all(testId('diagram-renderer')).length, 1)
      renderDiagram(s, { svg: '<svg viewBox="0 0 20 10"></svg>' })
      s.expect(testId('diagram-renderer')).toBeAbsent()
      openFirstAsk(s)
      s.expect(testId('ask-diagram')).toExist()
      press(s, role('button', '‹ Queue'))
      press(s, nth(testId('ask-entry'), 1))
      s.expect(testId('ask-diagram')).toExist()
    }),
  )

  it.effect('shows raw HTML without an image as its text', () =>
    Effect.gen(function* () {
      const s = yield* scene(online(personal))
      const raw = ask('a-raw', 1, [
        { markdown: 'Before.\n\n<div>hello</div>\n\nAfter.', question: null },
        { markdown: null, question: choiceQuestion },
      ])
      arrive(s, personal, [raw])
      openFirstAsk(s)
      s.expect(Locator.text('<div>hello</div>')).toExist()
    }),
  )

  it.effect('opens the ask a tapped notification names, from any screen', () =>
    Effect.gen(function* () {
      const s = yield* scene({ ...online(personal), screen: 'pairings' })
      const plain = ask('a-plain', 1, [{ markdown: null, question: choiceQuestion }])
      arrive(s, personal, [plain])
      s.subscription(
        notificationTaps.key,
        AppMessage.TappedNotification({ pairingId: personal.id, sessionId: 's1', askId: plain.id }),
      )
      s.expect(role('button', '‹ Queue')).toExist()
      s.expect(testId('ask-send')).toExist()
    }),
  )

  it.effect('opens a mentioned seed and returns to the unfinished ask', () =>
    Effect.gen(function* () {
      const start = online(personal)
      const s = yield* scene({ ...start, homes: start.homes.map((home) => ({ ...home, api: 9 })) })
      const linked = ask('a-linked', 1, [
        { markdown: 'Read old-work and `old-work`.', question: null },
        { markdown: null, question: choiceQuestion },
      ])
      const mentions = [{ text: 'old-work', seed_id: 's-abcdef' }]
      const mentioned = (version: number, found: typeof mentions) =>
        s.resolve(
          GetAskSeedMentions.make({ pairingId: personal.id, askId: linked.id, version }),
          AppMessage.SucceededGetAskSeedMentions({
            pairingId: personal.id,
            askId: linked.id,
            version,
            mentions: found,
          }),
        )
      arrive(s, personal, [linked])
      openFirstAsk(s)
      mentioned(1, mentions)
      type(s, textbox('Note'), 'Keep my draft')
      press(s, role('button', 'old-work')).resolve(
        GetSeed.make({ pairingId: personal.id, seedId: 's-abcdef' }),
        AppMessage.FailedGetSeed({ pairingId: personal.id, seedId: 's-abcdef', message: 'Unavailable' }),
      )
      press(s, role('button', '‹ Ask'))
      mentioned(2, mentions)
      assert.strictEqual(prop(s, textbox('Note'), 'value'), 'Keep my draft')
      s.subscription(link(personal), AppMessage.ReceivedGarden({ pairingId: personal.id, seeds: [] }))
      mentioned(3, [])
      s.expect(role('button', 'old-work')).toBeAbsent()
    }),
  )

  it.effect(
    'shows each shell command with Copy and the machine and folder it runs in, and copies its text',
    () =>
      Effect.gen(function* () {
        const s = yield* scene(online(personal))
        const checks = {
          ...ask('a-checks', 1, [
            {
              markdown:
                'Run the checks:\n\n```sh far:/srv/shop\nmake check\n```\n\nThen:\n\n```bash\nls -la\n```\n\n```json\n{}\n```',
              question: null,
            },
            { markdown: null, question: choiceQuestion },
          ]),
          commands: [{ text: 'far:/srv/shop', machine: 'far', path: '/srv/shop' }],
          runsAt: { machine: 'far', path: '/far/agent' },
        }
        arrive(s, personal, [checks])
        openFirstAsk(s)
        assert.deepStrictEqual(texts(s, testId('ask-command-place')), ['far · /srv/shop', 'far · /far/agent'])
        s.expect(testId('ask-command')).toHaveCount(2)
        press(s, nth(role('button', 'Copy'), 0))
          .expectExact(CopyText.make({ text: 'make check' }))
          .resolve(CopyText, AppMessage.SucceededCopyText({ text: 'make check' }))
        assert.deepStrictEqual(texts(s, role('button', 'Copy')), ['Copied', 'Copy'])
        press(s, nth(role('button', 'Copy'), -1)).resolve(
          CopyText.make({ text: 'ls -la' }),
          AppMessage.FailedCopyText({ text: 'ls -la', message: 'Write permission denied.' }),
        )
        assert.deepStrictEqual(texts(s, role('button', 'Copy')), ['Copy', 'Copy'])
        s.expect(testId('ask-command-copy-error')).toHaveText('Not copied: Write permission denied.')
        press(s, role('button', '‹ Queue'))
        openFirstAsk(s)
        s.expect(testId('ask-command-copy-error')).toBeAbsent()
      }),
  )

  it.effect(
    'uses the first fence token as the command address, falls back to runsAt, and omits an empty machine name',
    () =>
      Effect.gen(function* () {
        const s = yield* scene(online(personal))
        const checks = {
          ...ask('a-meta', 1, [
            {
              markdown:
                'See [the plan](notes/plan.md).\n\n```sh far:/srv/shop title="check"\nmake check\n```\n\n```sh title="deploy"\n./deploy.sh\n```\n\n```bash local:/tmp/app\npwd\n```',
              question: null,
            },
            { markdown: null, question: choiceQuestion },
          ]),
          files: [{ text: 'notes/plan.md', machine: '', path: '/srv/shop/notes/plan.md' }],
          commands: [
            { text: 'far:/srv/shop', machine: 'far', path: '/srv/shop' },
            { text: 'local:/tmp/app', machine: '', path: '/tmp/app' },
          ],
          runsAt: { machine: 'far', path: '/far/agent' },
        }
        arrive(s, personal, [checks])
        openFirstAsk(s)
        s.expect(testId('ask-file')).toHaveText('the plan /srv/shop/notes/plan.md')
        assert.deepStrictEqual(texts(s, testId('ask-command-place')), [
          'far · /srv/shop',
          'far · /far/agent',
          '/tmp/app',
        ])
      }),
  )

  it.effect('shows a link to a file as the machine and the path the home placed it at, not as a link', () =>
    Effect.gen(function* () {
      const s = yield* scene(online(personal))
      const planned = {
        ...ask('a-plan', 1, [
          {
            markdown: 'Read [the plan](notes/plan.md) first, then [the guide](https://example.com/guide).',
            question: null,
          },
          { markdown: null, question: choiceQuestion },
        ]),
        files: [{ text: 'notes/plan.md', machine: 'far', path: '/far/shop/notes/plan.md' }],
      }
      arrive(s, personal, [planned])
      openFirstAsk(s)
      s.expect(testId('ask-file')).toHaveText('the plan far · /far/shop/notes/plan.md')
      s.expect(role('link', 'the plan')).toBeAbsent()
      assert.strictEqual(prop(s, role('link', 'the guide'), 'accessibilityHint'), 'https://example.com/guide')
    }),
  )

  it.effect(
    'shows the inline markdown of a subject, a prompt and its choices, and a link opens without picking',
    () =>
      Effect.gen(function* () {
        const s = yield* scene(online(personal))
        const device = 'https://auth.openai.com/codex/device'
        const guide = 'https://example.com/guide'
        const signIn: Question = {
          ...choiceQuestion,
          prompt: `Open ${device} and enter the code **Z5RI-IDLV2**, then answer here.`,
          choices: [
            { label: '**Signed in**', description: `see [the guide](${guide})` },
            { label: 'Run `attn retry`', description: null },
          ],
          recommended: null,
        }
        arrive(s, personal, [ask('a-sign', 1, [{ markdown: null, question: signIn }], 'Sign in to *Sigma*')])
        assert.include(texts(s, testId('ask-entry'))[0], 'Sign in to Sigma')
        openFirstAsk(s)
        s.expect(role('header', 'Sign in to Sigma')).toExist()
        assert.strictEqual(prop(s, role('link', device), 'accessibilityHint'), device)
        assert.strictEqual(prop(s, role('link', 'the guide'), 'accessibilityHint'), guide)
        const signedIn = role('radio', /^Signed in/)
        s.expect(signedIn).toExist()
        const shown = texts(s, testId('ask-question-q1'))[0] ?? ''
        assert.notInclude(shown, '**')
        assert.notInclude(shown, '`')
        press(s, role('link', 'the guide')).resolve(
          Linking.Open.make({ url: guide }),
          Result.succeed(undefined),
        )
        assert.isFalse(checked(s, signedIn))
        press(s, signedIn).resolve(
          SendAnswer.make({
            pairingId: personal.id,
            askId: 'a-sign',
            answers: [{ key: 'q1', picked: ['**Signed in**'] }],
            note: '',
            toChief: false,
          }),
          sent(personal.id, 'a-sign'),
        )
      }),
  )

  it.effect(
    'reads an image in a subject, a prompt or a choice as its alt text, with nothing to load or zoom',
    () =>
      Effect.gen(function* () {
        const s = yield* scene(online(personal))
        const pictured: Question = {
          ...choiceQuestion,
          prompt: 'Which layout reads easier? ![the prompt shot](shot.png)',
          context: 'Compare: ![the context shot](shot.png)',
          choices: [
            {
              label: 'Wide ![the wide shot](shot.png)',
              description: 'as <img src="shot.png" alt="the html shot"> shows',
            },
            { label: 'Narrow', description: null },
          ],
          recommended: null,
        }
        const inline = ask(
          'a-pictured',
          1,
          [{ markdown: null, question: pictured }],
          'Layout ![the subject shot](shot.png)',
        )
        arrive(s, personal, [inline]).expectExact(
          LoadImage.make({ pairingId: personal.id, askId: inline.id, src: 'shot.png' }),
        )
        loadImage(s, inline.id, 'shot.png', board)
        assert.include(texts(s, testId('ask-entry'))[0], 'Layout the subject shot')
        openFirstAsk(s)
        s.expect(role('header', 'Layout the subject shot')).toExist()
        assert.strictEqual(imageSource(s, 'the context shot'), board)
        for (const alt of ['the prompt shot', 'the wide shot', 'the html shot'])
          s.expect(role('image', alt)).toBeAbsent()
        s.expect(role('imagebutton', /full screen/)).toHaveCount(1)
        assert.strictEqual(
          prop(s, role('imagebutton', /full screen/), 'accessibilityLabel'),
          'Open the context shot full screen',
        )
        assert.isFalse(checked(s, role('radio', /^Wide the wide shot/)))
        const shown = texts(s, testId('ask-question-q1'))[0] ?? ''
        assert.include(shown, 'Which layout reads easier? the prompt shot')
        assert.include(shown, 'as the html shot shows')
        assert.notInclude(shown, 'Loading')
      }),
  )

  it.effect('lists the open asks of every home above the agents, oldest first', () =>
    Effect.gen(function* () {
      const s = yield* scene(online(personal, linux))
      arrive(s, linux, [ask('a-new', 1, [{ markdown: null, question: choiceQuestion }], 'Ship it?')])
      arrive(s, personal, [
        storeAsk,
        { ...ask('a-done', 30, []), reply: { answers: [], note: 'done', files: [], answeredAt: now } },
      ])
      loadStoreVisuals(s)
      const asks = texts(s, testId('ask-entry'))
      assert.strictEqual(asks.length, 2)
      assert.include(asks[0], 'Which store?')
      assert.include(asks[0], 'cache-store · Mac · personal')
      assert.include(asks[0], '5m')
      assert.include(asks[1], 'Ship it?')
      assert.include(asks[1], 'Box · default')
      s.expect(Locator.text('2 waiting')).toExist()
    }),
  )

  it.effect(
    'answers a single-choice ask in one tap, with its image and diagram shown, and returns to the queue',
    () =>
      Effect.gen(function* () {
        const s = yield* scene(online(personal))
        arrive(s, personal, [storeAsk])
        loadStoreVisuals(s)
        openFirstAsk(s)
        s.expect(Locator.text('Deploys empty the cache.')).toExist()
        assert.strictEqual(imageSource(s, 'the board'), board)
        s.expect(Locator.text('recommended')).toExist()
        assert.strictEqual(
          prop(s, testId('ask-diagram'), 'accessibilityLabel'),
          'Open the diagram full screen',
        )
        assert.include(
          String(prop(s, Locator.inside(testId('ask-diagram'), Locator.tag('html-webview')), 'html')),
          'data-diagram',
        )
        press(s, role('radio', /Redis/))
          .expectExact(
            SendAnswer.make({
              pairingId: personal.id,
              askId: 'a-store',
              answers: [{ key: 'q1', picked: ['Redis'] }],
              note: '',
              toChief: false,
            }),
          )
          .resolve(SendAnswer, sent(personal.id, 'a-store'))
        s.expect(role('header', 'Queue')).toExist()
        s.expect(testId('ask-entry')).toHaveCount(1)
        arrive(s, personal, [{ ...storeAsk, reply: { answers: [], note: '', files: [], answeredAt: now } }])
        s.expect(testId('ask-entry')).toBeAbsent()
      }),
  )

  it.effect(
    'says no agent will get a stranded answer, and that the Chief gets it when the profile has one',
    () =>
      Effect.gen(function* () {
        const lost = { ...ask('a-lost', 3, [{ markdown: null, question: choiceQuestion }]), stranded: true }
        const answered = (s: S, toChief: boolean) =>
          press(s, role('radio', /Redis/)).resolve(
            SendAnswer.make({
              pairingId: personal.id,
              askId: 'a-lost',
              answers: [{ key: 'q1', picked: ['Redis'] }],
              note: '',
              toChief,
            }),
            sent(personal.id, 'a-lost'),
          )
        const alone = yield* scene(online(personal))
        arrive(alone, personal, [lost])
        openFirstAsk(alone)
        alone.expect(testId('ask-stranded')).toHaveText('No agent will get this answer')
        alone.expect(testId('ask-send')).toHaveText('Send')
        answered(alone, false)

        const s = yield* scene(online(personal))
        s.subscription(
          link(personal),
          AppMessage.ReceivedSessions({
            pairingId: personal.id,
            sessions: [],
            crewBetweenSessions: [{ crewMember: 'chief', name: 'Chief', chief: true }],
          }),
        )
        arrive(s, personal, [lost])
        openFirstAsk(s)
        s.expect(testId('ask-stranded')).toHaveText('The asker is gone. The Chief gets your answer.')
        s.expect(testId('ask-send')).toHaveText('Send to Chief')
        answered(s, true)
        arrive(s, personal, [{ ...lost, stranded: false }])
        openFirstAsk(s)
        s.expect(testId('ask-stranded')).toBeAbsent()
        s.expect(testId('ask-send')).toHaveText('Send')
      }),
  )

  it.effect('says when an unanswered default falls due and which choice the agent takes', () =>
    Effect.gen(function* () {
      const s = yield* scene(online(personal))
      arrive(s, personal, [
        ask('a-default', 5, [
          {
            markdown: null,
            question: { ...choiceQuestion, default: { choice: 'Postgres', dueAt: now + 90 * 60_000 } },
          },
        ]),
      ])
      openFirstAsk(s)
      s.expect(testId('ask-default-due')).toHaveText(
        /^No answer by .*\d:\d\d.*, and cache-store goes with Postgres$/,
      )
    }),
  )

  it.effect(
    'leaves a file question to attn on the computer and shows the files sent to it once replied',
    () =>
      Effect.gen(function* () {
        const s = yield* scene(online(personal))
        const fileAsk = ask('a-file', 2, [
          { markdown: null, question: choiceQuestion },
          {
            markdown: null,
            question: {
              key: 'q2',
              kind: 'file',
              prompt: 'If it looks wrong, attach a screenshot',
              context: null,
              choices: [],
              recommended: null,
              default: null,
            },
          },
        ])
        arrive(s, personal, [fileAsk])
        openFirstAsk(s)
        s.expect(testId('ask-file-elsewhere')).toHaveText('Answer this in attn on your computer.')
        arrive(s, personal, [
          {
            ...fileAsk,
            reply: {
              answers: [
                { key: 'q1', picked: ['Postgres'], other: '', text: '', condition: '', files: [] },
                {
                  key: 'q2',
                  picked: [],
                  other: '',
                  text: '',
                  condition: '',
                  files: ['Pasted screenshot.png'],
                },
              ],
              note: '',
              files: ['Pasted screenshot.png'],
              answeredAt: now,
            },
          },
        ])
        s.expect(testId('ask-question-q2')).toHaveText(/Pasted screenshot\.png/)
        s.expect(Locator.text('Not answered')).toBeAbsent()
      }),
  )

  it.effect('sends a written answer and a note with Send, and keeps them when sending fails', () =>
    Effect.gen(function* () {
      const s = yield* scene(online(personal))
      arrive(s, personal, [
        ask('a-name', 2, [
          {
            markdown: null,
            question: {
              key: 'q1',
              kind: 'text',
              prompt: 'What should the flag be called?',
              context: null,
              choices: [],
              recommended: 'phone_asks',
              default: null,
            },
          },
        ]),
      ])
      openFirstAsk(s)
      assert.deepStrictEqual(prop(s, testId('ask-send'), 'accessibilityState'), { disabled: true })
      press(s, role('button', 'Use the suggestion'))
      type(s, textbox('Note'), 'Short is fine.')
      press(s, testId('ask-send')).resolve(
        SendAnswer.make({
          pairingId: personal.id,
          askId: 'a-name',
          answers: [{ key: 'q1', picked: [], text: 'phone_asks' }],
          note: 'Short is fine.',
          toChief: false,
        }),
        AppMessage.FailedSendAnswer({
          pairingId: personal.id,
          askId: 'a-name',
          message: 'Mac is not connected',
        }),
      )
      s.expect(Locator.text('Not sent: Mac is not connected')).toExist()
      assert.strictEqual(prop(s, textbox('What should the flag be called?'), 'value'), 'phone_asks')
      assert.strictEqual(prop(s, textbox('Note'), 'value'), 'Short is fine.')
    }),
  )

  it.effect('selects every recommended answer with one tap and leaves the rest unanswered', () =>
    Effect.gen(function* () {
      const s = yield* scene(online(personal))
      arrive(s, personal, [
        ask('a-multi', 2, [
          { markdown: null, question: choiceQuestion },
          {
            markdown: null,
            question: {
              ...choiceQuestion,
              key: 'q2',
              prompt: 'Which region?',
              choices: [{ label: 'eu', description: null }],
              recommended: 'eu',
            },
          },
          {
            markdown: null,
            question: { ...choiceQuestion, key: 'q3', prompt: 'Who approves?', recommended: null },
          },
        ]),
      ])
      openFirstAsk(s)
      press(s, testId('ask-accept-recommended'))
      press(s, testId('ask-send')).resolve(
        SendAnswer.make({
          pairingId: personal.id,
          askId: 'a-multi',
          answers: [
            { key: 'q1', picked: ['Postgres'] },
            { key: 'q2', picked: ['eu'] },
          ],
          note: '',
          toChief: false,
        }),
        AppMessage.FailedSendAnswer({
          pairingId: personal.id,
          askId: 'a-multi',
          message: 'Mac is not connected',
        }),
      )
    }),
  )

  it.effect(
    'shows why an image or a diagram cannot be shown, in its place, and does not retry what the home refused',
    () =>
      Effect.gen(function* () {
        const s = yield* scene(online(personal))
        arrive(s, personal, [storeAsk]).resolve(
          LoadImage.make({ pairingId: personal.id, askId: 'a-store', src: 'shots/board.png' }),
          AppMessage.FailedLoadImage({
            key: imageKey(personal.id, 'a-store', 'shots/board.png'),
            message: 'ask a-store holds no copy of /work/shots/board.png',
            retry: false,
          }),
        )
        renderDiagram(s, { error: 'Parse error on line 2' })
        openFirstAsk(s)
        s.expect(Locator.text('ask a-store holds no copy of /work/shots/board.png')).toExist()
        s.expect(Locator.text('Diagram failed to render: Parse error on line 2')).toExist()
        arrive(s, personal, [storeAsk]).expectNone()
      }),
  )

  it.effect(
    'tries an image again when its home comes back, after the connection dropped mid-load, and zooms it',
    () =>
      Effect.gen(function* () {
        const s = yield* scene(online(personal))
        arrive(s, personal, [storeAsk]).resolve(
          LoadImage.make({ pairingId: personal.id, askId: 'a-store', src: 'shots/board.png' }),
          AppMessage.FailedLoadImage({
            key: imageKey(personal.id, 'a-store', 'shots/board.png'),
            message: 'Could not load shots/board.png: Mac went offline',
            retry: true,
          }),
        )
        renderDiagram(s, { svg: renderedSvg })
        arrive(s, personal, [storeAsk]).expectExact(
          LoadImage.make({ pairingId: personal.id, askId: 'a-store', src: 'shots/board.png' }),
        )
        loadImage(s, 'a-store', 'shots/board.png', board)
        openFirstAsk(s)
        press(s, role('imagebutton', 'Open the board full screen'))
        s.expect(testId('zoom')).toExist()
        assert.include(
          String(prop(s, Locator.inside(testId('zoom'), Locator.tag('html-webview')), 'html')),
          board,
        )
        press(s, role('button', 'Done'))
        s.expect(testId('zoom')).toBeAbsent()
        press(s, role('imagebutton', 'Open the diagram full screen'))
        assert.include(
          String(prop(s, Locator.inside(testId('zoom'), Locator.tag('html-webview')), 'html')),
          'data-diagram',
        )
      }),
  )

  it.effect('loads an image the ask writes as an HTML img tag, as the desktop shows it', () =>
    Effect.gen(function* () {
      const s = yield* scene(online(personal))
      const htmlAsk = ask('a-html', 1, [
        {
          markdown:
            '<p align="center"><img src="shots/caf&eacute;&#45;board&amp;copy;.png" alt="the wide board" width="600"></p>',
          question: null,
        },
        { markdown: null, question: choiceQuestion },
      ])
      arrive(s, personal, [htmlAsk])
      loadImage(s, 'a-html', 'shots/café-board&copy;.png', board)
      openFirstAsk(s)
      assert.strictEqual(imageSource(s, 'the wide board'), board)
    }),
  )

  it.effect('loads a reference-style image from the definition in its part', () =>
    Effect.gen(function* () {
      const s = yield* scene(online(personal))
      arrive(s, personal, [
        ask('a-ref', 1, [
          { markdown: 'The board:\n\n![the board][shot]\n\n[shot]: shots/board.png', question: null },
          { markdown: null, question: choiceQuestion },
        ]),
      ])
      loadImage(s, 'a-ref', 'shots/board.png', board)
      press(s, role('button', /Which store\?/))
      assert.strictEqual(imageSource(s, 'the board'), board)
    }),
  )

  it.effect(
    'keeps an answer in flight when the ask is left and opened again, and shows its failure there',
    () =>
      Effect.gen(function* () {
        const s = yield* scene(online(personal))
        const redis = SendAnswer.make({
          pairingId: personal.id,
          askId: 'a-store',
          answers: [{ key: 'q1', picked: ['Redis'] }],
          note: '',
          toChief: false,
        })
        arrive(s, personal, [storeAsk])
        loadStoreVisuals(s)
        openFirstAsk(s)
        press(s, role('radio', /Redis/)).expectExact(redis).keepPending(redis)
        press(s, role('button', '‹ Queue'))
        openFirstAsk(s)
        s.expect(Locator.text('Sending…', { exact: true })).toExist()
        assert.deepStrictEqual(prop(s, role('radio', /Postgres/), 'accessibilityState'), {
          checked: false,
          disabled: true,
        })
        press(s, role('button', '‹ Queue'))
        s.resolve(
          redis,
          AppMessage.FailedSendAnswer({
            pairingId: personal.id,
            askId: 'a-store',
            message: 'Mac went offline',
          }),
        )
        openFirstAsk(s)
        s.expect(Locator.text('Not sent: Mac went offline')).toExist()
      }),
  )

  it.effect('shows what the agent added to an open ask as an update after its questions', () =>
    Effect.gen(function* () {
      const s = yield* scene(online(personal))
      const asked = ask('a-amended', 30, [
        { markdown: 'Deploys empty the cache.', question: null },
        { markdown: null, question: choiceQuestion },
      ])
      arrive(s, personal, [asked])
      openFirstAsk(s)
      s.expect(testId('ask-amendment')).toBeAbsent()
      arrive(s, personal, [
        {
          ...asked,
          parts: [
            ...asked.parts,
            { markdown: 'Redis is already running in staging.', question: null, amendedAt: now - 2 * 60_000 },
          ],
        },
      ])
      s.expect(testId('ask-amendment')).toHaveText(/Updated 2m ago/)
      s.expect(testId('ask-amendment')).toHaveText(/Redis is already running in staging\./)
    }),
  )

  it.effect('shows the question and answer a follow-up follows, folded above its subject', () =>
    Effect.gen(function* () {
      const followUp = {
        ...ask('a-follow', 3, [{ markdown: null, question: choiceQuestion }], 'Which Postgres version?'),
        re: {
          askId: 'a-earlier',
          subject: 'Cache store',
          answer: '**1. Which store should keep the cache?**\n\nAnswer: Postgres (the recommended choice)',
          answeredAt: now - 10 * 60_000,
        },
      }
      const afterGone = {
        ...ask('a-after-gone', 1, [{ markdown: null, question: choiceQuestion }], 'And the pool size?'),
        re: { askId: 'a-earlier', subject: null, answer: null, answeredAt: null },
      }
      const s = yield* scene(online(personal))
      arrive(s, personal, [followUp, afterGone])
      openFirstAsk(s)
      s.expect(testId('ask-follows')).toHaveText(/Follows Cache store · you answered 10m ago/)
      s.expect(Locator.text('Answer: Postgres (the recommended choice)')).toBeAbsent()
      press(s, role('button', /Follows Cache store/))
      s.expect(testId('ask-follows')).toHaveText(/Answer: Postgres \(the recommended choice\)/)

      const gone = yield* scene(online(personal))
      arrive(gone, personal, [afterGone])
      openFirstAsk(gone)
      gone.expect(testId('ask-follows')).toHaveText('Follows a-earlier')
    }),
  )

  it.effect('says so when the ask on screen is withdrawn', () =>
    Effect.gen(function* () {
      const s = yield* scene(online(personal))
      arrive(s, personal, [ask('a-plain', 1, [{ markdown: null, question: choiceQuestion }])])
      openFirstAsk(s)
      arrive(s, personal, [])
      s.expect(Locator.text('This ask was withdrawn or closed.')).toExist()
      press(s, role('button', 'Back to the queue'))
      s.expect(role('header', 'Queue')).toExist()
    }),
  )

  it.effect('names the files of an answer sent from the desktop', () =>
    Effect.gen(function* () {
      const s = yield* scene(online(personal))
      const plain = ask('a-plain', 1, [{ markdown: null, question: choiceQuestion }])
      arrive(s, personal, [plain])
      openFirstAsk(s)
      arrive(s, personal, [
        {
          ...plain,
          reply: {
            answers: [],
            note: 'See the shot.',
            files: ['Pasted screenshot.png', 'hit-rate.txt'],
            answeredAt: now,
          },
        },
      ])
      for (const shown of ['See the shot.', 'Pasted screenshot.png', 'hit-rate.txt'])
        s.expect(Locator.text(shown, { exact: true })).toExist()
    }),
  )

  it.effect('shows the condition the user put on a pick from the desktop', () =>
    Effect.gen(function* () {
      const s = yield* scene(online(personal))
      const plain = ask('a-cond', 1, [{ markdown: null, question: choiceQuestion }])
      arrive(s, personal, [plain])
      openFirstAsk(s)
      arrive(s, personal, [
        {
          ...plain,
          reply: {
            answers: [
              {
                key: 'q1',
                picked: ['Postgres'],
                other: '',
                text: '',
                condition: 'skip the Windows VM step',
                files: [],
              },
            ],
            note: '',
            files: [],
            answeredAt: now,
          },
        },
      ])
      s.expect(Locator.text('Postgres', { exact: true })).toExist()
      s.expect(Locator.text('Condition: skip the Windows VM step')).toExist()
    }),
  )
})
