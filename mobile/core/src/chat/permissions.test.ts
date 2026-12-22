import { describe, expect, it } from 'vitest'
import { chatItems, wayTo } from './items'
import { lastingOf, outcomeOf, titleOf } from './permissions'
import type { ChatRow } from './rows'
import type { ChatCallRow } from './rows.generated'

const call = (approval: object, more: object = {}): ChatCallRow =>
  ({
    _tag: 'call',
    id: 'c',
    entry: 5,
    kind: 'execute',
    name: 'Bash',
    status: 'running',
    approval: { state: 'waiting', ...approval },
    ...more,
  }) as ChatCallRow

const test = ['pnpm', 'test', '--watch']

describe('the patterns a lasting answer sends', () => {
  it.each([
    ['the exact command', [test], [[0]], [['pnpm test --watch']]],
    ['its first words', [test], [[1], [2]], [['pnpm *'], ['pnpm test *']]],
    ['every word, then anything', [test], [[3]], [['pnpm test --watch *']]],
    ['one for each command', [test, ['git', 'push']], [[2, 0]], [['pnpm test *', 'git push']]],
    ['one for commands that share it', [test, ['pnpm', 'lint']], [[1, 1]], [['pnpm *']]],
    ['every call of a tool that names no words', [[]], [[0]], [['']]],
  ])('%s', (_, commands, choices, patterns) => {
    expect(lastingOf(call({ commands, choices }))).toEqual({ choices: patterns, pick: 0 })
  })

  it.each([
    ['names no command', {}],
    ['offers no choice', { commands: [test], choices: [] }],
    ['chooses for fewer commands than it has', { commands: [test, test], choices: [[1]] }],
    ['keeps more words than a command has', { commands: [test], choices: [[4]] }],
  ])('offers none when the call %s', (_, approval) => {
    expect(lastingOf(call(approval))).toBeUndefined()
  })

  it('starts at the pattern the home picked, or at the first when it picked none it offered', () => {
    const offered = { commands: [test], choices: [[0], [2]] }
    expect(lastingOf(call({ ...offered, pick: 1 }))?.pick).toBe(1)
    expect(lastingOf(call({ ...offered, pick: 9 }))?.pick).toBe(0)
  })
})

it('titles a request only with words the request does not already show', () => {
  const asked = (summary: string) => titleOf(call({ command: 'git push' }, { summary, subject: 'git push' }))
  expect(asked('Push the branch')).toBe('Push the branch')
  expect(asked('git push')).toBeUndefined()
})

describe('what a resolved call says', () => {
  const said = (approval: object, sent?: 'now' | 'session' | 'always' | 'refuse') =>
    outcomeOf({ rows: [call(approval)], unfolded: new Map() }, 'c', sent).said

  it.each([
    ['this phone’s answer', { state: 'allowed', choice: 'now' }, 'now', 'Allowed once'],
    [
      'an answer that beat this phone’s',
      { state: 'refused', choice: 'refuse' },
      'now',
      'Answered on computer',
    ],
    [
      'an answer this phone never sent',
      { state: 'allowed', choice: 'always' },
      undefined,
      'Answered on computer',
    ],
    ['a run that was stopped', { state: 'cancelled', choice: 'cancelled' }, 'now', 'Not answered'],
  ] as const)('%s', (_, approval, sent, expected) => {
    expect(said(approval, sent)).toBe(expected)
  })

  it('believes this phone’s answer while the call’s row is out of view', () => {
    expect(outcomeOf({ rows: [], unfolded: new Map() }, 'c', 'refuse').said).toBe('Refused')
  })
})

describe('what a call folded into its finished run says', () => {
  const run = { _tag: 'work', id: 'w', from: 5, to: 5, calls: { execute: 1 }, files: 0 } as ChatRow
  const folded = (last: object) =>
    outcomeOf({ rows: [run, last as ChatRow], unfolded: new Map() }, 'c', undefined)

  it('that nobody answered it when the run was stopped', () => {
    expect(folded({ _tag: 'end', id: 'e', entry: 6, outcome: 'interrupted' }).by).toBe('nobody')
  })

  it('that another device answered it when the run went on to finish', () => {
    expect(folded({ _tag: 'turn', id: 'e', entry: 6 }).by).toBe('elsewhere')
  })
})

describe('the way to a waiting call', () => {
  const waiting = call({})
  const agent = (id: string, from: number, to: number): ChatRow =>
    ({
      ...call({}, { id, entry: from, to, kind: 'agent', calls: { execute: 1 } }),
      approval: undefined,
    }) as ChatRow
  const user: ChatRow = { _tag: 'user', id: 'u', entry: 4, text: 'Test it' }
  const chat = (
    rows: ReadonlyArray<ChatRow>,
    folds: Record<string, ReadonlyArray<ChatRow>> = {},
    more = false,
  ) => ({
    state: { status: 'working' as const },
    rows,
    older: { more, reading: false },
    unfolded: new Map(Object.entries(folds).map(([id, held]) => [id, { rows: held, reading: false }])),
    waiting: { calls: [waiting] },
  })

  it('opens each fold over it, outermost first, reading what each holds', () => {
    const outer = agent('outer', 4, 9)
    const inner = agent('inner', 5, 6)
    const shut = wayTo(chat([user, outer]), new Set(), waiting)
    expect([[...shut.opened], shut.at]).toEqual([['outer'], 'reading'])
    const deeper = wayTo(chat([user, outer], { outer: [inner] }), shut.opened, waiting)
    expect([[...deeper.opened], deeper.at]).toEqual([['outer', 'inner'], 'reading'])
    const all = chat([user, outer], { outer: [inner], inner: [waiting] })
    const there = wayTo(all, deeper.opened, waiting)
    expect(there.at).toBe('shown')
    expect(chatItems(all, there.opened).map(({ key }) => key)).toContain('c')
  })

  it('reads earlier messages for a call from before them, and gives up past the first', () => {
    const later: ChatRow = { ...user, entry: 7 }
    expect(wayTo(chat([later], {}, true), new Set(), waiting).at).toBe('earlier')
    expect(wayTo(chat([later]), new Set(), waiting).at).toBe('nowhere')
  })
})
