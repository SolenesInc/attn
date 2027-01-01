import { Locator, type TestHost } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import { sha256 } from '@noble/hashes/sha2.js'
import { bytesToHex } from '@noble/hashes/utils.js'
import type { CommandBlock, CommandRun, Part, PhoneAsk, Question } from 'attn-phone-core/asks/ask'
import { toBase64 } from 'attn-phone-core/bytes'
import {
  homeArtifactsApi,
  homeAskDismissApi,
  homeAttachmentsApi,
  homeReferencesApi,
} from 'attn-phone-core/link'
import type { Pairing } from 'attn-phone-core/pairing'
import type { QueueSession } from 'attn-phone-core/queue'
import { Effect } from 'effect'
import { askCommandTerminalId } from './terminal/Island'
import {
  linux,
  now,
  nth,
  personal,
  phone,
  role,
  session,
  testId,
  textbox,
  type World,
  loadsAskImage,
  galleryIn,
  htmlIn,
} from './world'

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
  when: [],
  number: null,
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

const commandBlock = (index: number, runs: ReadonlyArray<CommandRun> = []): CommandBlock => ({
  index,
  machine: 'far',
  path: '/srv/shop',
  shell: 'bash',
  tail: true,
  file: null,
  runs,
})

const commandRun = (
  run: number,
  state: CommandRun['state'],
  exitCode: number | null = null,
  durationMs: number | null = null,
): CommandRun => ({ run, machine: 'far', state, exitCode, durationMs, why: null })

const runnable = (blocks: ReadonlyArray<CommandBlock> = [commandBlock(1)]): PhoneAsk => ({
  ...ask('a-run', 1, [
    {
      markdown: 'Run the checks:\n\n```bash far:/srv/shop shell=bash report=tail\nmake check\n```',
      question: null,
    },
    { markdown: null, question: choiceQuestion },
  ]),
  commands: [{ text: 'far:/srv/shop', machine: 'far', path: '/srv/shop' }],
  commandBlocks: blocks,
})

const openCommandRequest = (w: World) => w.home(personal).request('ask_command_open')

const attachedTerminals = (w: World) =>
  w
    .terminals()
    .filter((open) => !open.closed)
    .map((open) => [open.pairingId, open.terminalId, open.request])

const diagram = 'graph TD\n  A-->B'
const storeAsk = ask('a-store', 5, [
  {
    markdown: `# Cache storage\n\nDeploys empty the cache.\n\n![the board](shots/board.png)\n\n\`\`\`mermaid\n${diagram}\n\`\`\``,
    question: null,
  },
  { markdown: null, question: choiceQuestion },
])

const board = 'data:image/png;base64,Ym9hcmQ='
const blackThenWhite =
  'data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAAKAAAALAAAAAABAAEAAAICRAEAIfkEAAoAAAAsAAAAAAEAAQAAAgJMAQA7'
const blackAlone = 'data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAAKAAAALAAAAAABAAEAAAICRAEAOw=='
const renderedSvg = '<svg viewBox="0 0 120 60" data-diagram="1"></svg>'

const onPhone = <E>(
  body: (w: World) => Effect.Effect<void, E, TestHost.TestHost>,
  pairings: ReadonlyArray<Pairing> = [personal],
) => phone({ pairings }, (w) => Effect.andThen(w.online(...pairings), body(w)))

const arrive = (w: World, pairing: Pairing, asks: ReadonlyArray<PhoneAsk>) => w.home(pairing).asks(asks)

const loadImage = (w: World, askId: string, src: string, url: string) =>
  w.answer(w.take('fetchImage', loadsAskImage(src, askId)), url)

const renderDiagram = (w: World, answer: { readonly svg: string } | { readonly error: string }) =>
  w.fire(testId('diagram-renderer'), 'message', { data: JSON.stringify(answer) })

const loadStoreVisuals = (w: World) =>
  Effect.andThen(loadImage(w, 'a-store', 'shots/board.png', board), renderDiagram(w, { svg: renderedSvg }))

const openFirstAsk = (w: World) => w.press(nth(testId('ask-entry'), 0))

const answerRequest = (w: World) => w.home(personal).request('ask_answer')

const sentAnswer = (w: World): Record<string, unknown> | undefined => {
  const last = w.sent('ask_answer').at(-1)
  return last && { pairingId: last.pairingId, ...last.command }
}

const answered = (w: World) => w.replyTo(answerRequest(w), { event: 'ask_answer_result' })

const imageSource = (w: World, alt: string) => w.prop(role('image', alt), 'source')

const checked = (w: World, locator: Locator.Locator) =>
  Effect.map(
    w.prop(locator, 'accessibilityState'),
    (state) => (state as { readonly checked?: boolean } | undefined)?.checked,
  )

describe('asks on the phone', () => {
  it.effect('renders the diagrams of every ask one at a time', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        const first = ask('a-first', 2, [
          { markdown: '```mermaid\ngraph TD\n  A-->B\n```', question: null },
          { markdown: null, question: choiceQuestion },
        ])
        const second = ask('a-second', 1, [
          { markdown: '```mermaid\ngraph TD\n  C-->D\n```', question: null },
          { markdown: null, question: choiceQuestion },
        ])
        yield* arrive(w, personal, [first, second])
        assert.strictEqual((yield* w.all(testId('diagram-renderer'))).length, 1)
        yield* renderDiagram(w, { svg: '<svg viewBox="0 0 10 10"></svg>' })
        assert.strictEqual((yield* w.all(testId('diagram-renderer'))).length, 1)
        yield* renderDiagram(w, { svg: '<svg viewBox="0 0 20 10"></svg>' })
        yield* w.expect(testId('diagram-renderer')).toBeAbsent()
        yield* openFirstAsk(w)
        yield* w.expect(testId('ask-diagram')).toExist()
        yield* w.press(role('button', '‹ Queue'))
        yield* w.press(nth(testId('ask-entry'), 1))
        yield* w.expect(testId('ask-diagram')).toExist()
      }),
    ),
  )

  it.effect('shows raw HTML without an image as its text', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        const raw = ask('a-raw', 1, [
          { markdown: 'Before.\n\n<div>hello</div>\n\nAfter.', question: null },
          { markdown: null, question: choiceQuestion },
        ])
        yield* arrive(w, personal, [raw])
        yield* openFirstAsk(w)
        yield* w.expect(Locator.text('<div>hello</div>')).toExist()
      }),
    ),
  )

  it.effect('opens the ask a tapped notification names, from any screen', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        yield* w.press(role('tab', 'Pairings'))
        const plain = ask('a-plain', 1, [{ markdown: null, question: choiceQuestion }])
        yield* arrive(w, personal, [plain])
        yield* w.tap({
          homeId: personal.homeId,
          profileId: personal.profileId,
          sessionId: 's1',
          askId: plain.id,
          call: '',
        })
        yield* w.expect(role('button', '‹ Queue')).toExist()
        yield* w.expect(testId('ask-send')).toExist()
      }),
    ),
  )

  it.effect('opens a mentioned seed and returns to the unfinished ask', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).welcome(homeReferencesApi)
        yield* w.online(personal)
        const linked = ask(
          'a-linked',
          1,
          [
            { markdown: '# Cache plan\n\nRead `old-work` and say what below.', question: null },
            { markdown: null, question: choiceQuestion },
          ],
          'Review old-work',
        )
        const slugLookup = (found: ReadonlyArray<{ id: string; slug: string; status: string }>) =>
          w.replyTo(
            w.home(personal).request('seed_lookup', (command) => Array.isArray(command['slugs'])),
            {
              event: 'seed_lookup_result',
              seeds: found,
              resolved_slugs: found.map(({ id, slug }) => ({ slug, seed_id: id })),
            },
          )
        yield* w.home(personal).garden([])
        yield* arrive(w, personal, [linked])
        assert.strictEqual(w.sent('seed_lookup').length, 0)
        yield* openFirstAsk(w)
        yield* slugLookup([{ id: 's-abcdef', slug: 'old-work', status: 'withered' }])
        assert.deepStrictEqual(
          w.sent('seed_lookup').map(({ command }) => command['slugs']),
          [['old-work']],
        )
        assert.strictEqual(w.sent('ask_seed_mentions').length, 0)
        yield* w.expect(Locator.inside(testId('ask-screen'), role('header'))).toHaveCount(1)
        yield* w.expect(role('link', 'old-work')).toHaveCount(2)
        yield* w.expect(role('link', 'what')).toBeAbsent()
        yield* w.type(textbox('Note'), 'Keep my draft')
        yield* w.press(nth(role('link', 'old-work'), 0))
        yield* w.replyTo(
          w.home(personal).request('seed_get', (command) => command['seed_id'] === 's-abcdef'),
          { event: 'seed_error', message: 'Unavailable' },
        )
        yield* w.press(role('button', '‹ Ask'))
        assert.strictEqual(yield* w.prop(textbox('Note'), 'value'), 'Keep my draft')
        yield* w.expect(role('link', 'old-work')).toHaveCount(2)
        assert.strictEqual(w.sent('seed_lookup').length, 1)
        yield* w.home(personal).garden([])
        yield* slugLookup([])
        yield* w.expect(role('link', 'old-work')).toBeAbsent()
      }),
    ),
  )

  it.effect(
    'shows each shell command with Copy and the machine and folder it runs in, and copies its text',
    () =>
      onPhone((w) =>
        Effect.gen(function* () {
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
          yield* arrive(w, personal, [checks])
          yield* openFirstAsk(w)
          assert.deepStrictEqual(yield* w.texts(testId('ask-command-place')), [
            'far · /srv/shop',
            'far · /far/agent',
          ])
          yield* w.expect(testId('ask-command')).toHaveCount(2)
          yield* w.press(nth(role('button', 'Copy'), 0))
          const first = w.take('copy')
          assert.strictEqual(first.text, 'make check')
          yield* w.answer(first, undefined)
          assert.deepStrictEqual(yield* w.texts(role('button', 'Copy')), ['Copied', 'Copy'])
          yield* w.press(nth(role('button', 'Copy'), -1))
          const last = w.take('copy')
          assert.strictEqual(last.text, 'ls -la')
          yield* w.refuse(last, 'Write permission denied.')
          assert.deepStrictEqual(yield* w.texts(role('button', 'Copy')), ['Copy', 'Copy'])
          yield* w.expect(testId('ask-command-copy-error')).toHaveText('Not copied: Write permission denied.')
          yield* w.press(role('button', '‹ Queue'))
          yield* openFirstAsk(w)
          yield* w.expect(testId('ask-command-copy-error')).toBeAbsent()
        }),
      ),
  )

  it.effect(
    'offers Run under a shell block, says what running it does and which file the agent gets, and lists its runs as they arrive',
    () =>
      onPhone((w) =>
        Effect.gen(function* () {
          yield* arrive(w, personal, [runnable()])
          yield* openFirstAsk(w)
          yield* w.expect(role('button', 'Run')).toHaveCount(1)
          yield* w.expect(role('button', 'Copy')).toHaveCount(1)
          yield* w.expect(testId('ask-command-place')).toHaveText('far · /srv/shop')
          yield* w
            .expect(testId('ask-command-terms'))
            .toHaveText(
              'Runs at once in bash. The agent gets its exit status and duration, and its last lines.',
            )
          yield* w.expect(testId('ask-command-run-line')).toBeAbsent()
          yield* arrive(w, personal, [runnable([{ ...commandBlock(1), file: '~/Movies/signin.mp4' }])])
          yield* w
            .expect(testId('ask-command-terms'))
            .toHaveText(
              'Runs at once in bash. The agent gets its exit status and duration, its last lines, and the file ~/Movies/signin.mp4.',
            )
          yield* arrive(w, personal, [runnable([commandBlock(1, [commandRun(1, 'running')])])])
          assert.deepStrictEqual(yield* w.texts(testId('ask-command-run-line')), ['Run 1 on far: running'])
          const runs = [
            commandRun(1, 'ended', 0, 1_234),
            commandRun(2, 'ended', 2, 83_400),
            commandRun(3, 'refused'),
            commandRun(4, 'not_ended'),
            commandRun(5, 'unknown'),
            commandRun(6, 'ended', null, 3_726_000),
          ]
          const lines = [
            'Run 1 on far: exit 0 after 1.2 s',
            'Run 2 on far: exit 2 after 1m23s',
            'Run 3 on far: refused, nothing ran',
            'Run 4 on far: attn did not see it end',
            'Run 5 on far',
            'Run 6 on far: no exit status after 1h2m6s',
          ]
          yield* arrive(w, personal, [runnable([commandBlock(1, runs)])])
          assert.deepStrictEqual(yield* w.texts(testId('ask-command-run-line')), lines)
          yield* arrive(w, personal, [
            {
              ...runnable([commandBlock(1, runs)]),
              reply: { answers: [], note: 'Done', files: [], dismissed: false, answeredAt: now },
            },
          ])
          assert.deepStrictEqual(yield* w.texts(testId('ask-command-run-line')), lines)
          yield* w.expect(role('button', 'Run')).toBeAbsent()
          yield* w.expect(testId('ask-command-terms')).toBeAbsent()
          yield* w.expect(role('button', 'Copy')).toHaveCount(1)
        }),
      ),
  )

  it.effect('offers only Copy under a shell block when the home sends no command blocks', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        yield* arrive(w, personal, [{ ...runnable(), commandBlocks: null }])
        yield* openFirstAsk(w)
        yield* w.expect(role('button', 'Copy')).toHaveCount(1)
        yield* w.expect(role('button', 'Run')).toBeAbsent()
        yield* w.expect(testId('ask-command-terms')).toBeAbsent()
      }),
    ),
  )

  it.effect(
    "Run opens the block's terminal: the home opens it at the page's size and the phone attaches what it opened",
    () =>
      onPhone((w) =>
        Effect.gen(function* () {
          const terminalId = askCommandTerminalId('a-run', 1)
          yield* arrive(w, personal, [runnable()])
          yield* openFirstAsk(w)
          yield* w.press(role('button', 'Run'))
          yield* w.expect(Locator.text('Block 1', { exact: true })).toExist()
          yield* w.expect(Locator.text('far · /srv/shop', { exact: true })).toExist()
          yield* w.page(personal, terminalId, { t: 'open', cols: 90, rows: 30 })
          const request = openCommandRequest(w)
          assert.deepStrictEqual(request.command, {
            cmd: 'ask_command_open',
            ask_id: 'a-run',
            index: 1,
            cols: 90,
            rows: 30,
          })
          yield* w.replyTo(request, {
            event: 'ask_command_open_result',
            ask_id: 'a-run',
            index: 1,
            terminal_id: 't-run',
            machine: 'far',
            path: '/srv/shop',
          })
          assert.deepStrictEqual(attachedTerminals(w), [[personal.id, 't-run', { cols: 90, rows: 30 }]])
          yield* w.page(personal, terminalId, { t: 'open', cols: 80, rows: 24 })
          assert.strictEqual(w.sent('ask_command_open').length, 1)
          assert.deepStrictEqual(attachedTerminals(w), [[personal.id, 't-run', { cols: 80, rows: 24 }]])
          yield* w.press(role('button', '‹ Ask'))
          assert.deepStrictEqual(attachedTerminals(w), [])
          yield* w.expect(role('button', 'Run')).toExist()
        }),
      ),
  )

  it.effect('shows why the home did not open the block, and drops an answer that comes after you left', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        const terminalId = askCommandTerminalId('a-run', 1)
        yield* arrive(w, personal, [runnable()])
        yield* openFirstAsk(w)
        yield* w.press(role('button', 'Run'))
        yield* w.page(personal, terminalId, { t: 'open', cols: 80, rows: 24 })
        yield* w.replyTo(openCommandRequest(w), {
          event: 'ask_command_open_result',
          ask_id: 'a-run',
          index: 1,
          error: 'the ask was answered',
        })
        assert.deepStrictEqual(w.posted().at(-1), { t: 'failed', message: 'the ask was answered' })
        assert.deepStrictEqual(attachedTerminals(w), [])
        yield* w.press(role('button', '‹ Ask'))
        yield* w.press(role('button', 'Run'))
        yield* w.page(personal, terminalId, { t: 'open', cols: 80, rows: 24 })
        yield* w.refuse(openCommandRequest(w), 'this home is not connected')
        assert.deepStrictEqual(w.posted().at(-1), { t: 'failed', message: 'this home is not connected' })
        yield* w.press(role('button', '‹ Ask'))
        yield* w.press(role('button', 'Run'))
        yield* w.page(personal, terminalId, { t: 'open', cols: 80, rows: 24 })
        const late = openCommandRequest(w)
        yield* w.press(role('button', '‹ Ask'))
        yield* w.replyTo(late, {
          event: 'ask_command_open_result',
          ask_id: 'a-run',
          index: 1,
          terminal_id: 't-run',
        })
        assert.deepStrictEqual(attachedTerminals(w), [])
      }),
    ),
  )

  it.effect(
    "numbers shell blocks across the ask's parts in reading order, a repeated part's block too, and gives a question's context no Run",
    () =>
      onPhone((w) =>
        Effect.gen(function* () {
          const numbered = {
            ...ask('a-num', 1, [
              { markdown: 'Steps:\n\n- First\n\n  ```bash\n  make check\n  ```', question: null },
              {
                markdown: null,
                question: { ...choiceQuestion, context: 'Then:\n\n```sh\nmake ship\n```' },
              },
              { markdown: 'Then:\n\n```sh\nmake ship\n```', question: null, amendedAt: now - 120_000 },
              { markdown: 'Then:\n\n```sh\nmake ship\n```', question: null, amendedAt: now - 60_000 },
            ]),
            commandBlocks: [commandBlock(1), commandBlock(2), commandBlock(3)],
          }
          yield* arrive(w, personal, [numbered])
          yield* openFirstAsk(w)
          yield* w.expect(testId('ask-command')).toHaveCount(4)
          yield* w.expect(role('button', 'Run')).toHaveCount(3)
          yield* w.expect(Locator.inside(testId('ask-question-q1'), role('button', 'Run'))).toBeAbsent()
          yield* w.press(nth(role('button', 'Run'), 2))
          yield* w.expect(Locator.text('Block 3', { exact: true })).toExist()
          yield* w.page(personal, askCommandTerminalId('a-num', 3), { t: 'open', cols: 80, rows: 24 })
          assert.deepStrictEqual(openCommandRequest(w).command, {
            cmd: 'ask_command_open',
            ask_id: 'a-num',
            index: 3,
            cols: 80,
            rows: 24,
          })
        }),
      ),
  )

  it.effect(
    'uses the first fence token as the command address, falls back to runsAt, and omits an empty machine name',
    () =>
      onPhone((w) =>
        Effect.gen(function* () {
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
          yield* arrive(w, personal, [checks])
          yield* openFirstAsk(w)
          yield* w.expect(testId('ask-file')).toHaveText('the plan /srv/shop/notes/plan.md')
          assert.deepStrictEqual(yield* w.texts(testId('ask-command-place')), [
            'far · /srv/shop',
            'far · /far/agent',
            '/tmp/app',
          ])
        }),
      ),
  )

  it.effect('shows a link to a file beside the machine and the path the home placed it at', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        const planned = {
          ...ask(
            'a-plan',
            1,
            [
              { markdown: '# Cache plan\n\nRead [the guide](https://example.com/guide).', question: null },
              { markdown: null, question: choiceQuestion },
            ],
            '[Cache plan](notes/plan.md)',
          ),
          files: [{ text: 'notes/plan.md', machine: 'far', path: '/far/shop/notes/plan.md' }],
        }
        yield* arrive(w, personal, [planned])
        yield* openFirstAsk(w)
        yield* w.expect(testId('ask-file')).toHaveText('Cache plan far · /far/shop/notes/plan.md')
        yield* w.expect(role('link', 'Cache plan')).toExist()
        yield* w.expect(Locator.inside(testId('ask-screen'), role('header'))).toHaveCount(1)
        assert.strictEqual(
          yield* w.prop(role('link', 'the guide'), 'accessibilityHint'),
          'https://example.com/guide',
        )
      }),
    ),
  )

  it.effect(
    'shows the inline markdown of a subject, a prompt and its choices, and a link opens without picking',
    () =>
      onPhone((w) =>
        Effect.gen(function* () {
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
          yield* arrive(w, personal, [
            ask('a-sign', 1, [{ markdown: null, question: signIn }], 'Sign in to *Claude*'),
          ])
          assert.include((yield* w.texts(testId('ask-entry')))[0], 'Sign in to Claude')
          yield* openFirstAsk(w)
          yield* w.expect(role('header', 'Sign in to Claude')).toExist()
          assert.strictEqual(yield* w.prop(role('link', device), 'accessibilityHint'), device)
          assert.strictEqual(yield* w.prop(role('link', 'the guide'), 'accessibilityHint'), guide)
          const signedIn = role('radio', /^Signed in/)
          yield* w.expect(signedIn).toExist()
          const shown = (yield* w.texts(testId('ask-question-q1')))[0] ?? ''
          assert.notInclude(shown, '**')
          assert.notInclude(shown, '`')
          yield* w.press(role('link', 'the guide'))
          assert.deepInclude(w.device.log(), { _tag: 'OpenURL', url: guide })
          assert.isFalse(yield* checked(w, signedIn))
          assert.deepStrictEqual(w.sent('ask_answer'), [])
          yield* w.press(signedIn)
          assert.deepStrictEqual(sentAnswer(w), {
            pairingId: personal.id,
            cmd: 'ask_answer',
            ask_id: 'a-sign',
            answers: [{ key: 'q1', picked: ['**Signed in**'] }],
            note: '',
          })
          yield* answered(w)
        }),
      ),
  )

  it.effect(
    'reads an image in a subject, a prompt or a choice as its alt text, with nothing to load or zoom',
    () =>
      onPhone((w) =>
        Effect.gen(function* () {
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
          yield* arrive(w, personal, [inline])
          assert.deepStrictEqual(
            w.pending().filter((call) => call.kind === 'fetchImage'),
            [
              {
                kind: 'fetchImage',
                pairingId: personal.id,
                source: { cmd: 'ask_image', ask_id: inline.id, src: 'shot.png' },
              },
            ],
          )
          yield* loadImage(w, inline.id, 'shot.png', board)
          assert.include((yield* w.texts(testId('ask-entry')))[0], 'Layout the subject shot')
          yield* openFirstAsk(w)
          yield* w.expect(role('header', 'Layout the subject shot')).toExist()
          assert.strictEqual(yield* imageSource(w, 'the context shot'), board)
          for (const alt of ['the prompt shot', 'the wide shot', 'the html shot'])
            yield* w.expect(role('image', alt)).toBeAbsent()
          yield* w.expect(role('imagebutton', /full screen/)).toHaveCount(1)
          assert.strictEqual(
            yield* w.prop(role('imagebutton', /full screen/), 'accessibilityLabel'),
            'Open the context shot full screen',
          )
          assert.isFalse(yield* checked(w, role('radio', /^Wide the wide shot/)))
          const shown = (yield* w.texts(testId('ask-question-q1')))[0] ?? ''
          assert.include(shown, 'Which layout reads easier? the prompt shot')
          assert.include(shown, 'as the html shot shows')
          assert.notInclude(shown, 'Loading')
        }),
      ),
  )

  it.effect('lists the open asks of every home above the agents, oldest first', () =>
    onPhone(
      (w) =>
        Effect.gen(function* () {
          yield* arrive(w, linux, [
            ask('a-new', 1, [{ markdown: null, question: choiceQuestion }], 'Ship it?'),
          ])
          yield* arrive(w, personal, [
            storeAsk,
            {
              ...ask('a-done', 30, []),
              reply: { answers: [], note: 'done', files: [], dismissed: false, answeredAt: now },
            },
          ])
          yield* loadStoreVisuals(w)
          const asks = yield* w.texts(testId('ask-entry'))
          assert.strictEqual(asks.length, 2)
          assert.include(asks[0], 'Which store?')
          assert.include(asks[0], 'cache-store · Mac · personal')
          assert.include(asks[0], '5m')
          assert.include(asks[1], 'Ship it?')
          assert.include(asks[1], 'Box · default')
          yield* w.expect(Locator.text('2 waiting')).toExist()
        }),
      [personal, linux],
    ),
  )

  it.effect(
    'answers a single-choice ask in one tap, with its image and diagram shown, and returns to the queue',
    () =>
      onPhone((w) =>
        Effect.gen(function* () {
          yield* arrive(w, personal, [storeAsk])
          yield* loadStoreVisuals(w)
          yield* openFirstAsk(w)
          assert.deepStrictEqual(yield* w.texts(Locator.inside(testId('ask-screen'), role('header'))), [
            'Cache storage',
          ])
          yield* w.expect(Locator.text('Deploys empty the cache.')).toExist()
          assert.strictEqual(yield* imageSource(w, 'the board'), board)
          yield* w.expect(Locator.text('recommended')).toExist()
          assert.strictEqual(
            yield* w.prop(testId('ask-diagram'), 'accessibilityLabel'),
            'Open the diagram full screen',
          )
          assert.include(yield* htmlIn(w, testId('ask-diagram')), 'data-diagram')
          yield* w.press(role('radio', /Redis/))
          assert.deepStrictEqual(sentAnswer(w), {
            pairingId: personal.id,
            cmd: 'ask_answer',
            ask_id: 'a-store',
            answers: [{ key: 'q1', picked: ['Redis'] }],
            note: '',
          })
          yield* answered(w)
          yield* w.expect(role('header', 'Queue')).toExist()
          yield* w.expect(testId('ask-entry')).toHaveCount(1)
          yield* arrive(w, personal, [
            { ...storeAsk, reply: { answers: [], note: '', files: [], dismissed: false, answeredAt: now } },
          ])
          yield* w.expect(testId('ask-entry')).toBeAbsent()
        }),
      ),
  )

  it.effect(
    'says no agent will get a stranded answer, and that the Chief gets it when the profile has one',
    () =>
      Effect.gen(function* () {
        const lost = { ...ask('a-lost', 3, [{ markdown: null, question: choiceQuestion }]), stranded: true }
        const answerRedis = (w: World, toChief: boolean) =>
          Effect.gen(function* () {
            yield* w.press(role('radio', /Redis/))
            assert.deepStrictEqual(sentAnswer(w), {
              pairingId: personal.id,
              cmd: 'ask_answer',
              ask_id: 'a-lost',
              answers: [{ key: 'q1', picked: ['Redis'] }],
              note: '',
              ...(toChief ? { to_chief: true } : {}),
            })
            yield* answered(w)
          })
        yield* onPhone((w) =>
          Effect.gen(function* () {
            yield* arrive(w, personal, [lost])
            yield* openFirstAsk(w)
            yield* w.expect(testId('ask-stranded')).toHaveText('No agent will get this answer')
            yield* w.expect(testId('ask-send')).toHaveText('Send')
            yield* answerRedis(w, false)
          }),
        )
        yield* onPhone((w) =>
          Effect.gen(function* () {
            yield* w
              .home(personal)
              .sessions([], [{ crewMember: 'chief', name: 'Chief', icon: null, iconPng: null, chief: true }])
            yield* arrive(w, personal, [lost])
            yield* openFirstAsk(w)
            yield* w
              .expect(testId('ask-stranded'))
              .toHaveText('The asker is gone. The Chief gets your answer.')
            yield* w.expect(testId('ask-send')).toHaveText('Send to Chief')
            yield* answerRedis(w, true)
            yield* arrive(w, personal, [{ ...lost, stranded: false }])
            yield* openFirstAsk(w)
            yield* w.expect(testId('ask-stranded')).toBeAbsent()
            yield* w.expect(testId('ask-send')).toHaveText('Send')
          }),
        )
      }),
  )

  it.effect('says when an unanswered default falls due and which choice the agent takes', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        yield* arrive(w, personal, [
          ask('a-default', 5, [
            {
              markdown: null,
              question: { ...choiceQuestion, default: { choice: 'Postgres', dueAt: now + 90 * 60_000 } },
            },
          ]),
        ])
        yield* openFirstAsk(w)
        yield* w
          .expect(testId('ask-default-due'))
          .toHaveText(/^No answer by .*\d:\d\d.*, and cache-store goes with Postgres$/)
      }),
    ),
  )

  it.effect(
    'leaves a file question to attn on the computer and shows the files sent to it once replied',
    () =>
      onPhone((w) =>
        Effect.gen(function* () {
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
                when: [],
                number: null,
              },
            },
          ])
          yield* arrive(w, personal, [fileAsk])
          yield* openFirstAsk(w)
          yield* w.expect(testId('ask-file-elsewhere')).toHaveText('Answer this in attn on your computer.')
          yield* arrive(w, personal, [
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
                dismissed: false,
                answeredAt: now,
              },
            },
          ])
          yield* w.expect(testId('ask-question-q2')).toHaveText(/Pasted screenshot\.png/)
          yield* w.expect(Locator.text('Not answered')).toBeAbsent()
        }),
      ),
  )

  it.effect('sends a written answer and a note with Send, and keeps them when sending fails', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        yield* arrive(w, personal, [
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
                when: [],
                number: null,
              },
            },
          ]),
        ])
        yield* openFirstAsk(w)
        assert.deepStrictEqual(yield* w.prop(testId('ask-send'), 'accessibilityState'), { disabled: true })
        yield* w.press(role('button', 'Use the suggestion'))
        yield* w.type(textbox('Note'), 'Short is fine.')
        yield* w.press(testId('ask-send'))
        assert.deepStrictEqual(sentAnswer(w), {
          pairingId: personal.id,
          cmd: 'ask_answer',
          ask_id: 'a-name',
          answers: [{ key: 'q1', picked: [], text: 'phone_asks' }],
          note: 'Short is fine.',
        })
        yield* w.refuse(answerRequest(w), 'Mac is not connected')
        yield* w.expect(Locator.text('Not sent: Mac is not connected')).toExist()
        assert.strictEqual(yield* w.prop(textbox('What should the flag be called?'), 'value'), 'phone_asks')
        assert.strictEqual(yield* w.prop(textbox('Note'), 'value'), 'Short is fine.')
      }),
    ),
  )

  it.effect(
    'dismisses an ask without questions with one tap, and sends a reply instead once the note holds one',
    () =>
      onPhone((w) =>
        Effect.gen(function* () {
          const told = (id: string, minutesAgo: number, subject: string) =>
            ask(id, minutesAgo, [{ markdown: 'Landed. The checks passed.', question: null }], subject)
          const unit3 = told('a-unit3', 9, 'Unit 3')
          yield* w.home(personal).welcome(homeAskDismissApi)
          yield* arrive(w, personal, [unit3, told('a-unit4', 8, 'Unit 4')])
          yield* openFirstAsk(w)
          yield* w.expect(testId('ask-dismiss')).toHaveText('Dismiss')
          yield* w.type(textbox('Note'), 'Which checks?')
          yield* w.expect(testId('ask-dismiss')).toBeAbsent()
          yield* w.expect(testId('ask-send')).toHaveText('Send')
          yield* w.type(textbox('Note'), '')
          yield* w.expect(testId('ask-send')).toBeAbsent()

          yield* w.press(testId('ask-dismiss'))
          yield* w.expect(testId('ask-dismiss')).toHaveText('Dismissing…')
          assert.deepStrictEqual(yield* w.prop(testId('ask-dismiss'), 'accessibilityState'), {
            disabled: true,
          })
          assert.deepStrictEqual(
            w.sent('ask_dismiss').map((sent) => sent.command),
            [{ cmd: 'ask_dismiss', ask_id: 'a-unit3' }],
          )
          assert.deepStrictEqual(w.sent('ask_answer'), [])
          yield* w.refuse(w.home(personal).request('ask_dismiss'), 'Mac is not connected')
          yield* w.expect(Locator.text('Not dismissed: Mac is not connected')).toExist()

          yield* w.press(testId('ask-dismiss'))
          yield* w.replyTo(w.home(personal).request('ask_dismiss'), { event: 'ask_dismiss_result' })
          yield* w.expect(testId('ask-screen')).toBeAbsent()
          yield* arrive(w, personal, [
            {
              ...unit3,
              reply: { answers: [], note: '', files: [], dismissed: true, answeredAt: now },
            },
            told('a-unit4', 8, 'Unit 4'),
          ])
          assert.deepStrictEqual(yield* w.texts(Locator.inside(testId('ask-entry'), Locator.text('Unit'))), [
            'Unit 4',
          ])
        }),
      ),
  )

  it.effect('says a dismissed ask was dismissed when it closes while on screen', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        const told = ask('a-told', 1, [{ markdown: 'Landed.', question: null }])
        yield* arrive(w, personal, [told])
        yield* openFirstAsk(w)
        yield* arrive(w, personal, [
          {
            ...told,
            reply: { answers: [], note: '', files: [], dismissed: true, answeredAt: now - 60_000 },
          },
        ])
        yield* w.expect(Locator.text('Dismissed 1m ago')).toExist()
        yield* w.expect(testId('ask-dismiss')).toBeAbsent()
      }),
    ),
  )

  it.effect('offers no Dismiss for an ask with questions, or when the home is too old to take one', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        const told = ask('a-told', 2, [{ markdown: 'Landed.', question: null }])
        yield* w.home(personal).welcome(homeAskDismissApi - 1)
        yield* w.online(personal)
        yield* arrive(w, personal, [told])
        yield* openFirstAsk(w)
        yield* w.expect(testId('ask-dismiss')).toBeAbsent()
        assert.deepStrictEqual(yield* w.prop(testId('ask-send'), 'accessibilityState'), { disabled: true })
        yield* w.press(role('button', '‹ Queue'))
        yield* w.home(personal).welcome(homeAskDismissApi)
        yield* arrive(w, personal, [ask('a-asks', 1, [{ markdown: null, question: choiceQuestion }])])
        yield* openFirstAsk(w)
        yield* w.expect(testId('ask-dismiss')).toBeAbsent()
      }),
    ),
  )

  it.effect('selects every recommended answer with one tap and leaves the rest unanswered', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        yield* arrive(w, personal, [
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
        yield* openFirstAsk(w)
        yield* w.press(testId('ask-accept-recommended'))
        yield* w.press(testId('ask-send'))
        assert.deepStrictEqual(sentAnswer(w), {
          pairingId: personal.id,
          cmd: 'ask_answer',
          ask_id: 'a-multi',
          answers: [
            { key: 'q1', picked: ['Postgres'] },
            { key: 'q2', picked: ['eu'] },
          ],
          note: '',
        })
      }),
    ),
  )

  it.effect(
    'shows why an image or a diagram cannot be shown, in its place, and does not retry what the home refused',
    () =>
      onPhone((w) =>
        Effect.gen(function* () {
          yield* arrive(w, personal, [storeAsk])
          yield* w.refuseImage(
            w.take('fetchImage', loadsAskImage('shots/board.png')),
            'ask a-store holds no copy of /work/shots/board.png',
          )
          yield* renderDiagram(w, { error: 'Parse error on line 2' })
          yield* openFirstAsk(w)
          yield* w.expect(Locator.text('ask a-store holds no copy of /work/shots/board.png')).toExist()
          yield* w.expect(Locator.text('Diagram failed to render: Parse error on line 2')).toExist()
          yield* arrive(w, personal, [storeAsk])
          assert.deepStrictEqual(
            w.pending().filter((call) => call.kind === 'fetchImage'),
            [],
          )
        }),
      ),
  )

  it.effect(
    'tries an image again when its home comes back, after the connection dropped mid-load, and zooms it',
    () =>
      onPhone((w) =>
        Effect.gen(function* () {
          yield* arrive(w, personal, [storeAsk])
          yield* w.refuse(w.take('fetchImage', loadsAskImage('shots/board.png')), 'Mac went offline')
          yield* renderDiagram(w, { svg: renderedSvg })
          yield* arrive(w, personal, [storeAsk])
          yield* loadImage(w, 'a-store', 'shots/board.png', board)
          yield* openFirstAsk(w)
          yield* w.press(role('imagebutton', 'Open the board full screen'))
          yield* w.expect(testId('zoom')).toExist()
          assert.include(yield* htmlIn(w, testId('zoom')), board)
          yield* w.press(role('button', 'Done'))
          yield* w.expect(testId('zoom')).toBeAbsent()
          yield* w.press(role('imagebutton', 'Open the diagram full screen'))
          assert.include(yield* htmlIn(w, testId('zoom')), 'data-diagram')
        }),
      ),
  )

  it.effect('loads an image the ask writes as an HTML img tag, as the desktop shows it', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        const htmlAsk = ask('a-html', 1, [
          {
            markdown:
              '<p align="center"><img src="shots/caf&eacute;&#45;board&amp;copy;.png" alt="the wide board" width="600"></p>',
            question: null,
          },
          { markdown: null, question: choiceQuestion },
        ])
        yield* arrive(w, personal, [htmlAsk])
        yield* loadImage(w, 'a-html', 'shots/café-board&copy;.png', board)
        yield* openFirstAsk(w)
        assert.strictEqual(yield* imageSource(w, 'the wide board'), board)
      }),
    ),
  )

  it.effect('loads a reference-style image from the definition in its part', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        yield* arrive(w, personal, [
          ask('a-ref', 1, [
            { markdown: 'The board:\n\n![the board][shot]\n\n[shot]: shots/board.png', question: null },
            { markdown: null, question: choiceQuestion },
          ]),
        ])
        yield* loadImage(w, 'a-ref', 'shots/board.png', board)
        yield* w.press(role('button', /Which store\?/))
        assert.strictEqual(yield* imageSource(w, 'the board'), board)
      }),
    ),
  )

  it.effect(
    "opens every picture of the ask in the gallery, in the ask's order, on the one pressed, and shows a clip's first frame inline",
    () =>
      onPhone((w) =>
        Effect.gen(function* () {
          yield* arrive(w, personal, [
            ask('a-pictures', 1, [
              {
                markdown:
                  'Did the left edge move?\n\n![real speed](shots/real.gif)\n\n![left edge at 10x](shots/edge.gif)',
                question: null,
              },
              {
                markdown: null,
                question: { ...choiceQuestion, context: '![frame by frame](shots/frames.png)' },
              },
            ]),
          ])
          yield* loadImage(w, 'a-pictures', 'shots/real.gif', blackThenWhite)
          yield* loadImage(w, 'a-pictures', 'shots/edge.gif', blackThenWhite)
          yield* loadImage(w, 'a-pictures', 'shots/frames.png', board)
          yield* openFirstAsk(w)
          assert.strictEqual(yield* imageSource(w, 'left edge at 10x'), blackAlone)
          assert.strictEqual(yield* imageSource(w, 'frame by frame'), board)
          yield* w.press(role('imagebutton', 'Open left edge at 10x full screen'))
          assert.deepStrictEqual(yield* galleryIn(w), {
            pictures: [
              { url: blackThenWhite, name: 'real speed' },
              { url: blackThenWhite, name: 'left edge at 10x' },
              { url: board, name: 'frame by frame' },
            ],
            at: 1,
          })
          yield* w.press(role('button', 'Done'))
          yield* w.expect(testId('zoom')).toBeAbsent()
        }),
      ),
  )

  it.effect(
    'keeps an answer in flight when the ask is left and opened again, and shows its failure there',
    () =>
      onPhone((w) =>
        Effect.gen(function* () {
          yield* arrive(w, personal, [storeAsk])
          yield* loadStoreVisuals(w)
          yield* openFirstAsk(w)
          yield* w.press(role('radio', /Redis/))
          const inFlight = answerRequest(w)
          yield* w.press(role('button', '‹ Queue'))
          yield* openFirstAsk(w)
          yield* w.expect(Locator.text('Sending…', { exact: true })).toExist()
          assert.deepStrictEqual(yield* w.prop(role('radio', /Postgres/), 'accessibilityState'), {
            checked: false,
            disabled: true,
          })
          yield* w.press(role('button', '‹ Queue'))
          yield* w.refuse(inFlight, 'Mac went offline')
          yield* openFirstAsk(w)
          yield* w.expect(Locator.text('Not sent: Mac went offline')).toExist()
          assert.strictEqual(w.sent('ask_answer').length, 1)
        }),
      ),
  )

  it.effect('shows what the agent added to an open ask as an update after its questions', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        const asked = ask('a-amended', 30, [
          { markdown: 'Deploys empty the cache.', question: null },
          { markdown: null, question: choiceQuestion },
        ])
        yield* arrive(w, personal, [asked])
        yield* openFirstAsk(w)
        yield* w.expect(testId('ask-amendment')).toBeAbsent()
        yield* arrive(w, personal, [
          {
            ...asked,
            parts: [
              ...asked.parts,
              {
                markdown: 'Redis is already running in staging.',
                question: null,
                amendedAt: now - 2 * 60_000,
              },
            ],
          },
        ])
        yield* w.expect(testId('ask-amendment')).toHaveText(/Updated 2m ago/)
        yield* w.expect(testId('ask-amendment')).toHaveText(/Redis is already running in staging\./)
      }),
    ),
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
          answeredBy: null,
        },
      }
      const afterGone = {
        ...ask('a-after-gone', 1, [{ markdown: null, question: choiceQuestion }], 'And the pool size?'),
        re: { askId: 'a-earlier', subject: null, answer: null, answeredAt: null, answeredBy: null },
      }
      const afterClient = { ...followUp, re: { ...followUp.re, answeredBy: 'Scout' } }
      yield* onPhone((w) =>
        Effect.gen(function* () {
          yield* arrive(w, personal, [followUp, afterGone])
          yield* openFirstAsk(w)
          yield* w.expect(testId('ask-follows')).toHaveText(/Follows Cache store · you answered 10m ago/)
          yield* w.expect(Locator.text('Answer: Postgres (the recommended choice)')).toBeAbsent()
          yield* w.press(role('button', /Follows Cache store/))
          yield* w.expect(testId('ask-follows')).toHaveText(/Answer: Postgres \(the recommended choice\)/)
        }),
      )
      yield* onPhone((w) =>
        Effect.gen(function* () {
          yield* arrive(w, personal, [afterGone])
          yield* openFirstAsk(w)
          yield* w.expect(testId('ask-follows')).toHaveText('Follows a-earlier')
        }),
      )
      yield* onPhone((w) =>
        Effect.gen(function* () {
          yield* arrive(w, personal, [afterClient])
          yield* openFirstAsk(w)
          yield* w.expect(testId('ask-follows')).toHaveText(/Follows Cache store · Scout answered 10m ago/)
        }),
      )
    }),
  )

  it.effect('says so when the ask on screen is withdrawn', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        yield* arrive(w, personal, [ask('a-plain', 1, [{ markdown: null, question: choiceQuestion }])])
        yield* openFirstAsk(w)
        yield* arrive(w, personal, [])
        yield* w.expect(Locator.text('This ask was withdrawn or closed.')).toExist()
        yield* w.press(role('button', 'Back to the queue'))
        yield* w.expect(role('header', 'Queue')).toExist()
      }),
    ),
  )

  it.effect('names the files of an answer sent from the desktop', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        const plain = ask('a-plain', 1, [{ markdown: null, question: choiceQuestion }])
        yield* arrive(w, personal, [plain])
        yield* openFirstAsk(w)
        yield* arrive(w, personal, [
          {
            ...plain,
            reply: {
              answers: [],
              note: 'See the shot.',
              files: ['Pasted screenshot.png', 'hit-rate.txt'],
              dismissed: false,
              answeredAt: now,
            },
          },
        ])
        for (const shown of ['See the shot.', 'Pasted screenshot.png', 'hit-rate.txt'])
          yield* w.expect(Locator.text(shown, { exact: true })).toExist()
      }),
    ),
  )

  it.effect('shows the condition the user put on a pick from the desktop', () =>
    onPhone((w) =>
      Effect.gen(function* () {
        const plain = ask('a-cond', 1, [{ markdown: null, question: choiceQuestion }])
        yield* arrive(w, personal, [plain])
        yield* openFirstAsk(w)
        yield* arrive(w, personal, [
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
              dismissed: false,
              answeredAt: now,
            },
          },
        ])
        yield* w.expect(Locator.text('Postgres', { exact: true })).toExist()
        yield* w.expect(Locator.text('Condition: skip the Windows VM step')).toExist()
      }),
    ),
  )

  it.effect(
    'shows conditional follow-up questions in order, preserves drafts across toggles, omits hidden questions on send and reply, and cascades recommendations',
    () =>
      onPhone((w) =>
        Effect.gen(function* () {
          const conditionalAsk = ask(
            'a-cond-chain',
            2,
            [
              {
                markdown: null,
                question: {
                  ...choiceQuestion,
                  key: 'mode',
                  prompt: 'Which mode?',
                  choices: [
                    { label: 'Simple', description: null },
                    { label: 'Custom', description: null },
                  ],
                  recommended: 'Custom',
                },
              },
              {
                markdown: null,
                question: {
                  ...choiceQuestion,
                  key: 'env',
                  prompt: 'Which environment?',
                  choices: [
                    { label: 'Staging', description: null },
                    { label: 'Prod', description: null },
                  ],
                  recommended: 'Prod',
                  when: [{ key: 'mode', op: 'eq', value: 'Custom' }],
                },
              },
              {
                markdown: null,
                question: {
                  key: 'workers',
                  kind: 'number',
                  prompt: 'How many workers?',
                  context: null,
                  choices: [],
                  recommended: '8',
                  default: null,
                  when: [{ key: 'env', op: 'neq', value: 'Staging' }],
                  number: { integer: true, min: 1, max: 16 },
                },
              },
              {
                markdown: null,
                question: {
                  key: 'notes',
                  kind: 'text',
                  prompt: 'Any rollout notes?',
                  context: null,
                  choices: [],
                  recommended: null,
                  default: null,
                  when: [],
                  number: null,
                },
              },
            ],
            'Rollout config',
          )
          yield* arrive(w, personal, [conditionalAsk])
          yield* openFirstAsk(w)

          // Initially only mode (1) and notes (2) are visible.
          yield* w.expect(testId('ask-question-mode')).toExist()
          yield* w.expect(testId('ask-question-env')).toBeAbsent()
          yield* w.expect(testId('ask-question-workers')).toBeAbsent()
          yield* w.expect(testId('ask-question-notes')).toHaveText(/2\s+Any rollout notes\?/)

          // Reveal chain: Custom -> env appears -> Prod -> workers appears.
          yield* w.press(role('radio', 'Custom'))
          yield* w.expect(testId('ask-question-env')).toHaveText(/2\s+Which environment\?/)
          yield* w.expect(testId('ask-question-workers')).toBeAbsent()
          yield* w.press(role('radio', 'Prod'))
          yield* w.expect(testId('ask-question-workers')).toHaveText(/3\s+How many workers\?/)
          yield* w.expect(testId('ask-question-notes')).toHaveText(/4\s+Any rollout notes\?/)
          yield* w.type(textbox('How many workers?'), '12')

          // Switching mode back to Simple cascades hiding both env and workers, while preserving their drafts.
          yield* w.press(role('radio', 'Simple'))
          yield* w.expect(testId('ask-question-env')).toBeAbsent()
          yield* w.expect(testId('ask-question-workers')).toBeAbsent()
          yield* w.expect(testId('ask-question-notes')).toHaveText(/2\s+Any rollout notes\?/)

          // Switching back to Custom restores env=Prod and workers=12.
          yield* w.press(role('radio', 'Custom'))
          yield* w.expect(testId('ask-question-workers')).toExist()
          assert.strictEqual(yield* w.prop(textbox('How many workers?'), 'value'), '12')

          // Switching to Simple again and sending omits hidden env and workers.
          yield* w.press(role('radio', 'Simple'))
          yield* w.press(testId('ask-send'))
          assert.deepStrictEqual(sentAnswer(w), {
            pairingId: personal.id,
            cmd: 'ask_answer',
            ask_id: 'a-cond-chain',
            answers: [{ key: 'mode', picked: ['Simple'] }],
            note: '',
          })
          yield* answered(w)

          // Replied view omits inactive conditional questions.
          yield* arrive(w, personal, [conditionalAsk])
          yield* openFirstAsk(w)
          yield* arrive(w, personal, [
            {
              ...conditionalAsk,
              reply: {
                answers: [{ key: 'mode', picked: ['Simple'], other: '', text: '', condition: '', files: [] }],
                note: '',
                files: [],
                dismissed: false,
                answeredAt: now,
              },
            },
          ])
          yield* w.expect(testId('ask-question-mode')).toExist()
          yield* w.expect(testId('ask-question-env')).toBeAbsent()
          yield* w.expect(testId('ask-question-workers')).toBeAbsent()
          yield* w.expect(testId('ask-question-notes')).toHaveText(/2\s+Any rollout notes\?/)
          yield* w.press(role('button', '‹ Queue'))

          yield* arrive(w, personal, [conditionalAsk])
          yield* openFirstAsk(w)
          // Iterative Accept all recommended selects mode=Custom, env=Prod, workers=8 in document order.
          yield* w.press(testId('ask-accept-recommended'))
          yield* w.expect(testId('ask-question-workers')).toExist()
          assert.strictEqual(yield* w.prop(textbox('How many workers?'), 'value'), '8')
          yield* w.press(testId('ask-send'))
          assert.deepStrictEqual(sentAnswer(w), {
            pairingId: personal.id,
            cmd: 'ask_answer',
            ask_id: 'a-cond-chain',
            answers: [
              { key: 'mode', picked: ['Custom'] },
              { key: 'env', picked: ['Prod'] },
              { key: 'workers', picked: [], text: '8' },
            ],
            note: '',
          })
          yield* answered(w)
        }),
      ),
  )

  it.effect(
    'validates numeric bounds inline, blocks send on partial or out-of-range edits, and sends valid numbers',
    () =>
      onPhone((w) =>
        Effect.gen(function* () {
          const numAsk = ask(
            'a-num',
            1,
            [
              {
                markdown: null,
                question: {
                  key: 'workers',
                  kind: 'number',
                  prompt: 'How many workers?',
                  context: null,
                  choices: [],
                  recommended: '4',
                  default: null,
                  when: [],
                  number: { integer: true, min: 1, max: 16 },
                },
              },
              {
                markdown: null,
                question: {
                  key: 'offset',
                  kind: 'number',
                  prompt: 'Drift offset?',
                  context: null,
                  choices: [],
                  recommended: null,
                  default: null,
                  when: [],
                  number: { integer: false, min: -5, max: 5 },
                },
              },
              {
                markdown: null,
                question: {
                  key: 'ratio',
                  kind: 'number',
                  prompt: 'Cache ratio?',
                  context: null,
                  choices: [],
                  recommended: null,
                  default: null,
                  when: [],
                  number: { integer: false, min: 0, max: 1 },
                },
              },
            ],
            'Tuning',
          )
          yield* arrive(w, personal, [numAsk])
          yield* openFirstAsk(w)
          yield* w.expect(testId('ask-question-workers-hint')).toHaveText('Whole number · 1–16')
          assert.strictEqual(yield* w.prop(textbox('How many workers?'), 'keyboardType'), 'number-pad')
          assert.strictEqual(
            yield* w.prop(textbox('Drift offset?'), 'keyboardType'),
            'numbers-and-punctuation',
          )
          assert.strictEqual(
            yield* w.prop(textbox('Cache ratio?'), 'keyboardType'),
            'numbers-and-punctuation',
          )

          // Fractional value on integer question blocks send with inline error.
          yield* w.type(textbox('How many workers?'), '3.5')
          yield* w.expect(testId('ask-question-workers-error')).toHaveText('Enter a whole number')
          assert.deepStrictEqual(yield* w.prop(testId('ask-send'), 'accessibilityState'), { disabled: true })

          // Partial decimal edit like "3." blocks send without erasing the draft.
          yield* w.type(textbox('Drift offset?'), '3.')
          yield* w.expect(testId('ask-question-offset-error')).toHaveText('Enter a number')
          assert.strictEqual(yield* w.prop(textbox('Drift offset?'), 'value'), '3.')

          // Out of range blocks send.
          yield* w.type(textbox('How many workers?'), '20')
          yield* w.expect(testId('ask-question-workers-error')).toHaveText('Must be between 1 and 16')
          yield* w.type(textbox('Drift offset?'), '-2.5')
          yield* w.expect(testId('ask-question-offset-error')).toBeAbsent()
          assert.deepStrictEqual(yield* w.prop(testId('ask-send'), 'accessibilityState'), { disabled: true })

          // Fixing workers enables send and sends both numbers.
          yield* w.type(textbox('How many workers?'), '8')
          yield* w.expect(testId('ask-question-workers-error')).toBeAbsent()
          assert.deepStrictEqual(yield* w.prop(testId('ask-send'), 'accessibilityState'), { disabled: false })
          yield* w.press(testId('ask-send'))
          assert.deepStrictEqual(sentAnswer(w), {
            pairingId: personal.id,
            cmd: 'ask_answer',
            ask_id: 'a-num',
            answers: [
              { key: 'workers', picked: [], text: '8' },
              { key: 'offset', picked: [], text: '-2.5' },
            ],
            note: '',
          })
          yield* answered(w)
        }),
      ),
  )
})

describe('attaching photos and files in an ask', () => {
  const fileQuestion = (
    key = 'q1',
    prompt = 'Attach screenshots',
    when: Question['when'] = [],
  ): Question => ({
    key,
    kind: 'file',
    prompt,
    context: null,
    choices: [],
    recommended: null,
    default: null,
    when,
    number: null,
  })

  const pickedPhoto = (name: string, path: string, size = 1200) => ({
    name,
    uri: `file:///cache/attn-files/uploads/${path}`,
    path,
    size,
    mediaType: 'image/png',
    isImage: true,
    width: 1000,
    height: 750,
  })

  const pickedFile = (name: string, path: string, mediaType = 'application/pdf', size = 2400) => ({
    name,
    uri: `file:///cache/attn-files/uploads/${path}`,
    path,
    size,
    mediaType,
    isImage: false,
  })

  const atApi = <E>(
    api: number,
    body: (w: World) => Effect.Effect<void, E, TestHost.TestHost>,
    pairings: ReadonlyArray<Pairing> = [personal],
  ) =>
    phone({ pairings }, (w) =>
      Effect.gen(function* () {
        for (const pairing of pairings) yield* w.home(pairing).welcome(api)
        yield* body(w)
      }),
    )

  const pickInto = (
    w: World,
    attachTestId: string,
    source: 'photos' | 'camera' | 'files' | 'paste',
    label: string,
    files: ReadonlyArray<ReturnType<typeof pickedPhoto> | ReturnType<typeof pickedFile>>,
  ) =>
    Effect.gen(function* () {
      yield* w.press(testId(attachTestId))
      yield* w.expect(testId('attach-sheet')).toExist()
      yield* w.press(role('button', label))
      yield* w.expect(testId('attach-sheet')).toBeAbsent()
      yield* w.answer(
        w.take('pickAttachments', (call) => call.source === source && call.mode === 'ask'),
        files,
      )
    })

  it.effect(
    'keeps computer-only fallback below homeAttachmentsApi and enables file question and note attach at api 54',
    () =>
      Effect.gen(function* () {
        const fileAsk = ask('a-file', 1, [{ markdown: null, question: fileQuestion() }], 'Send the log')
        yield* atApi(homeAttachmentsApi - 1, (w) =>
          Effect.gen(function* () {
            yield* arrive(w, personal, [fileAsk])
            yield* openFirstAsk(w)
            yield* w.expect(testId('ask-file-elsewhere')).toHaveText('Answer this in attn on your computer.')
            yield* w.expect(testId('ask-attach-q1')).toBeAbsent()
            yield* w.expect(testId('ask-attach-note')).toBeAbsent()
          }),
        )
        yield* atApi(homeAttachmentsApi, (w) =>
          Effect.gen(function* () {
            yield* arrive(w, personal, [fileAsk])
            yield* openFirstAsk(w)
            yield* w.expect(testId('ask-file-elsewhere')).toBeAbsent()
            yield* w.expect(testId('ask-attach-q1')).toExist()
            yield* w.expect(testId('ask-attach-note')).toExist()
          }),
        )
      }),
  )

  it.effect(
    'uploads photos, PDFs, and unsupported TIFFs to file questions and notes, previews images in ZoomView, and submits attachment ids',
    () =>
      atApi(homeAttachmentsApi, (w) =>
        Effect.gen(function* () {
          const fileAsk = ask('a-up', 1, [{ markdown: null, question: fileQuestion() }], 'Send evidence')
          yield* arrive(w, personal, [fileAsk])
          yield* openFirstAsk(w)
          w.setUploadDataUrl('screen.png', 'data:image/png;base64,SCREENPNG')

          yield* pickInto(w, 'ask-attach-q1', 'photos', 'Photo Library', [
            pickedPhoto('screen.png', 'screen.png', 1600),
            pickedFile('guide.pdf', 'guide.pdf', 'application/pdf', 3200),
          ])
          yield* pickInto(w, 'ask-attach-note', 'files', 'Choose file', [
            pickedFile('scan.tiff', 'scan.tiff', 'image/tiff', 5000),
          ])

          yield* w.expect(testId('ask-attachment-image')).toHaveCount(1)
          yield* w.expect(testId('ask-attachment-file')).toHaveCount(2)
          yield* w.expect(Locator.text('Uploading attachments…')).toExist()
          assert.deepStrictEqual(yield* w.prop(testId('ask-send'), 'accessibilityState'), { disabled: true })

          const [imgUp, pdfUp, tiffUp] = w.uploads()
          assert.deepStrictEqual(imgUp!.owner, { kind: 'ask', id: 'a-up' })
          yield* imgUp!.progress(800, 1600)
          yield* w.expect(Locator.text('50%')).toExist()

          yield* w.press(role('imagebutton', 'screen.png'))
          assert.deepStrictEqual(yield* galleryIn(w), {
            pictures: [{ url: 'data:image/png;base64,SCREENPNG', name: 'screen.png' }],
            at: 0,
          })
          yield* w.press(Locator.inside(testId('zoom'), role('button', 'Done')))
          yield* w.expect(testId('zoom')).toBeAbsent()

          yield* imgUp!.finish({ mediaType: 'image/png', width: 1000, height: 750 })
          yield* pdfUp!.finish({ mediaType: 'application/pdf' })
          yield* tiffUp!.finish({ mediaType: 'image/tiff' })
          yield* w.expect(Locator.text('Uploading attachments…')).toBeAbsent()
          assert.deepStrictEqual(yield* w.prop(testId('ask-send'), 'accessibilityState'), { disabled: false })

          yield* w.press(testId('ask-send'))
          assert.deepStrictEqual(sentAnswer(w), {
            pairingId: personal.id,
            cmd: 'ask_answer',
            ask_id: 'a-up',
            answers: [{ key: 'q1', picked: [], attachments: [imgUp!.attachmentId, pdfUp!.attachmentId] }],
            attachments: [tiffUp!.attachmentId],
            note: '',
          })
          yield* answered(w)
          assert.sameMembers(w.removedUploads(), ['screen.png', 'guide.pdf', 'scan.tiff'])
        }),
      ),
  )

  it.effect(
    'switches a tell between Dismiss and Send on note attach, recovers from 1-hour expiry with a fresh UUID, aborts removals, and resumes transient failures on reconnect',
    () =>
      atApi(homeAttachmentsApi, (w) =>
        Effect.gen(function* () {
          const tell = ask('a-tell', 1, [{ markdown: 'Build finished.', question: null }], 'Heads up')
          yield* arrive(w, personal, [tell])
          yield* openFirstAsk(w)
          yield* w.expect(testId('ask-dismiss')).toExist()

          yield* pickInto(w, 'ask-attach-note', 'paste', 'Paste photo', [])
          yield* w.expect(Locator.text('No image on the clipboard.')).toExist()

          yield* pickInto(w, 'ask-attach-note', 'photos', 'Photo Library', [
            pickedPhoto('proof.png', 'proof.png', 1000),
            pickedPhoto('abort.png', 'abort.png', 1000),
          ])
          yield* w.expect(testId('ask-dismiss')).toBeAbsent()
          yield* w.expect(testId('ask-send')).toExist()

          const [proofUp, abortUp] = w.uploads()
          yield* w.press(role('button', 'Remove abort.png'))
          assert.isTrue(abortUp!.aborted)
          assert.deepInclude(w.discarded(), { pairingId: personal.id, attachmentId: abortUp!.attachmentId })
          assert.include(w.removedUploads(), 'abort.png')

          yield* proofUp!.fail('network lost', false)
          yield* w.home(personal).lost('offline')
          yield* w.home(personal).welcome(homeAttachmentsApi)
          assert.lengthOf(w.uploads(), 3)
          assert.strictEqual(w.uploads()[2]!.attachmentId, proofUp!.attachmentId)
          yield* w.uploads()[2]!.finish()

          yield* w.type(textbox('Note'), 'Keep this note')
          yield* w.press(testId('ask-send'))
          yield* w.replyTo(answerRequest(w), {
            event: 'ask_answer_result',
            error: `attachment ${proofUp!.attachmentId} (proof.png) is discarded, expected ready`,
          })
          assert.strictEqual(yield* w.prop(textbox('Note'), 'value'), 'Keep this note')
          yield* w.expect(Locator.text('Upload expired on home. Tap Retry to upload again.')).toExist()
          yield* w.expect(role('button', 'Retry proof.png')).toExist()
          assert.deepStrictEqual(yield* w.prop(testId('ask-send'), 'accessibilityState'), { disabled: true })

          yield* w.press(role('button', 'Retry proof.png'))
          assert.lengthOf(w.uploads(), 4)
          const freshUp = w.uploads()[3]!
          assert.notStrictEqual(freshUp.attachmentId, proofUp!.attachmentId)
          assert.match(freshUp.attachmentId, /^[0-9a-f-]{36}$/)
          yield* freshUp.finish()

          yield* w.press(testId('ask-send'))
          assert.deepStrictEqual(sentAnswer(w), {
            pairingId: personal.id,
            cmd: 'ask_answer',
            ask_id: 'a-tell',
            answers: [],
            attachments: [freshUp.attachmentId],
            note: 'Keep this note',
          })
          yield* answered(w)

          const tell2 = ask('a-tell-2', 1, [{ markdown: 'Another note.', question: null }], 'Second')
          yield* arrive(w, personal, [tell2])
          yield* openFirstAsk(w)
          yield* w.expect(testId('ask-dismiss')).toExist()
          yield* pickInto(w, 'ask-attach-note', 'files', 'Choose file', [
            pickedFile('x.txt', 'x.txt', 'text/plain', 40),
          ])
          yield* w.uploads().at(-1)!.finish()
          yield* w.expect(testId('ask-dismiss')).toBeAbsent()
          yield* w.press(role('button', 'Remove x.txt'))
          yield* w.expect(testId('ask-dismiss')).toExist()
        }),
      ),
  )

  it.effect(
    'handles one-tap asks, hidden conditional file questions, bot chat ask cards, and artifact answer sheets',
    () =>
      atApi(homeAttachmentsApi, (w) =>
        Effect.gen(function* () {
          const oneTapAsk = ask('a-one-tap', 2, [{ markdown: null, question: choiceQuestion }], 'Pick one')
          const conditionalAsk = ask(
            'a-cond-file',
            1,
            [
              {
                markdown: null,
                question: {
                  ...choiceQuestion,
                  key: 'mode',
                  prompt: 'Need evidence?',
                  choices: [
                    { label: 'Yes', description: null },
                    { label: 'No', description: null },
                  ],
                  recommended: null,
                },
              },
              {
                markdown: null,
                question: fileQuestion('proof', 'Attach evidence', [{ key: 'mode', op: 'eq', value: 'Yes' }]),
              },
            ],
            'Conditional files',
          )
          yield* arrive(w, personal, [oneTapAsk, conditionalAsk])

          yield* w.press(Locator.text('Pick one'))
          yield* pickInto(w, 'ask-attach-note', 'photos', 'Photo Library', [
            pickedPhoto('note.png', 'note.png', 800),
          ])
          const noteUp = w.uploads().at(-1)!
          yield* w.press(role('radio', /Postgres/))
          assert.isEmpty(w.sent('ask_answer'))
          yield* noteUp.finish()
          yield* w.press(role('radio', /Postgres/))
          assert.deepStrictEqual(sentAnswer(w), {
            pairingId: personal.id,
            cmd: 'ask_answer',
            ask_id: 'a-one-tap',
            answers: [{ key: 'q1', picked: ['Postgres'] }],
            attachments: [noteUp.attachmentId],
            note: '',
          })
          yield* answered(w)

          yield* w.press(Locator.text('Conditional files'))
          yield* w.press(role('radio', /Yes/))
          yield* pickInto(w, 'ask-attach-proof', 'photos', 'Photo Library', [
            pickedPhoto('hidden.png', 'hidden.png', 900),
          ])
          const hiddenUp = w.uploads().at(-1)!
          yield* hiddenUp.finish()
          yield* w.press(role('radio', /No/))
          yield* w.expect(testId('ask-question-proof')).toBeAbsent()
          yield* w.press(testId('ask-send'))
          assert.deepStrictEqual(sentAnswer(w), {
            pairingId: personal.id,
            cmd: 'ask_answer',
            ask_id: 'a-cond-file',
            answers: [{ key: 'mode', picked: ['No'] }],
            note: '',
          })
          yield* answered(w)
          assert.deepInclude(w.discarded(), { pairingId: personal.id, attachmentId: hiddenUp.attachmentId })
          assert.include(w.removedUploads(), 'hidden.png')

          const botSession: QueueSession = {
            ...session('s-bot', 'Mira', 'idle'),
            kind: 'chat',
            bot: 'b-mira',
            description: 'Helper',
          }
          const botAsk: PhoneAsk = {
            ...ask(
              'a-bot-file',
              1,
              [{ markdown: null, question: fileQuestion('q1', 'Drop the crash log') }],
              'Crash log',
            ),
            sessionId: 's-bot',
            bot: 'b-mira',
          }
          yield* w.home(personal).sessions([botSession])
          yield* arrive(w, personal, [botAsk])
          yield* w.press(testId('bot-entry'))
          yield* w.showChat({
            status: { _tag: 'Live' },
            state: { status: 'idle' },
            rows: [
              {
                _tag: 'card',
                id: 'card-a-bot-file',
                entry: 1,
                module: 'bots',
                screen: 'question',
                subject: { ask: 'a-bot-file' },
                text: 'Crash log',
              },
            ],
            older: { more: false, reading: false },
            unfolded: new Map(),
            waiting: { calls: [], known: true },
          })
          yield* w.expect(testId('chat-question')).toExist()
          yield* pickInto(w, 'ask-attach-q1', 'files', 'Choose file', [
            pickedFile('crash.log', 'crash.log', 'text/plain', 512),
          ])
          const crashUp = w.uploads().at(-1)!
          yield* crashUp.finish()
          yield* w.press(testId('ask-send'))
          assert.deepStrictEqual(sentAnswer(w), {
            pairingId: personal.id,
            cmd: 'ask_answer',
            ask_id: 'a-bot-file',
            answers: [{ key: 'q1', picked: [], attachments: [crashUp.attachmentId] }],
            note: '',
          })
          yield* answered(w)
          yield* w.press(role('button', 'Back'))

          const artAsk = ask(
            'a-art-file',
            1,
            [
              { markdown: 'Inspect [the layout](attn://artifact/art-1).', question: null },
              { markdown: null, question: fileQuestion('q1', 'Attach a mockup') },
            ],
            'Layout review',
          )
          yield* arrive(w, personal, [artAsk])
          yield* w.press(Locator.text('Layout review'))
          yield* w.press(role('link', 'the layout'))
          const htmlBytes = new TextEncoder().encode('<!doctype html><p>Layout</p>')
          yield* w.replyTo(w.home(personal).request('artifact_get'), {
            event: 'artifact_chunk',
            artifact_id: 'art-1',
            version: 1,
            offset: 0,
            size: htmlBytes.length,
            sha256: bytesToHex(sha256(htmlBytes)),
            policy: "default-src data: blob: 'unsafe-inline'; form-action 'none'; base-uri 'none'",
            data_base64: toBase64(htmlBytes),
          })
          assert.isAtLeast(homeAttachmentsApi, homeArtifactsApi)
          yield* w.press(role('button', 'Answer'))
          w.setUploadDataUrl('mock.png', 'data:image/png;base64,MOCKPNG')
          yield* pickInto(w, 'ask-attach-q1', 'photos', 'Photo Library', [
            pickedPhoto('mock.png', 'mock.png', 700),
          ])
          const mockUp = w.uploads().at(-1)!
          yield* mockUp.finish()
          yield* w.press(role('imagebutton', 'mock.png'))
          assert.deepStrictEqual(yield* galleryIn(w), {
            pictures: [{ url: 'data:image/png;base64,MOCKPNG', name: 'mock.png' }],
            at: 0,
          })
          yield* w.press(Locator.inside(testId('zoom'), role('button', 'Done')))
          yield* w.press(testId('ask-send'))
          assert.deepStrictEqual(sentAnswer(w), {
            pairingId: personal.id,
            cmd: 'ask_answer',
            ask_id: 'a-art-file',
            answers: [{ key: 'q1', picked: [], attachments: [mockUp.attachmentId] }],
            artifacts_seen: [{ artifact_id: 'art-1', version: 1 }],
            note: '',
          })
          yield* answered(w)
        }),
      ),
  )

  for (const files of [
    ['Other.png', 'Screenshot.png'],
    ['Other.png', 'Other.png', 'Screenshot.png'],
    ['Screenshot.png', 'Screenshot.png'],
  ]) {
    it.effect(`counts replied ask files with multiplicity for [${files.join(', ')}]`, () =>
      onPhone((w) =>
        Effect.gen(function* () {
          const shown = ask(
            'a-reply',
            2,
            [{ markdown: null, question: fileQuestion('q1', 'Attach the first screenshot') }],
            'Replied files',
          )
          yield* arrive(w, personal, [shown])
          yield* openFirstAsk(w)
          yield* arrive(w, personal, [
            {
              ...shown,
              reply: {
                answers: [
                  { key: 'q1', picked: [], other: '', text: '', condition: '', files: ['Screenshot.png'] },
                ],
                note: 'Extra files attached to the note.',
                files,
                dismissed: false,
                answeredAt: now,
              },
            },
          ])
          yield* w.expect(testId('ask-question-q1')).toHaveText(/Screenshot\.png/)
          const otherCount = files.filter((file) => file === 'Other.png').length
          const shotCount = files.filter((file) => file === 'Screenshot.png').length
          if (otherCount > 0) yield* w.expect(Locator.text('Other.png')).toHaveCount(otherCount)
          yield* w.expect(Locator.text('Screenshot.png')).toHaveCount(shotCount)
        }),
      ),
    )
  }

  it.effect('retries unsent ask attachment discards on reconnect after offline removal or lost discard', () =>
    atApi(homeAttachmentsApi, (w) =>
      Effect.gen(function* () {
        const shown = ask(
          'a-offline-discard',
          2,
          [{ markdown: null, question: fileQuestion('q1', 'Attach logs or screenshot') }],
          'Offline discard',
        )
        yield* arrive(w, personal, [shown])
        yield* openFirstAsk(w)

        yield* pickInto(w, 'ask-attach-q1', 'photos', 'Photo Library', [
          pickedPhoto('offline-q.png', 'offline-q.png', 1_000_000),
        ])
        const qUp = w.uploads().at(-1)!
        yield* qUp.progress(500_000, 1_000_000)

        yield* pickInto(w, 'ask-attach-note', 'files', 'Choose file', [
          pickedFile('drop-note.pdf', 'drop-note.pdf', 'application/pdf', 2_000_000),
        ])
        const noteUp = w.uploads().at(-1)!
        w.failDiscard(noteUp.attachmentId, 'lost')

        const beforeNoteRemove = w.discarded().length
        yield* w.press(role('button', 'Remove drop-note.pdf'))
        assert.strictEqual(w.discarded().length, beforeNoteRemove + 1)

        yield* w.home(personal).offline()
        yield* qUp.fail('Mac went offline', false)
        yield* w.press(role('button', 'Remove offline-q.png'))
        assert.include(w.removedUploads(), 'offline-q.png')
        assert.strictEqual(w.discarded().length, beforeNoteRemove + 1)

        const beforeReconnect = w.discarded().length
        yield* w.home(personal).welcome(homeAttachmentsApi)
        assert.sameDeepMembers(w.discarded().slice(beforeReconnect), [
          { pairingId: personal.id, attachmentId: noteUp.attachmentId },
          { pairingId: personal.id, attachmentId: qUp.attachmentId },
        ])

        const afterReconnect = w.discarded().length
        yield* w.home(personal).welcome(homeAttachmentsApi)
        assert.strictEqual(w.discarded().length, afterReconnect)
      }),
    ),
  )
})
