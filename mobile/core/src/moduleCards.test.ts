import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { HomeGatewayModuleChangedEvent, type HomeGatewayModuleChanged } from './homeGateway/generated'
import { keyOf, moduleCards, type CardShown, type Fed, type ModuleMemory } from './moduleCards'

const board = { module: 'draw', screen: 'board' }
const source = {
  version: 1,
  files: { 'board.luau': 'return {}' },
  screens: [{ name: 'board', script: 'board.luau' }],
}
const plan = { path: ['draw', 'boards', 'plan'], value: { name: 'Plan' } }
const withheld = { path: ['draw', 'items', 'plan'], withheld: true }
const stroke = (n: number) => ({ path: ['draw', 'items', 'plan', `pen-${n}`], value: { type: 'pen', n } })
const read = () => vi.advanceTimersByTimeAsync(0)

beforeEach(() => void vi.useFakeTimers())
afterEach(() => void vi.useRealTimers())

/** A phone whose memory outlives each of its links. */
const phone = () => {
  const saved = new Map<string, string>()
  const written: Array<string> = []
  const memory: ModuleMemory = {
    takes: (module) => module === 'draw',
    read: async (module, part) => JSON.parse(saved.get(keyOf([module, ...(part ?? [])])) ?? 'null'),
    keep: (module, part, remembered) => {
      const key = keyOf([module, ...(part ?? [])])
      written.push(key)
      if (remembered === null) saved.delete(key)
      else saved.set(key, JSON.stringify(remembered))
    },
  }
  const link = () => {
    const cards = moduleCards(() => {}, memory)
    const fed: Array<Fed> = []
    const shown: Array<CardShown['status']> = []
    const changed = (event: Partial<HomeGatewayModuleChanged>) =>
      cards.changed({
        event: HomeGatewayModuleChangedEvent.ModuleChanged,
        module: 'draw',
        reset: false,
        changes: [],
        ...event,
      })
    const open = () =>
      cards.openCard(board, {
        shown: ({ status }) => shown.push(status),
        fed: (one) => fed.push(one),
      })
    return { cards, fed, shown, changed, open }
  }
  return { link, saved, written }
}

describe('what a phone remembers of a module', () => {
  it('writes a page once when the link ends, not for each stroke, and shows it whole on the next link', async () => {
    const { link, written } = phone()
    const first = link()
    first.open().want([['items', 'plan']])
    await read()
    first.changed({ reset: true, source, changes: [plan, stroke(1)] })
    for (let n = 2; n < 50; n++) first.changed({ changes: [stroke(n)] })
    expect(written).toEqual([])
    first.cards.clear()
    expect(written).toEqual([keyOf(['draw', 'items', 'plan']), keyOf(['draw'])])

    const next = link()
    next.open().want([['items', 'plan']])
    await read()
    expect(next.shown).toEqual(['script'])
    expect(next.fed).toHaveLength(1)
    expect(next.fed[0]).toMatchObject({ reset: true })
    expect(next.fed[0]!.changes).toHaveLength(50)
    next.cards.clear()
    expect(written).toHaveLength(2)
  })

  it('gives way to what the home has now, and never passes for it', async () => {
    const { link } = phone()
    const first = link()
    first.open()
    first.changed({ reset: true, source, changes: [plan] })
    first.cards.lost()
    const next = link()
    const now: Array<unknown> = []
    const listed: Array<unknown> = []
    next.cards.follow('draw', (of) => now.push(of?.(['boards', 'plan'])))
    next.cards.readData('draw', ['boards'], 'now', (data) => now.push(data))
    next.cards.readData('draw', ['boards'], 'memory', (data) => listed.push(data))
    await read()
    expect(listed).toEqual([{ boards: { plan: { name: 'Plan' } } }])
    expect(now).toEqual([])
    next.changed({ reset: true, source, changes: [] })
    expect(listed.at(-1)).toEqual({ boards: {} })
    expect(now).toEqual([{ boards: {} }, undefined])
  })

  it('keeps a page that the home withholds again, and forgets the module once it is off', async () => {
    const { link, saved } = phone()
    const first = link()
    const card = first.open()
    card.want([['items', 'plan']])
    await read()
    first.changed({ reset: true, source, changes: [plan, stroke(1)] })
    first.changed({ changes: [{ path: stroke(1).path }, withheld] })
    first.cards.lost()
    const next = link()
    const opened = next.open()
    await read()
    expect(next.fed[0]!.changes).toContainEqual(withheld)
    opened.want([['items', 'plan']])
    await read()
    expect(next.fed.at(-1)).toMatchObject({ reset: false, changes: [stroke(1)] })
    next.changed({ gone: true })
    expect(saved.has(keyOf(['draw']))).toBe(false)
  })

  it('shows a page empty that was emptied before the person opened it again', async () => {
    const { link } = phone()
    const first = link()
    first.open().want([['items', 'plan']])
    await read()
    first.changed({ reset: true, source, changes: [plan, stroke(1)] })
    first.cards.clear()

    const emptied = { path: ['draw', 'items', 'plan'], value: {} }
    const second = link()
    const card = second.open()
    await read()
    second.changed({ reset: true, source, changes: [plan, emptied] })
    card.want([['items', 'plan']])
    await read()
    second.cards.clear()

    const third = link()
    third.open().want([['items', 'plan']])
    await read()
    expect(third.fed[0]!.changes).toEqual([plan, emptied])
  })
})
