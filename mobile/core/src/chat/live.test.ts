import { readFileSync } from 'node:fs'
import { expect, it } from 'vitest'
import type { ChatRow } from './rows'
import type { ChatCallRow, ChatState } from './rows.generated'
import { backgroundCount, liveCount, liveWork, taskSaid } from './live'

const cases: ReadonlyArray<{
  readonly id: string
  readonly rows: ReadonlyArray<ChatRow>
  readonly state: ChatState
  readonly live: {
    readonly count: string
    readonly failed?: number
    readonly thought?: string
    readonly current?: string
    readonly folded: ReadonlyArray<string>
  } | null
  readonly background?: { readonly count?: string; readonly newest: string }
}> = JSON.parse(
  readFileSync(
    new URL('../../../../native/crates/attn-app/tests/fixtures/chat/live-work.json', import.meta.url),
    'utf8',
  ),
)

const waiting = (rows: ReadonlyArray<ChatRow>) => ({
  calls: rows.filter((row): row is ChatCallRow => row._tag === 'call' && row.approval?.state === 'waiting'),
  known: true,
})

it.each(cases)('folds and counts as the desktop does: $id', ({ rows, state, live, background }) => {
  const work = liveWork({ rows, state, waiting: waiting(rows) })
  expect({
    count: liveCount(work),
    failed: work.failed,
    thought: work.latestThought,
    current: work.current?.summary ?? work.current?.subject,
    folded: [...work.folded],
  }).toEqual({
    count: live?.count ?? '',
    failed: live?.failed ?? 0,
    thought: live?.thought ?? '',
    current: live?.current,
    folded: live?.folded ?? [],
  })

  const tasks = state.background ?? []
  expect(tasks.at(-1) && taskSaid(tasks.at(-1)!)).toEqual(background?.newest)
  if (background?.count !== undefined) expect(backgroundCount(tasks)).toBe(background.count)
})
