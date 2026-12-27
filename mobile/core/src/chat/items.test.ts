import { describe, expect, it } from 'vitest'
import { foldedAt } from './goBack'
import { canContinue, chatItems, composerAction, returnedBy, type ChatItem, type Shown } from './items'
import type { ChatRow } from './rows'
import type { ChatCallRow, ChatState, ChatWorkRow } from './rows.generated'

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
const thinks = (id: string, streaming?: boolean): ChatRow => ({
  _tag: 'reasoning',
  id,
  text: id,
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
    case 'worked':
      return item.open ? 'worked, open' : 'worked'
    case 'group':
      return `group ${item.works.map(({ id }) => id).join('+')}${item.open ? ', open' : ''}`
    case 'step':
      return `${'  '.repeat(item.depth)}step ${item.key}${item.thinking ? ', thinking' : ''}`
    case 'reading':
      return `${'  '.repeat(item.depth)}${item.failed ?? 'reading'}`
    case 'answer':
      return `answer ${item.key}${item.settled ? '' : ', unsettled'}`
    case 'working':
    case 'workEnd':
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

describe('the turns of a chat', () => {
  const cases: ReadonlyArray<
    readonly [string, ReadonlyArray<ChatRow>, ReadonlyArray<string>, ReadonlyArray<string>]
  > = [
    ['an answer without work', [user('u'), says('a'), turn('t')], [], ['user u', 'answer a']],
    [
      'words before the answer fold without a call',
      [user('u'), says('b'), says('a'), turn('t')],
      [],
      ['user u', 'worked', 'answer a'],
    ],
    [
      'one call folds with the words around it',
      [user('u'), says('b'), call('c'), says('a'), turn('t')],
      ['t'],
      ['user u', 'worked, open', 'step b', 'step c', 'workEnd', 'answer a'],
    ],
    [
      'the last words answer a turn that ends in a call',
      [user('u'), says('a'), call('c'), turn('t')],
      [],
      ['user u', 'worked', 'answer a'],
    ],
    [
      'every settled turn keeps its own answer',
      [user('u1'), says('a1'), turn('t1'), user('u2'), call('c'), says('a2'), turn('t2')],
      [],
      ['user u1', 'answer a1', 'user u2', 'worked', 'answer a2'],
    ],
    [
      'a stopped turn says so outside its fold',
      [user('u'), says('b'), call('c'), notice('n', 'interrupted'), stopped('e')],
      [],
      ['user u', 'worked', 'end e'],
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
      'a compaction inside a turn stands outside its fold',
      [user('u'), call('c'), notice('n', 'compacted'), says('a'), turn('t')],
      [],
      ['user u', 'worked', 'compaction n', 'answer a'],
    ],
    [
      'a turn cut at the start of the window is one turn',
      [work('w1'), work('w2'), says('a'), turn('t')],
      ['t'],
      ['worked, open', 'group w1+w2', 'workEnd', 'answer a'],
    ],
  ]
  it.each(cases)('%s', (_, rows, opened, expected) => {
    expect(lines(chat(rows), ...opened)).toEqual(expected)
  })
})

describe('a bot’s own chat', () => {
  const stretch = (id: string, ms?: number): ChatRow => ({
    ...(work(id) as ChatWorkRow),
    calls: {},
    ...(ms === undefined ? {} : { ms }),
  })
  const bot = (rows: ReadonlyArray<ChatRow>, more: Partial<ChatState> = {}) =>
    chat(rows, { state: { status: 'idle', shows: 'last', ...more } })

  const settledTurns: ReadonlyArray<readonly [string, ReadonlyArray<ChatRow>, ReadonlyArray<string>]> = [
    [
      'two texts outside the fold are two messages',
      [user('u'), says('a'), says('b'), turn('t')],
      ['user u', 'answer a', 'answer b'],
    ],
    [
      'a work row keeps its place between two messages',
      [user('u'), says('a'), work('w'), says('b'), turn('t')],
      ['user u', 'answer a', 'group w', 'answer b'],
    ],
    [
      'work after the last message stays after it',
      [user('u'), says('a'), call('c'), turn('t')],
      ['user u', 'answer a', 'step c'],
    ],
    [
      'two work rows side by side stay two',
      [work('w1'), stretch('w2'), says('a'), turn('t')],
      ['group w1', 'group w2', 'answer a'],
    ],
    [
      'what the user adds to a turn stands where it arrived',
      [user('u1'), says('a'), user('u2'), says('b'), turn('t')],
      ['user u1', 'answer a', 'user u2', 'answer b'],
    ],
    [
      'a card and a compaction stand where they happened',
      [user('u'), says('a'), card('k'), stretch('w'), notice('n', 'compacted'), says('b'), turn('t')],
      ['user u', 'answer a', 'card k', 'group w', 'compaction n', 'answer b'],
    ],
    [
      'a stopped turn with no message says so after its work',
      [user('u'), stretch('w'), notice('n', 'interrupted'), stopped('e')],
      ['user u', 'group w', 'end e'],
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

  it.each(['last', 'sent', 'all'] as const)('draws the same rows alike under %s', (shows) => {
    const rows = [user('u'), says('a'), call('c'), says('b'), says('c'), turn('t')]
    expect(lines(bot(rows, { shows }))).toEqual(['user u', 'answer a', 'step c', 'answer b', 'answer c'])
  })

  it('gives the texts inside an opened work row as steps', () => {
    const rows = [user('u'), stretch('w', 3000), says('b'), turn('t')]
    const unfolded = new Map([['w', { rows: [says('a'), call('c')], reading: false }]])
    expect(lines({ ...bot(rows), unfolded }, 'w')).toEqual([
      'user u',
      'group w, open',
      '  step a',
      '  step c',
      'answer b',
    ])
  })

  it('draws a text once when it leaves an opened work row and becomes the message', () => {
    const at = (row: ChatRow, entry: number) => ({ ...(row as object), entry }) as ChatRow
    const rows = [user('u'), stretch('w'), at(says('b'), 3), turn('t')]
    const unfolded = new Map([['w', { rows: [at(says('a'), 1), at(says('b'), 3)], reading: true }]])
    expect(lines({ ...bot(rows, { shows: 'sent' }), unfolded }, 'w')).toEqual([
      'user u',
      'group w, open',
      '  step a',
      'answer b',
    ])
  })

  it('shows the messages and the work of a turn that runs where the home places them', () => {
    const rows = [user('u'), stretch('w'), says('b'), call('c', { status: 'running' })]
    expect(lines(bot(rows, { status: 'working' }))).toEqual([
      'user u',
      'working',
      'group w',
      'answer b',
      'step c',
    ])
  })

  it('leaves a message unsettled only while its words stream', () => {
    const streams = { ...(says('b') as object), streaming: true } as ChatRow
    expect(lines(bot([user('u'), says('a'), streams], { status: 'working' }))).toEqual([
      'user u',
      'working',
      'answer a',
      'answer b, unsettled',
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
      ['user u', 'working', 'step b', 'step c'],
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
    expect(lines(chat(rows, { status: 'compacting' }))).toEqual(['user u', 'working', 'step a', 'step n'])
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
})

describe('opened work', () => {
  const agent = call('agent', { kind: 'agent', calls: { read: 1 }, to: 3 })
  it('reads the calls of a group, and those of an agent inside it', () => {
    const rows = [user('u'), work('w'), says('a'), turn('t')]
    const unfolded = new Map([
      ['w', { rows: [call('c'), agent], reading: false }],
      ['agent', { rows: [call('inner')], reading: false }],
    ])
    expect(lines(chat(rows, { unfolded }), 't', 'w', 'agent')).toEqual([
      'user u',
      'worked, open',
      'group w, open',
      '  step c',
      '  step agent',
      '    step inner',
      'workEnd',
      'answer a',
    ])
  })
  it.each([
    ['reading', { rows: [], reading: true }],
    ['the home said no', { rows: [], reading: false, failed: 'the home said no' }],
  ])('shows a group’s calls as %s', (line, unfolding) => {
    const shown = chat([work('w'), says('a'), turn('t')], { unfolded: new Map([['w', unfolding]]) })
    expect(lines(shown, 't', 'w')).toContain(`  ${line}`)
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

describe('a chat that went back', () => {
  const line = (id: string, more: object = {}): ChatRow => ({
    _tag: 'went_back',
    id,
    entry: 9,
    turns: 1,
    brings_back: true,
    ...more,
  })
  const live = [user('u1'), says('a1'), turn('t1'), line('back'), user('u2'), says('a2'), turn('t2')]
  const aside = new Map([
    ['back', { rows: [user('old'), work('w'), says('was'), turn('t0')], reading: false }],
  ])

  it('keeps its line between the turns, and shows what it set aside under it, folds and all', () => {
    expect(lines(chat(live))).toEqual(['user u1', 'answer a1', 'wentBack back', 'user u2', 'answer a2'])
    expect(lines(chat(live), 'back')).toContain('reading')
    const shown = chat(live, { unfolded: aside })
    expect(lines(shown, 'back')).toEqual([
      'user u1',
      'answer a1',
      'wentBack back',
      'user old',
      'worked',
      'answer was',
      'user u2',
      'answer a2',
    ])
    const marked = chatItems(shown, new Set(['back'])).filter((item) => item.aside)
    expect(marked.map(({ kind }) => kind)).toEqual(['user', 'worked', 'answer', 'turnEnd'])
  })

  it('takes the turns from the chosen message on out of the chat, and counts them in the deck', () => {
    const point = { row: 'u1', entry: 1, conversation: 'one', bringsBack: true, summarizes: true }
    const { rows, leaving } = foldedAt(live, { ...point, row: 'u2' }, false)
    expect(lines(chat(rows, { leaving: leaving! }))).toEqual([
      'user u1',
      'answer a1',
      'wentBack back',
      'leaving leaving',
    ])
    expect(leaving).toMatchObject({ turns: 1, said: 'u2', sent: false })
    expect(foldedAt(live, point, true).leaving).toMatchObject({ turns: 2, said: 'u1', sent: true })
    expect(foldedAt(live, { ...point, row: 'gone' }, false)).toEqual({ rows: live, leaving: undefined })
  })

  it('returns every message that waited as it went back, and says why it stayed', () => {
    const withdrawn = [{ author: { id: 'attn', name: 'attn' }, text: 'waited' }]
    const messages = [{ text: 'waited', pictures: [] }]
    const went = line('back', { requestId: 'back-1', withdrawn })
    expect(returnedBy([went], [], ['back-1'])).toEqual([{ requestId: 'back-1', messages }])
    expect(returnedBy([went], [], ['another'])).toEqual([])
    const author = { id: 'victor', name: 'victor' }
    const stayed = {
      ...(notice('the copy failed', 'interrupted') as object),
      author,
      requestId: 'back-1',
      withdrawn: [{ author, text: 'another way' }],
    } as ChatRow
    expect(returnedBy([stayed], [], ['back-1'])).toEqual([
      {
        requestId: 'back-1',
        stayed: 'the copy failed',
        messages: [{ text: 'another way', pictures: [] }],
      },
    ])
  })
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
