import { describe, expect, it } from 'vitest'
import { canContinue, chatItems, composerAction, returnedBy, type ChatItem, type Shown } from './items'
import type { ChatRow } from './rows'
import type { ChatCallRow, ChatState } from './rows.generated'

const day = (date: number, hour = 9) => new Date(2026, 10, date, hour).getTime()

const user = (id: string, at?: number): ChatRow => ({
  _tag: 'user',
  id,
  entry: 1,
  text: id,
  ...(at === undefined ? {} : { at }),
})
const delivered = (id: string): ChatRow =>
  ({ ...(user(id) as object), author: { id: 'attn', name: 'attn' } }) as ChatRow
const handed = (id: string, kind: 'attn' | 'automation' = 'automation'): ChatRow => ({
  _tag: 'attn',
  id,
  entry: 1,
  from: { kind, name: kind },
  text: id,
})
const says = (id: string): ChatRow => ({ _tag: 'assistant', id, text: id })
const thinks = (id: string, streaming?: boolean, text = id): ChatRow => ({
  _tag: 'reasoning',
  id,
  text,
  ...(streaming === undefined ? {} : { streaming }),
})
const call = (id: string, more: object = {}): ChatRow => ({
  _tag: 'call',
  id,
  entry: 1,
  kind: 'read',
  name: 'Read',
  status: 'done',
  ...more,
})
const work = (id: string): ChatRow => ({ _tag: 'work', id, from: 1, to: 2, calls: { read: 2 }, files: 0 })
const notice = (
  id: string,
  event: 'compacted' | 'compacting' | 'continued' | 'interrupted' | 'info',
): ChatRow => ({
  _tag: 'notice',
  id,
  entry: 1,
  event,
  text: id,
})
const card = (id: string): ChatRow => ({ _tag: 'card', id, entry: 1, module: 'm', screen: 's', text: id })
const turn = (id: string, at?: number): ChatRow => ({
  _tag: 'turn',
  id,
  entry: 1,
  ...(at === undefined ? {} : { at }),
})
const stopped = (id: string): ChatRow => ({ _tag: 'end', id, entry: 1, outcome: 'interrupted' })

const chat = (
  rows: ReadonlyArray<ChatRow>,
  more: Partial<Shown> & { status?: ChatState['status'] } = {},
): Shown => ({
  rows,
  state: { status: more.status ?? 'idle' },
  older: { more: false, reading: false },
  unfolded: new Map(),
  waiting: { calls: [], known: true },
  ...more,
})

const named = (item: ChatItem) => {
  switch (item.kind) {
    case 'work':
      return `${'  '.repeat(item.depth)}work ${item.key}${item.open ? ', open' : ''}`
    case 'step':
      return `${'  '.repeat(item.depth)}step ${item.key}${item.thinking ? ', thinking' : ''}${
        item.repeated ? ` ×${item.repeated.times}, ${item.repeated.ms}ms` : ''
      }`
    case 'reading':
      return `${'  '.repeat(item.depth)}${item.failed ?? 'reading'}`
    case 'answer':
      return `answer ${item.key}${item.settled ? '' : ', unsettled'}`
    case 'working':
    case 'replyComes':
      return item.kind
    case 'day':
      return `day ${new Date(item.at).getDate()}`
    default:
      return `${item.kind} ${item.key}`
  }
}
const lines = (shown: Shown, ...opened: ReadonlyArray<string>) =>
  chatItems(shown, new Set(opened))
    .filter((item) => item.kind !== 'turnEnd')
    .map(named)

describe('a reaction of a bot', () => {
  const reacted = (chosen: Shown) =>
    chatItems(chosen, new Set()).flatMap((item) =>
      (item.kind === 'user' || item.kind === 'card') && item.reaction !== undefined
        ? [`${item.key} ${item.reaction}`]
        : [],
    )
  const answer = { ...user('answer'), ask: 'a-1', reaction: '👍' } as ChatRow
  const question = { ...card('question'), subject: { ask: 'a-1' } } as ChatRow
  const state: ChatState = { status: 'idle', bot: true }

  it('stands on the message, and on the card of the question that the message answers', () => {
    const thanks = { ...user('thanks'), reaction: '❤️' } as ChatRow
    const rows = [user('u'), question, turn('t1'), answer, turn('t2'), thanks, turn('t3')]
    expect(reacted(chat(rows, { state }))).toEqual(['question 👍', 'thanks ❤️'])
  })

  it('stands on the answer while no card of its question is there', () => {
    expect(reacted(chat([answer, turn('t')], { state }))).toEqual(['answer 👍'])
  })
})

describe('the turns of a chat', () => {
  const cases: ReadonlyArray<
    readonly [string, ReadonlyArray<ChatRow>, ReadonlyArray<string>, ReadonlyArray<string>]
  > = [
    ['an answer without work', [user('u'), says('a'), turn('t')], [], ['user u', 'answer a']],
    [
      'every word of the agent stays, with its work where it was done',
      [user('u'), says('b'), work('w1'), says('c'), work('w2'), says('a'), turn('t')],
      [],
      ['user u', 'answer b, unsettled', 'work w1', 'answer c, unsettled', 'work w2', 'answer a'],
    ],
    [
      'a turn that ends in a call settles at its last words',
      [user('u'), says('a'), call('c'), turn('t')],
      [],
      ['user u', 'answer a', 'step c'],
    ],
    [
      'a stopped turn says so after its work',
      [user('u'), says('b'), call('c'), notice('n', 'interrupted'), stopped('e')],
      [],
      ['user u', 'answer b', 'step c', 'end e'],
    ],
    [
      'a continued turn starts with who continued it',
      [notice('n', 'continued'), says('a'), turn('t')],
      [],
      ['notice n', 'answer a'],
    ],
    [
      "attn's words that carry a stopped turn on are not shown beside who continued it",
      [notice('n', 'continued'), delivered('u/n'), says('a'), turn('t')],
      [],
      ['notice n', 'answer a'],
    ],
    [
      'a failed message sent again by continuing it stays, as does what attn delivers',
      [notice('n', 'continued'), user('u/n'), delivered('d'), says('a'), turn('t')],
      [],
      ['notice n', 'user u/n', 'user d', 'answer a'],
    ],
    [
      "attn's own entry that carries a stopped turn on is not shown either",
      [notice('n', 'continued'), handed('u/n', 'attn'), handed('d', 'attn'), says('a'), turn('t')],
      [],
      ['notice n', 'handed d', 'answer a'],
    ],
    [
      'what a routine handed over stays when it is sent again',
      [notice('n', 'continued'), handed('u/n'), says('a'), turn('t')],
      [],
      ['notice n', 'handed u/n', 'answer a'],
    ],
    [
      'a card after its turn stands between two turns',
      [user('u1'), says('a1'), turn('t1'), card('k'), user('u2'), says('a2'), turn('t2')],
      [],
      ['user u1', 'answer a1', 'card k', 'user u2', 'answer a2'],
    ],
    [
      'compactions stand where they happened, with the work between them',
      [
        user('u'),
        work('w1'),
        notice('n1', 'compacted'),
        work('w2'),
        notice('n2', 'compacted'),
        says('a'),
        turn('t'),
      ],
      [],
      ['user u', 'work w1', 'compaction n1', 'work w2', 'compaction n2', 'answer a'],
    ],
    [
      'what the user adds to a turn stands where it arrived',
      [user('u1'), says('b'), user('u2'), says('a'), turn('t')],
      [],
      ['user u1', 'answer b, unsettled', 'user u2', 'answer a'],
    ],
  ]
  it.each(cases)('%s', (_, rows, opened, expected) => {
    expect(lines(chat(rows), ...opened)).toEqual(expected)
  })
})

describe('a bot’s own chat', () => {
  const bot = (rows: ReadonlyArray<ChatRow>, more: Partial<ChatState> = {}) =>
    chat(rows, { state: { status: 'idle', bot: true, ...more } })

  const settledTurns: ReadonlyArray<readonly [string, ReadonlyArray<ChatRow>, ReadonlyArray<string>]> = [
    [
      'two texts of a turn are two messages',
      [user('u'), says('a'), says('b'), turn('t')],
      ['user u', 'answer a', 'answer b'],
    ],
    [
      'what the user adds to a turn stands where it arrived',
      [user('u1'), says('a'), user('u2'), says('b'), turn('t')],
      ['user u1', 'answer a', 'user u2', 'answer b'],
    ],
    [
      'a card and a compaction stand where they happened',
      [user('u'), says('a'), card('k'), notice('n', 'compacted'), says('b'), turn('t')],
      ['user u', 'answer a', 'card k', 'compaction n', 'answer b'],
    ],
    [
      'a stopped turn with no message says so',
      [user('u'), notice('n', 'interrupted'), stopped('e')],
      ['user u', 'end e'],
    ],
    [
      'attn’s words that carry a stopped turn on are not shown',
      [notice('n', 'continued'), handed('u/n', 'attn'), says('a'), turn('t')],
      ['notice n', 'answer a'],
    ],
  ]
  it.each(settledTurns)('%s', (_, rows, expected) => {
    expect(lines(bot(rows))).toEqual(expected)
  })

  it('shows a turn that runs with its messages, and a call that waits, where the home places them', () => {
    const rows = [user('u'), says('b'), call('c', { status: 'running' })]
    expect(lines(bot(rows, { status: 'working' }))).toEqual(['user u', 'answer b', 'step c', 'replyComes'])
  })

  const comes: ReadonlyArray<readonly [string, Shown, boolean]> = [
    ['before its first words', bot([user('u')], { status: 'working' }), true],
    [
      'while it calls tools before its first words',
      bot([user('u'), call('c', { status: 'running' })], { status: 'working' }),
      true,
    ],
    ['while it works on after its first words', bot([user('u'), says('a')], { status: 'working' }), true],
    [
      'while it compacts the chat in the turn of the user',
      bot([user('u'), says('a'), notice('n', 'compacting')], { status: 'compacting' }),
      true,
    ],
    [
      'not while it compacts the chat after the turn of the user',
      bot([user('u'), says('a'), turn('t'), notice('n', 'compacting')], { status: 'compacting' }),
      false,
    ],
    ['not once it rests after its words', bot([user('u'), says('a'), turn('t')]), false],
    [
      'not in the turn that attn starts after the one of the user',
      bot([user('u'), says('a'), turn('t'), says('b')], { status: 'working' }),
      false,
    ],
    [
      'when a message of the user waits during a turn that attn started',
      {
        ...bot([says('a'), turn('t'), says('b')]),
        state: { status: 'working', bot: true, inbox: [{ text: 'And the plumber?' }] } as ChatState,
      },
      true,
    ],
    [
      'when the user writes during a turn that attn started',
      bot([says('a'), turn('t'), says('b'), user('v')], { status: 'working' }),
      true,
    ],
    ['not while it rests', bot([user('u')]), false],
    ['not for work the user did not ask for', bot([says('a'), turn('t')], { status: 'working' }), false],
    [
      'not while an approval waits',
      {
        ...bot([user('u'), call('c', { status: 'waiting' })], { status: 'working' }),
        waiting: { calls: [call('c', { status: 'waiting' })] as Shown['waiting']['calls'], known: true },
      },
      false,
    ],
    ['not in a chat of another agent', chat([user('u')], { status: 'working' }), false],
  ]
  it.each(comes)('shows that a reply comes %s', (_, shown, expected) => {
    expect(lines(shown).includes('replyComes')).toBe(expected)
  })

  it('leaves a message unsettled only while its words stream', () => {
    const streams = { ...(says('b') as object), streaming: true } as ChatRow
    expect(lines(bot([user('u'), says('a'), streams], { status: 'working' }))).toEqual([
      'user u',
      'answer a',
      'answer b, unsettled',
      'replyComes',
    ])
  })
})

describe('a turn that runs', () => {
  const cases: ReadonlyArray<readonly [string, ReadonlyArray<ChatRow>, ReadonlyArray<string>]> = [
    ['nothing yet', [user('u')], ['user u', 'working']],
    ['nothing yet after a settled turn', [says('a'), turn('t')], ['answer a', 'working']],
    [
      'steps show without a fold',
      [user('u'), says('b'), call('c', { status: 'running' })],
      ['user u', 'working', 'answer b, unsettled', 'step c'],
    ],
    [
      'the words that stream stand as the answer',
      [user('u'), thinks('r'), says('a')],
      ['user u', 'working', 'step r', 'answer a, unsettled'],
    ],
    ['it thinks', [user('u'), thinks('r')], ['user u', 'working', 'step r, thinking']],
    [
      'it stops thinking at the next step',
      [user('u'), thinks('r'), call('c')],
      ['user u', 'working', 'step r', 'step c'],
    ],
    ['it says its thinking is over', [user('u'), thinks('r', false)], ['user u', 'working', 'step r']],
  ]
  it.each(cases)('%s', (_, rows, expected) => {
    expect(lines(chat(rows, { status: 'working' }))).toEqual(expected)
  })

  it('keeps a compaction after the words it followed while the turn runs', () => {
    const rows = [user('u'), says('a'), notice('n', 'compacting')]
    expect(lines(chat(rows, { status: 'compacting' }))).toEqual([
      'user u',
      'working',
      'answer a, unsettled',
      'compaction n',
    ])
  })

  it('stays unseen while it has said nothing, until a call waits', () => {
    const state = { status: 'working', silent: true } as const
    const settledRows = [says('a'), turn('t')]
    expect(lines(chat(settledRows, { state }))).toEqual(['answer a'])
    expect(composerAction(chat(settledRows, { state }), false)).toBe('Send')
    const waits = call('c', { approval: { state: 'waiting' }, waiting: 1 }) as ChatCallRow
    const asks = chat([...settledRows, waits], { state, waiting: { calls: [waits], known: true } })
    expect(lines(asks)).toEqual(['answer a', 'working', 'step c'])
    expect(composerAction(asks, false)).toBe('Stop')
  })

  it('shows an idle compaction as its one line', () => {
    const rows = [user('u'), says('a'), turn('t'), notice('n', 'compacting')]
    expect(lines(chat(rows, { status: 'compacting' }))).toEqual(['user u', 'answer a', 'compaction n'])
  })

  it('folds heading-only stubs into the working item while keeping commentary and calls inline', () => {
    const first = thinks('r1', false, '**Checking process IDs**')
    const second = thinks('r2', true, '**Inspecting sockets**\n\n**Guarding helper')
    const rows = [user('u'), first, says('commentary'), call('c'), second]
    const folded = chatItems(chat(rows, { status: 'working' }), new Set())
    const workingItem = folded.find((item) => item.kind === 'working')
    expect(workingItem?.kind === 'working' ? workingItem.thought : undefined).toMatchObject({
      row: second,
      thinking: true,
      count: 2,
      open: false,
    })
    const foldKey = workingItem?.kind === 'working' ? workingItem.thought!.key : ''
    expect(folded.filter((item) => item.kind === 'step').map((item) => item.key)).toEqual(['c'])

    const expanded = chatItems(chat(rows, { status: 'working' }), new Set([foldKey]))
    const expandedWorking = expanded.find((item) => item.kind === 'working')
    expect(expandedWorking?.kind === 'working' && expandedWorking.thought?.open).toBe(true)
    expect(expanded.filter((item) => item.kind === 'step').map((item) => item.key)).toEqual(['r1', 'c', 'r2'])
  })

  it('keeps prose thoughts inline and clears stale stub preview when prose follows while keeping count', () => {
    const stub = thinks('r1', false, '**Checking files**')
    const prose = thinks('r2', false, 'I found the bug in items.ts because folding skipped prose.')
    const rows = [user('u'), stub, prose]
    const items = chatItems(chat(rows, { status: 'working' }), new Set())
    const workingItem = items.find((item) => item.kind === 'working')
    expect(workingItem?.kind === 'working' ? workingItem.thought : undefined).toMatchObject({
      thinking: false,
      count: 1,
      open: false,
    })
    expect(workingItem?.kind === 'working' ? workingItem.thought?.row : 'missing').toBeUndefined()
    expect(items.filter((item) => item.kind === 'step').map((item) => item.key)).toEqual(['r2'])
  })

  it('leaves working.thought absent when only prose thoughts exist, and keeps stubs inside settled work', () => {
    const prose = thinks('r1', false, 'I am checking the layout math.')
    const liveOnlyProse = chatItems(chat([user('u'), prose], { status: 'working' }), new Set())
    const workingItem = liveOnlyProse.find((item) => item.kind === 'working')
    expect(workingItem?.kind === 'working' ? workingItem.thought : 'missing').toBeUndefined()
    expect(liveOnlyProse.filter((item) => item.kind === 'step').map((item) => item.key)).toEqual(['r1'])

    const stub = thinks('s1', false, '**Checking process IDs**')
    const settled = chatItems(chat([user('u'), stub, says('a'), turn('t')]), new Set())
    expect(settled.filter((item) => item.kind === 'step').map((item) => item.key)).toEqual(['s1'])
  })
})

describe('opened work', () => {
  const agent = call('agent', { kind: 'agent', calls: { read: 1 }, to: 3 })
  it('reads the calls it stands for, and those of an agent inside it', () => {
    const rows = [user('u'), work('w'), says('a'), turn('t')]
    const unfolded = new Map([
      ['w', { rows: [call('c'), agent], reading: false }],
      ['agent', { rows: [call('inner')], reading: false }],
    ])
    expect(lines(chat(rows, { unfolded }), 'w', 'agent')).toEqual([
      'user u',
      'work w, open',
      '  step c',
      '  step agent',
      '    step inner',
      'answer a',
    ])
  })
  it('says the same call made again and again once', () => {
    const waits = (id: string, more: object = {}) => call(id, { subject: 'sleep 5', ms: 5, ...more })
    const rows = [
      waits('c1'),
      waits('c2'),
      waits('c3'),
      waits('c4', { output: { text: 'done' } }),
      waits('c5', { status: 'failed' }),
      waits('c6', { status: 'failed' }),
    ]
    const shown = chat([work('w'), says('a'), turn('t')], {
      unfolded: new Map([['w', { rows, reading: false }]]),
    })
    expect(lines(shown, 'w').slice(1, -1)).toEqual([
      '  step c1 ×3, 15ms',
      '  step c4',
      '  step c5',
      '  step c6',
    ])
  })
  it.each([
    ['reading', { rows: [], reading: true }],
    ['the home said no', { rows: [], reading: false, failed: 'the home said no' }],
  ])('shows its calls as %s', (line, unfolding) => {
    const shown = chat([work('w'), says('a'), turn('t')], { unfolded: new Map([['w', unfolding]]) })
    expect(lines(shown, 'w')).toContain(`  ${line}`)
  })
})

describe('days', () => {
  const rows = [
    user('u1', day(1)),
    says('a1'),
    turn('t1', day(1, 23)),
    user('u2', day(2, 1)),
    says('a2'),
    turn('t2', day(2, 2)),
    user('u3', day(2, 3)),
    says('a3'),
    turn('t3', day(3, 0)),
    user('u4', day(3, 1)),
  ]
  const daysIn = (more: boolean) =>
    lines(chat(rows, { older: { more, reading: false } })).filter((line) => line.startsWith('day'))

  it('names the day a turn starts on once', () => {
    expect(daysIn(false)).toEqual(['day 1', 'day 2'])
  })
  it('leaves out the first day while older rows can still change it', () => {
    expect(daysIn(true)).toEqual(['day 2'])
  })
})

it('keeps the keys of what it shows when older rows arrive before it', () => {
  const cut = [work('w2'), says('a'), turn('t'), user('u2'), says('b'), turn('t2')]
  const keys = (rows: ReadonlyArray<ChatRow>) => chatItems(chat(rows), new Set(['t'])).map(({ key }) => key)
  const before = keys(cut)
  expect(keys([user('u1'), work('w1'), ...cut]).slice(-before.length)).toEqual(before)
})

it.each([
  ['a stopped turn', [user('u'), stopped('e')], 'idle', true],
  ['a stopped turn with a card after it', [stopped('e'), card('k')], 'idle', true],
  ['a stopped turn with a note after it', [stopped('e'), notice('n', 'info')], 'idle', true],
  ['a start that was tried again and worked', [stopped('e'), notice('n', 'continued')], 'idle', false],
  ['an answered turn', [stopped('e'), user('u'), says('a'), turn('t')], 'idle', false],
  ['a turn that runs again', [stopped('e')], 'working', false],
  ['a run that failed', [user('u'), { ...stopped('e'), outcome: 'failed' } as ChatRow], 'idle', false],
] as const)('offers Continue after %s: %s', (_, rows, status, expected) => {
  expect(canContinue(chat(rows, { status }))).toBe(expected)
})

it.each([
  ['an idle chat', { status: 'idle' }, 'Send', 'Send'],
  ['a turn that runs', { status: 'working' }, 'Stop', 'Steer'],
  ['a turn that compacts', { status: 'compacting', compaction: 'full' }, 'Stop', 'Steer'],
  ['a compaction the user asked for', { status: 'compacting', compaction: 'request' }, 'Stop', 'Queue'],
  [
    'a compaction the user’s message waits for',
    { status: 'compacting', compaction: 'return' },
    'Stop',
    'Queue',
  ],
  ['a compaction while idle', { status: 'compacting', compaction: 'idle' }, 'Send', 'Queue'],
  ['a compaction whose cause an older home leaves out', { status: 'compacting' }, 'Stop', 'Queue'],
] as const)('in %s, offers %s', (_, state, blank, written) => {
  expect([false, true].map((hasWords) => composerAction(chat([], { state }), hasWords))).toEqual([
    blank,
    written,
  ])
})

it('offers only to stop at another place while the agent works', () => {
  const working = chat([], { state: { status: 'working', stoppable: true } as ChatState })
  expect([false, true].map((hasWords) => composerAction(working, hasWords, true))).toEqual(['Stop', 'Stop'])
})

it('returns the message that could not go on from another place, and says why', () => {
  const author = { id: 'victor', name: 'victor' }
  const stayed = {
    ...(notice('the copy failed', 'interrupted') as object),
    author,
    requestId: 'send-1',
    withdrawn: [{ author, text: 'another way' }],
  } as ChatRow
  expect(returnedBy([stayed], [], ['send-1'])).toEqual([
    { requestId: 'send-1', stayed: 'the copy failed', messages: [{ text: 'another way', pictures: [] }] },
  ])
  expect(returnedBy([stayed], [], ['another'])).toEqual([])
})

it('returns the words of its own stops alone, and only those of whoever stopped', () => {
  const victor = { id: 'victor', name: 'victor' }
  const interrupted = (requestId: string): ChatRow =>
    ({
      ...(notice(requestId, 'interrupted') as object),
      author: victor,
      requestId,
      withdrawn: [
        { author: victor, text: `first for ${requestId}` },
        { author: { id: 'attn', name: 'attn' }, text: 'mail arrived' },
        { author: victor, text: 'second', pictures: [{ id: 'shot' }] },
        { author: victor, text: '', pictures: [{ id: 'a' }, { id: 'b' }] },
      ],
    }) as ChatRow
  expect(returnedBy([interrupted('mine'), interrupted('desktop')], ['mine', 'waits'], [])).toEqual([
    {
      requestId: 'mine',
      messages: [
        { text: 'first for mine', pictures: [] },
        { text: 'second', pictures: [{ id: 'shot' }] },
        { text: '', pictures: [{ id: 'a' }, { id: 'b' }] },
      ],
    },
  ])
})
