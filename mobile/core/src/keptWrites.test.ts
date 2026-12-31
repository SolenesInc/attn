import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { boardKeeps } from './boards'
import { keptWrites, type KeptWrite, type WriteOutcome } from './keptWrites'
import { keyOf, valueIn, type Fed } from './moduleCards'

type Path = ReadonlyArray<string>

const stroke = (x: number) => ({ type: 'pen', x, y: 0, points: [0, 0, 5, 5] })
const plan: ReadonlyArray<[Path, unknown]> = [[['boards', 'plan'], { name: 'Plan' }]]
const pen: Path = ['items', 'plan', 'pen-1']

/** A home, and a phone whose disk outlives its app. */
const setUp = (at: ReadonlyArray<[Path, unknown]> = plan) => {
  const home = new Map(at.map(([path, value]) => [keyOf(path), { path, value }]))
  const disk = new Map<string, string>()
  const sent: Array<unknown> = []
  const told: Array<KeptWrite> = []
  const drawn: Array<Fed> = []
  let answer: (write: { path: Path; value?: unknown }) => WriteOutcome | null = () => ({ outcome: 'ok' })
  let reads = () => {}
  const read = (path: Path) => valueIn(home, path)
  const put = (path: Path, value: unknown) => {
    if (value === undefined) home.delete(keyOf(path))
    else home.set(keyOf(path), { path, value })
    reads()
  }
  const open = () => {
    const kept = keptWrites({
      module: 'draw',
      keeps: boardKeeps,
      kept: [...disk.values()].map((stored) => JSON.parse(stored) as KeptWrite),
      keep: (path, write) =>
        void (write === null ? disk.delete(keyOf(path)) : disk.set(keyOf(path), JSON.stringify(write))),
      send: async (write) => {
        sent.push(write.path)
        const how = answer(write)
        if (how === null) return new Promise(() => {})
        if (how.outcome === 'ok') put(write.path, write.value)
        return how
      },
      show: (fed) => drawn.push(fed),
      tell: async (lost) => void told.push(...lost),
      watch: () => {},
    })
    return kept
  }
  return {
    home,
    disk,
    sent,
    told,
    drawn,
    put,
    read,
    open,
    connect: (kept: ReturnType<typeof open>) => {
      reads = () => kept.now(read)
      kept.now(read)
    },
    lose: (kept: ReturnType<typeof open>) => {
      reads = () => {}
      kept.now(null)
    },
    answers: (how: typeof answer) => (answer = how),
  }
}

const settled = () => vi.advanceTimersByTimeAsync(1)

beforeEach(() => void vi.useFakeTimers())
afterEach(() => void vi.useRealTimers())

describe('what a person draws on the phone', () => {
  it('is on the phone before anything is sent, and leaves it once the home has it', async () => {
    const phone = setUp()
    const kept = phone.open()
    phone.connect(kept)
    phone.answers(() => {
      expect(phone.disk.size).toBe(1)
      return { outcome: 'ok' }
    })
    kept.write(pen, stroke(1), undefined)
    await settled()
    expect(phone.read(pen)).toEqual(stroke(1))
    expect(phone.disk.size).toBe(0)
  })

  it('reaches the home once, after the app was closed without a connection', async () => {
    const phone = setUp()
    const closed = phone.open()
    closed.write(pen, stroke(1), undefined)
    await settled()
    expect(phone.sent).toEqual([])
    closed.close()

    const kept = phone.open()
    phone.connect(kept)
    await settled()
    phone.lose(kept)
    phone.connect(kept)
    await settled()
    expect(phone.read(pen)).toEqual(stroke(1))
    expect(phone.sent).toEqual([pen])
    expect(phone.disk.size).toBe(0)
  })

  it('is not sent again when the home had it and only the answer was lost', async () => {
    const phone = setUp()
    const kept = phone.open()
    phone.connect(kept)
    phone.answers((write) => {
      phone.home.set(keyOf(write.path), { path: write.path, value: write.value })
      return { outcome: 'unknown' }
    })
    kept.write(pen, stroke(1), undefined)
    await settled()
    phone.lose(kept)
    kept.write(pen, stroke(2), undefined)
    phone.answers(() => ({ outcome: 'ok' }))
    phone.connect(kept)
    await vi.advanceTimersByTimeAsync(2000)
    expect(phone.read(pen)).toEqual(stroke(2))
    expect(phone.told).toEqual([])
    expect(phone.sent).toEqual([pen, pen])
    expect(phone.disk.size).toBe(0)
  })

  it('brings back what was erased, though the answer was lost and the app was closed', async () => {
    const phone = setUp([...plan, [pen, stroke(1)]])
    const closed = phone.open()
    phone.connect(closed)
    phone.answers((write) => {
      phone.home.delete(keyOf(write.path))
      return null
    })
    closed.write(pen, undefined, stroke(1))
    await settled()
    closed.write(pen, stroke(1), stroke(1))
    closed.close()

    phone.answers(() => ({ outcome: 'ok' }))
    phone.connect(phone.open())
    await settled()
    expect(phone.read(pen)).toEqual(stroke(1))
    expect(phone.told).toEqual([])
  })

  it('leaves what an agent changed meanwhile as it is, shows it, and says so', async () => {
    const phone = setUp([...plan, [pen, stroke(1)]])
    const kept = phone.open()
    kept.write(pen, stroke(2), stroke(1))
    phone.put(pen, stroke(9))
    phone.connect(kept)
    await settled()
    expect(phone.read(pen)).toEqual(stroke(9))
    expect(phone.sent).toEqual([])
    expect(phone.told.map(({ lost }) => lost)).toEqual([{ why: 'changed' }])
    expect(phone.drawn.at(-1)!.changes).toEqual([{ path: ['draw', ...pen], value: stroke(9) }])
    expect(phone.disk.size).toBe(0)
  })

  it('is not put on a board or a page that is gone, and says so', async () => {
    const page = ['pages', 'plan', 'plan/2']
    const phone = setUp([...plan, [page, { place: 2 }]])
    const kept = phone.open()
    kept.write(['items', 'plan/2', 'pen-1'], stroke(1), undefined)
    kept.write(['items', 'old', 'pen-1'], stroke(1), undefined)
    phone.put(page, undefined)
    phone.connect(kept)
    await settled()
    expect(phone.sent).toEqual([])
    expect(phone.told.map(({ path, lost }) => [path[1], lost!.why])).toEqual([
      ['plan/2', 'gone'],
      ['old', 'gone'],
    ])
  })

  it('is taken back from a board that is gone without a word', async () => {
    const phone = setUp()
    const kept = phone.open()
    phone.connect(kept)
    phone.put(['boards', 'plan'], undefined)
    phone.home.set(keyOf(pen), { path: pen, value: stroke(1) })
    kept.write(pen, undefined, stroke(1))
    await settled()
    expect(phone.read(pen)).toBeUndefined()
    expect(phone.told).toEqual([])
    expect(phone.disk.size).toBe(0)
  })

  it('arrives after the new board and page that it is on', async () => {
    const phone = setUp([])
    const kept = phone.open()
    const item = ['items', 'new/2', 'pen-1']
    kept.write(item, stroke(1), undefined)
    kept.write(['pages', 'new', 'new/2'], { place: 2 }, undefined)
    kept.write(['boards', 'new'], { name: 'New' }, undefined)
    phone.connect(kept)
    await settled()
    expect(phone.sent).toEqual([['boards', 'new'], ['pages', 'new', 'new/2'], item])
    expect(phone.told).toEqual([])
  })

  it('is told of until the person has read it, also after the app was closed', async () => {
    const phone = setUp()
    const kept = phone.open()
    phone.answers(() => ({ outcome: 'refused', reason: 'too large' }))
    phone.connect(kept)
    kept.write(pen, stroke(1), undefined)
    kept.close()
    await settled()
    const again = phone.open()
    phone.connect(again)
    await settled()
    expect(phone.told.map(({ lost }) => lost)).toEqual([{ why: 'refused', reason: 'too large' }])
    await settled()
    expect(phone.disk.size).toBe(0)
  })

  it('stays drawn over what the home sends, and whole when its page or all data arrives again', () => {
    const phone = setUp()
    const kept = phone.open()
    kept.write(pen, stroke(2), stroke(1))
    kept.write(['boards', 'plan', 'name'], 'Trip', 'Plan')
    const over = (reset: boolean, changes: Fed['changes']) =>
      kept.over({ module: 'draw', reset, changes }).changes
    const mine = { path: ['draw', ...pen], value: stroke(2) }
    const name = { path: ['draw', 'boards', 'plan', 'name'], value: 'Trip' }
    const board = { path: ['draw', 'boards', 'plan'], value: { name: 'Plan' } }
    expect(over(false, [{ path: ['draw', ...pen], value: stroke(1) }])).toEqual([])
    expect(over(false, [{ path: ['draw', 'items', 'plan'] }])).toEqual([
      { path: ['draw', 'items', 'plan'] },
      mine,
    ])
    expect(over(false, [board])).toEqual([board, name])
    expect(over(true, [board])).toEqual([board, mine, name])
  })
})
