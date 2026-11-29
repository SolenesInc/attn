import { Scene } from 'foldkit'
import { describe, expect, it } from 'vitest'
import {
  CopyText,
  GetAskSeedMentions,
  GetSeed,
  LoadImage,
  Message,
  PinchZoom,
  RenderDiagram,
  SendAnswer,
  update,
  view,
  type Model,
} from '../main'
import type { Pairing } from 'attn-phone-core/pairing'
import type { Part, PhoneAsk, Question } from 'attn-phone-core/asks/ask'

const personal: Pairing = {
  id: 'mac/p-personal',
  cloud: 'https://cloud.attn.codes',
  homeId: 'mac',
  homeNoisePub: 'key',
  homeName: 'Mac',
  profileId: 'p-personal',
  profileName: 'personal',
  pairedAt: Date.parse('2026-11-01T09:00:00Z'),
}
const linux: Pairing = {
  ...personal,
  id: 'box/p-default',
  homeId: 'box',
  homeName: 'Box',
  profileName: 'default',
}

const now = Date.parse('2026-11-02T12:00:00Z')

const online = (...pairings: ReadonlyArray<Pairing>): Model => ({
  screen: 'queue',
  seedTrail: [],
  seedPage: { status: 'loading' },
  seedNotes: {},
  seedMove: null,
  openAsk: null,
  drafts: {},
  answering: {},
  crewStarts: {},
  waitRequests: {},
  images: {},
  diagrams: {},
  zoom: null,
  copied: null,
  forgets: {},
  openSession: null,
  composers: {},
  terminalStatus: '',
  fullHeight: 800,
  keyboardHeight: 0,
  loaded: true,
  foreground: true,
  homes: pairings.map((pairing) => ({
    pairing,
    api: 4,
    link: 1,
    status: 'online',
    reason: '',
    revoked: false,
    sessions: [],
    crewBetweenSessions: [],
    listed: true,
    asks: [],
    garden: [],
  })),
  pairingFlow: 'idle',
  pairingMessage: '',
  typedCode: '',
  pushToken: null,
  pushNote: '',
  pushRefusals: {},
  now,
})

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

const entries = (testId: string, html: Parameters<ReturnType<typeof Scene.getAllByTestId>>[0]) =>
  Scene.getAllByTestId(testId)(html).map(Scene.textContent)

const arrive = (pairing: Pairing, asks: ReadonlyArray<PhoneAsk>) =>
  Scene.Subscription.emit(Message.ReceivedAsks({ pairingId: pairing.id, asks }))

const loadStoreVisuals = Scene.Command.resolveAll(
  [
    LoadImage({ pairingId: personal.id, askId: 'a-store', src: 'shots/board.png' }),
    Message.LoadedImage({ key: `${personal.id}\na-store\nshots/board.png`, url: 'blob:board' }),
  ],
  [
    RenderDiagram({ code: diagram }),
    Message.RenderedDiagram({ code: diagram, svg: '<svg data-diagram="1"></svg>', width: 0 }),
  ],
)

describe('asks on the phone', () => {
  it('opens a mentioned seed and returns to the unfinished ask', () => {
    const start = online(personal)
    const current = { ...start, homes: start.homes.map((home) => ({ ...home, api: 9 })) }
    const linked = ask('a-linked', 1, [
      { markdown: 'Read old-work and `old-work`.', question: null },
      { markdown: null, question: choiceQuestion },
    ])
    const mentions = [{ text: 'old-work', seed_id: 's-abcdef' }]
    Scene.scene(
      { update, view },
      Scene.given(current),
      arrive(personal, [linked]),
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      Scene.Command.resolve(
        GetAskSeedMentions({ pairingId: personal.id, askId: linked.id, version: 1 }),
        Message.LoadedMentions({ pairingId: personal.id, askId: linked.id, version: 1, mentions }),
      ),
      Scene.type(Scene.role('textbox', { name: 'Note' }), 'Keep my draft'),
      Scene.click(Scene.role('button', { name: 'old-work' })),
      Scene.Command.resolve(
        GetSeed({ pairingId: personal.id, seedId: 's-abcdef' }),
        Message.FailedSeed({ pairingId: personal.id, seedId: 's-abcdef', message: 'Unavailable' }),
      ),
      Scene.click(Scene.role('button', { name: '‹ Ask' })),
      Scene.Command.resolve(
        GetAskSeedMentions({ pairingId: personal.id, askId: linked.id, version: 2 }),
        Message.LoadedMentions({ pairingId: personal.id, askId: linked.id, version: 2, mentions }),
      ),
      Scene.expect(Scene.role('textbox', { name: 'Note' })).toHaveValue('Keep my draft'),
      Scene.Subscription.emit(Message.ReceivedGarden({ pairingId: personal.id, seeds: [] })),
      Scene.Command.resolve(
        GetAskSeedMentions({ pairingId: personal.id, askId: linked.id, version: 3 }),
        Message.LoadedMentions({ pairingId: personal.id, askId: linked.id, version: 3, mentions: [] }),
      ),
      Scene.expect(Scene.role('button', { name: 'old-work' })).not.toExist(),
    )
  })
  it('shows each shell command with Copy and the machine and folder it runs in, and copies its text', () => {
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
    Scene.scene(
      { update, view },
      Scene.given(online(personal)),
      arrive(personal, [checks]),
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      Scene.tap((simulation) => {
        expect(entries('ask-command-place', simulation.html)).toEqual(['far · /srv/shop', 'far · /far/agent'])
        expect(entries('ask-command', simulation.html)).toHaveLength(2)
      }),
      Scene.click(Scene.first(Scene.all.role('button', { name: 'Copy' }))),
      Scene.Command.expectExact(CopyText({ text: 'make check' })),
      Scene.Command.resolve(CopyText({ text: 'make check' }), Message.CopiedText({ text: 'make check' })),
      Scene.tap((simulation) => {
        expect(
          Scene.getAllByRole('button', { name: /^Cop/ })(simulation.html).map(Scene.textContent),
        ).toEqual(['Copied', 'Copy'])
      }),
      Scene.click(Scene.last(Scene.all.role('button', { name: 'Copy' }))),
      Scene.Command.resolve(
        CopyText({ text: 'ls -la' }),
        Message.FailedCopy({ text: 'ls -la', message: 'Write permission denied.' }),
      ),
      Scene.tap((simulation) => {
        expect(
          Scene.getAllByRole('button', { name: /^Cop/ })(simulation.html).map(Scene.textContent),
        ).toEqual(['Copy', 'Copy'])
      }),
      Scene.expect(Scene.testId('ask-command-copy-error')).toHaveText('Not copied: Write permission denied.'),
      Scene.click(Scene.role('button', { name: '‹ Queue' })),
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      Scene.expectAll(Scene.all.testId('ask-command-copy-error')).toHaveCount(0),
    )
  })

  it('uses the first fence token as the command address, falls back to runsAt, and omits an empty machine name', () => {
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
    Scene.scene(
      { update, view },
      Scene.given(online(personal)),
      arrive(personal, [checks]),
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      Scene.tap((simulation) => {
        expect(entries('ask-file', simulation.html)).toEqual(['the plan /srv/shop/notes/plan.md'])
        expect(entries('ask-command-place', simulation.html)).toEqual([
          'far · /srv/shop',
          'far · /far/agent',
          '/tmp/app',
        ])
      }),
    )
  })

  it('shows a link to a file as the machine and the path the home placed it at, not as a link', () => {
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
    Scene.scene(
      { update, view },
      Scene.given(online(personal)),
      arrive(personal, [planned]),
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      Scene.tap((simulation) => {
        expect(entries('ask-file', simulation.html)).toEqual(['the plan far · /far/shop/notes/plan.md'])
      }),
      Scene.expect(Scene.role('link', { name: 'the plan' })).not.toExist(),
      Scene.expect(Scene.role('link', { name: 'the guide' })).toHaveAttr('href', 'https://example.com/guide'),
    )
  })
  it('shows the inline markdown of a subject, a prompt and its choices, and a link opens without picking', () => {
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
    const signing = ask('a-sign', 1, [{ markdown: null, question: signIn }], 'Sign in to *Sigma*')
    Scene.scene(
      { update, view },
      Scene.given(online(personal)),
      arrive(personal, [signing]),
      Scene.tap((simulation) => {
        expect(entries('ask-entry', simulation.html)[0]).toContain('Sign in to Sigma')
      }),
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      Scene.expect(Scene.role('heading', { name: 'Sign in to Sigma' })).toExist(),
      Scene.expect(Scene.role('link', { name: device })).toHaveAttr('href', device),
      Scene.expect(Scene.role('link', { name: 'the guide' })).toHaveAttr('href', guide),
      Scene.expect(Scene.role('radio', { name: /^Signed in/ })).toExist(),
      Scene.tap((simulation) => {
        const shown = Scene.getAllByTestId('ask-question-q1')(simulation.html)[0]!
        expect(Scene.textContent(shown)).not.toContain('**')
        expect(Scene.textContent(shown)).not.toContain('`')
      }),
      Scene.click(Scene.role('link', { name: 'the guide' })),
      Scene.expect(Scene.role('radio', { name: /^Signed in/ })).toHaveAttr('aria-checked', 'false'),
      Scene.click(Scene.role('radio', { name: /^Signed in/ })),
      Scene.Command.resolve(
        SendAnswer({
          pairingId: personal.id,
          askId: 'a-sign',
          answers: [{ key: 'q1', picked: ['**Signed in**'] }],
          note: '',
          toChief: false,
        }),
        Message.SentAnswer({ pairingId: personal.id, askId: 'a-sign' }),
      ),
    )
  })
  it('reads an image in a subject, a prompt or a choice as its alt text, with nothing to load or zoom', () => {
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
    Scene.scene(
      { update, view },
      Scene.given(online(personal)),
      arrive(personal, [inline]),
      Scene.Command.expectExact(LoadImage),
      Scene.Command.resolve(
        LoadImage({ pairingId: personal.id, askId: inline.id, src: 'shot.png' }),
        Message.LoadedImage({ key: `${personal.id}\na-pictured\nshot.png`, url: 'blob:shot' }),
      ),
      Scene.tap((simulation) => {
        expect(entries('ask-entry', simulation.html)[0]).toContain('Layout the subject shot')
      }),
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      Scene.expect(Scene.role('heading', { name: 'Layout the subject shot' })).toExist(),
      Scene.expect(Scene.role('img', { name: 'the context shot' })).toHaveAttr('src', 'blob:shot'),
      Scene.expect(Scene.role('img', { name: 'the prompt shot' })).not.toExist(),
      Scene.expect(Scene.role('img', { name: 'the wide shot' })).not.toExist(),
      Scene.expect(Scene.role('img', { name: 'the html shot' })).not.toExist(),
      Scene.expect(Scene.role('button', { name: /full screen/ })).toHaveAttr(
        'aria-label',
        'Open the context shot full screen',
      ),
      Scene.expect(Scene.role('radio', { name: /^Wide the wide shot/ })).toHaveAttr('aria-checked', 'false'),
      Scene.tap((simulation) => {
        const shown = Scene.textContent(Scene.getAllByTestId('ask-question-q1')(simulation.html)[0]!)
        expect(shown).toContain('Which layout reads easier? the prompt shot')
        expect(shown).toContain('as the html shot shows')
        expect(shown).not.toContain('Loading')
      }),
    )
  })
  it('lists the open asks of every home above the agents, oldest first', () => {
    Scene.scene(
      { update, view },
      Scene.given(online(personal, linux)),
      arrive(linux, [ask('a-new', 1, [{ markdown: null, question: choiceQuestion }], 'Ship it?')]),
      arrive(personal, [
        storeAsk,
        { ...ask('a-done', 30, []), reply: { answers: [], note: 'done', files: [], answeredAt: now } },
      ]),
      Scene.Command.resolveAll(
        [
          LoadImage({ pairingId: personal.id, askId: 'a-store', src: 'shots/board.png' }),
          Message.LoadedImage({ key: `${personal.id}\na-store\nshots/board.png`, url: 'blob:board' }),
        ],
        [
          RenderDiagram({ code: diagram }),
          Message.RenderedDiagram({ code: diagram, svg: '<svg></svg>', width: 0 }),
        ],
      ),
      Scene.tap((simulation) => {
        const asks = entries('ask-entry', simulation.html)
        expect(asks).toHaveLength(2)
        expect(asks[0]).toContain('Which store?')
        expect(asks[0]).toContain('cache-store · Mac · personal')
        expect(asks[0]).toContain('5m')
        expect(asks[1]).toContain('Ship it?')
        expect(asks[1]).toContain('Box · default')
      }),
      Scene.expect(Scene.text('2 waiting')).toExist(),
    )
  })

  it('answers a single-choice ask in one tap, with its image and diagram shown, and returns to the queue', () => {
    Scene.scene(
      { update, view },
      Scene.given(online(personal)),
      arrive(personal, [storeAsk]),
      loadStoreVisuals,
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      Scene.expect(Scene.text('Deploys empty the cache.')).toExist(),
      Scene.expect(Scene.role('img', { name: 'the board' })).toHaveAttr('src', 'blob:board'),
      Scene.expect(Scene.text('recommended')).toExist(),
      Scene.tap((simulation) => {
        const svg = Scene.getAllByTestId('ask-screen')(simulation.html)
        expect(JSON.stringify(svg)).toContain('data-diagram')
      }),
      Scene.click(Scene.role('radio', { name: /Redis/ })),
      Scene.Command.expectExact(SendAnswer),
      Scene.Command.resolve(
        SendAnswer({
          pairingId: personal.id,
          askId: 'a-store',
          answers: [{ key: 'q1', picked: ['Redis'] }],
          note: '',
          toChief: false,
        }),
        Message.SentAnswer({ pairingId: personal.id, askId: 'a-store' }),
      ),
      Scene.expect(Scene.text('Queue')).toExist(),
      Scene.expectAll(Scene.all.testId('ask-entry')).toHaveCount(1),
      arrive(personal, [{ ...storeAsk, reply: { answers: [], note: '', files: [], answeredAt: now } }]),
      Scene.expectAll(Scene.all.testId('ask-entry')).toHaveCount(0),
    )
  })

  it('says no agent will get a stranded answer, and that the Chief gets it when the profile has one', () => {
    const lost = { ...ask('a-lost', 3, [{ markdown: null, question: choiceQuestion }]), stranded: true }
    const sent = (toChief: boolean) =>
      Scene.Command.resolve(
        SendAnswer({
          pairingId: personal.id,
          askId: 'a-lost',
          answers: [{ key: 'q1', picked: ['Redis'] }],
          note: '',
          toChief,
        }),
        Message.SentAnswer({ pairingId: personal.id, askId: 'a-lost' }),
      )
    Scene.scene(
      { update, view },
      Scene.given(online(personal)),
      arrive(personal, [lost]),
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      Scene.expect(Scene.testId('ask-stranded')).toHaveText('No agent will get this answer'),
      Scene.expect(Scene.testId('ask-send')).toHaveText('Send'),
      Scene.click(Scene.role('radio', { name: /Redis/ })),
      sent(false),
    )
    Scene.scene(
      { update, view },
      Scene.given(online(personal)),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: personal.id,
          sessions: [],
          crewBetweenSessions: [{ crewMember: 'chief', name: 'Chief', chief: true }],
        }),
      ),
      arrive(personal, [lost]),
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      Scene.expect(Scene.testId('ask-stranded')).toHaveText('The asker is gone. The Chief gets your answer.'),
      Scene.expect(Scene.testId('ask-send')).toHaveText('Send to Chief'),
      Scene.click(Scene.role('radio', { name: /Redis/ })),
      sent(true),
      arrive(personal, [{ ...lost, stranded: false }]),
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      Scene.expectAll(Scene.all.testId('ask-stranded')).toHaveCount(0),
      Scene.expect(Scene.testId('ask-send')).toHaveText('Send'),
    )
  })

  it('says when an unanswered default falls due and which choice the agent takes', () => {
    const defaulted = ask('a-default', 5, [
      {
        markdown: null,
        question: { ...choiceQuestion, default: { choice: 'Postgres', dueAt: now + 90 * 60_000 } },
      },
    ])
    Scene.scene(
      { update, view },
      Scene.given(online(personal)),
      arrive(personal, [defaulted]),
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      Scene.tap((simulation) => {
        const [line] = entries('ask-default-due', simulation.html)
        expect(line).toMatch(/^No answer by .*\d:\d\d.*, and cache-store goes with Postgres$/)
      }),
    )
  })

  it('leaves a file question to attn on the computer and shows the files sent to it once replied', () => {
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
    Scene.scene(
      { update, view },
      Scene.given(online(personal)),
      arrive(personal, [fileAsk]),
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      Scene.expect(Scene.testId('ask-file-elsewhere')).toHaveText('Answer this in attn on your computer.'),
      arrive(personal, [
        {
          ...fileAsk,
          reply: {
            answers: [
              { key: 'q1', picked: ['Postgres'], other: '', text: '', condition: '', files: [] },
              { key: 'q2', picked: [], other: '', text: '', condition: '', files: ['Pasted screenshot.png'] },
            ],
            note: '',
            files: ['Pasted screenshot.png'],
            answeredAt: now,
          },
        },
      ]),
      Scene.expect(Scene.testId('ask-question-q2')).toContainText('Pasted screenshot.png'),
      Scene.expect(Scene.text('Not answered')).not.toExist(),
    )
  })

  it('sends a written answer and a note with Send, and keeps them when sending fails', () => {
    const textAsk = ask('a-name', 2, [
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
    ])
    Scene.scene(
      { update, view },
      Scene.given(online(personal)),
      arrive(personal, [textAsk]),
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      Scene.expect(Scene.testId('ask-send')).toBeDisabled(),
      Scene.click(Scene.role('button', { name: 'Use the suggestion' })),
      Scene.type(Scene.role('textbox', { name: 'Note' }), 'Short is fine.'),
      Scene.click(Scene.testId('ask-send')),
      Scene.Command.resolve(
        SendAnswer({
          pairingId: personal.id,
          askId: 'a-name',
          answers: [{ key: 'q1', picked: [], text: 'phone_asks' }],
          note: 'Short is fine.',
          toChief: false,
        }),
        Message.FailedAnswer({ pairingId: personal.id, askId: 'a-name', message: 'Mac is not connected' }),
      ),
      Scene.expect(Scene.text('Not sent: Mac is not connected')).toExist(),
      Scene.expect(Scene.role('textbox', { name: 'What should the flag be called?' })).toHaveValue(
        'phone_asks',
      ),
      Scene.expect(Scene.role('textbox', { name: 'Note' })).toHaveValue('Short is fine.'),
    )
  })

  it('selects every recommended answer with one tap and leaves the rest unanswered', () => {
    const multi = ask('a-multi', 2, [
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
    ])
    Scene.scene(
      { update, view },
      Scene.given(online(personal)),
      arrive(personal, [multi]),
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      Scene.click(Scene.testId('ask-accept-recommended')),
      Scene.click(Scene.testId('ask-send')),
      Scene.Command.resolve(
        SendAnswer({
          pairingId: personal.id,
          askId: 'a-multi',
          answers: [
            { key: 'q1', picked: ['Postgres'] },
            { key: 'q2', picked: ['eu'] },
          ],
          note: '',
          toChief: false,
        }),
        Message.FailedAnswer({ pairingId: personal.id, askId: 'a-multi', message: 'Mac is not connected' }),
      ),
    )
  })

  it('shows why an image or a diagram cannot be shown, in its place, and does not retry what the home refused', () => {
    Scene.scene(
      { update, view },
      Scene.given(online(personal)),
      arrive(personal, [storeAsk]),
      Scene.Command.resolveAll(
        [
          LoadImage({ pairingId: personal.id, askId: 'a-store', src: 'shots/board.png' }),
          Message.FailedImage({
            key: `${personal.id}\na-store\nshots/board.png`,
            message: 'ask a-store holds no copy of /work/shots/board.png',
            retry: false,
          }),
        ],
        [
          RenderDiagram({ code: diagram }),
          Message.FailedDiagram({ code: diagram, message: 'Parse error on line 2' }),
        ],
      ),
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      Scene.expect(Scene.text('ask a-store holds no copy of /work/shots/board.png')).toExist(),
      Scene.expect(Scene.text('Diagram failed to render: Parse error on line 2')).toExist(),
      arrive(personal, [storeAsk]),
      Scene.Command.expectNone(),
    )
  })

  it('tries an image again when its home comes back, after the connection dropped mid-load', () => {
    Scene.scene(
      { update, view },
      Scene.given(online(personal)),
      arrive(personal, [storeAsk]),
      Scene.Command.resolveAll(
        [
          LoadImage({ pairingId: personal.id, askId: 'a-store', src: 'shots/board.png' }),
          Message.FailedImage({
            key: `${personal.id}\na-store\nshots/board.png`,
            message: 'Could not load shots/board.png: Mac went offline',
            retry: true,
          }),
        ],
        [
          RenderDiagram({ code: diagram }),
          Message.RenderedDiagram({ code: diagram, svg: '<svg></svg>', width: 0 }),
        ],
      ),
      arrive(personal, [storeAsk]),
      Scene.Command.expectExact(LoadImage),
      Scene.Command.resolve(
        LoadImage({ pairingId: personal.id, askId: 'a-store', src: 'shots/board.png' }),
        Message.LoadedImage({ key: `${personal.id}\na-store\nshots/board.png`, url: 'blob:board' }),
      ),
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      Scene.click(Scene.role('button', { name: 'Open the board full screen' })),
      Scene.Mount.resolve(PinchZoom, Message.AttachedZoom()),
      Scene.expect(Scene.testId('zoom')).toExist(),
    )
  })

  it('loads an image the ask writes as an HTML img tag, as the desktop shows it', () => {
    const htmlAsk = ask('a-html', 1, [
      {
        markdown:
          '<p align="center"><img src="shots/caf&eacute;&#45;board&amp;copy;.png" alt="the wide board" width="600"></p>',
        question: null,
      },
      { markdown: null, question: choiceQuestion },
    ])
    Scene.scene(
      { update, view },
      Scene.given(online(personal)),
      arrive(personal, [htmlAsk]),
      Scene.Command.resolve(
        LoadImage({ pairingId: personal.id, askId: 'a-html', src: 'shots/café-board&copy;.png' }),
        Message.LoadedImage({ key: `${personal.id}\na-html\nshots/café-board&copy;.png`, url: 'blob:wide' }),
      ),
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      Scene.expect(Scene.role('img', { name: 'the wide board' })).toHaveAttr('src', 'blob:wide'),
    )
  })

  it('loads a reference-style image from the definition in its part', () => {
    const referenceAsk = ask('a-ref', 1, [
      { markdown: 'The board:\n\n![the board][shot]\n\n[shot]: shots/board.png', question: null },
      { markdown: null, question: choiceQuestion },
    ])
    Scene.scene(
      { update, view },
      Scene.given(online(personal)),
      arrive(personal, [referenceAsk]),
      Scene.Command.resolve(
        LoadImage({ pairingId: personal.id, askId: 'a-ref', src: 'shots/board.png' }),
        Message.LoadedImage({ key: `${personal.id}\na-ref\nshots/board.png`, url: 'blob:board' }),
      ),
      Scene.click(Scene.role('button', { name: /Which store\?/ })),
      Scene.expect(Scene.role('img', { name: 'the board' })).toHaveAttr('src', 'blob:board'),
    )
  })

  it('keeps an answer in flight when the ask is left and opened again, and shows its failure there', () => {
    const opened = (model: Model) =>
      update(model, Message.ClickedAsk({ pairingId: personal.id, askId: 'a-store' })).model
    let model = update(
      online(personal),
      Message.ReceivedAsks({ pairingId: personal.id, asks: [storeAsk] }),
    ).model
    model = opened(model)
    const tapped = update(model, Message.PickedChoice({ key: 'q1', label: 'Redis' }))
    expect(tapped.commands).toHaveLength(1)
    model = opened(update(tapped.model, Message.ClickedBack()).model)

    const again = update(model, Message.PickedChoice({ key: 'q1', label: 'Postgres' }))
    expect(again.commands ?? []).toHaveLength(0)
    Scene.scene({ update, view }, Scene.given(again.model), Scene.expect(Scene.text('Sending…')).toExist())

    model = update(
      update(again.model, Message.ClickedBack()).model,
      Message.FailedAnswer({ pairingId: personal.id, askId: 'a-store', message: 'Mac went offline' }),
    ).model
    Scene.scene(
      { update, view },
      Scene.given(opened(model)),
      Scene.expect(Scene.text('Not sent: Mac went offline')).toExist(),
    )
  })

  it('shows what the agent added to an open ask as an update after its questions', () => {
    const asked = ask('a-amended', 30, [
      { markdown: 'Deploys empty the cache.', question: null },
      { markdown: null, question: choiceQuestion },
    ])
    const amended = {
      ...asked,
      parts: [
        ...asked.parts,
        { markdown: 'Redis is already running in staging.', question: null, amendedAt: now - 2 * 60_000 },
      ],
    }
    Scene.scene(
      { update, view },
      Scene.given(online(personal)),
      arrive(personal, [asked]),
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      Scene.expect(Scene.testId('ask-amendment')).not.toExist(),
      arrive(personal, [amended]),
      Scene.expect(Scene.testId('ask-amendment')).toContainText('Updated 2m ago'),
      Scene.expect(Scene.testId('ask-amendment')).toContainText('Redis is already running in staging.'),
    )
  })

  it('shows the question and answer a follow-up follows, folded above its subject', () => {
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
    Scene.scene(
      { update, view },
      Scene.given(online(personal)),
      arrive(personal, [followUp, afterGone]),
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      Scene.expect(Scene.testId('ask-follows')).toContainText('Follows Cache store · you answered 10m ago'),
      Scene.expect(Scene.testId('ask-follows')).toContainText('Answer: Postgres (the recommended choice)'),
    )
    Scene.scene(
      { update, view },
      Scene.given(online(personal)),
      arrive(personal, [afterGone]),
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      Scene.expect(Scene.testId('ask-follows')).toHaveText('Follows a-earlier'),
    )
  })

  it('says so when the ask on screen is withdrawn', () => {
    Scene.scene(
      { update, view },
      Scene.given(online(personal)),
      arrive(personal, [ask('a-plain', 1, [{ markdown: null, question: choiceQuestion }])]),
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      arrive(personal, []),
      Scene.expect(Scene.text('This ask was withdrawn or closed.')).toExist(),
    )
  })

  it('names the files of an answer sent from the desktop', () => {
    const plain = ask('a-plain', 1, [{ markdown: null, question: choiceQuestion }])
    Scene.scene(
      { update, view },
      Scene.given(online(personal)),
      arrive(personal, [plain]),
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      arrive(personal, [
        {
          ...plain,
          reply: {
            answers: [],
            note: 'See the shot.',
            files: ['Pasted screenshot.png', 'hit-rate.txt'],
            answeredAt: now,
          },
        },
      ]),
      Scene.expect(Scene.text('See the shot.')).toExist(),
      Scene.expect(Scene.text('Pasted screenshot.png')).toExist(),
      Scene.expect(Scene.text('hit-rate.txt')).toExist(),
    )
  })

  it('shows the condition the user put on a pick from the desktop', () => {
    const plain = ask('a-cond', 1, [{ markdown: null, question: choiceQuestion }])
    Scene.scene(
      { update, view },
      Scene.given(online(personal)),
      arrive(personal, [plain]),
      Scene.click(Scene.first(Scene.all.testId('ask-entry'))),
      arrive(personal, [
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
      ]),
      Scene.expect(Scene.text('Postgres')).toExist(),
      Scene.expect(Scene.text('Condition: skip the Windows VM step')).toExist(),
    )
  })
})
