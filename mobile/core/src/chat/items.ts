import type { ChatView } from './chat'
import type { Leaving } from './goBack'
import { firstEntry, holdsEntry, holdsRows, type ChatRow, type FoldedRow } from './rows'
import type {
  ChatAssistantRow,
  ChatAttnRow,
  ChatCallRow,
  ChatCardRow,
  ChatEndRow,
  ChatNoticeRow,
  ChatPicture,
  ChatReasoningRow,
  ChatTurnRow,
  ChatUserRow,
  ChatWentBackRow,
  ChatWithdrawnInput,
  ChatWorkRow,
} from './rows.generated'
import { sameDay } from './words'

type StepRow = ChatAssistantRow | ChatReasoningRow | ChatCallRow | ChatNoticeRow

/** `aside` marks what a go-back set aside, shown under its row to read. */
export type ChatItem = { readonly key: string; readonly aside?: true } & (
  | { readonly kind: 'day'; readonly at: number }
  | { readonly kind: 'user'; readonly row: ChatUserRow }
  | { readonly kind: 'handed'; readonly row: ChatAttnRow; readonly open: boolean }
  | { readonly kind: 'notice'; readonly row: ChatNoticeRow }
  | { readonly kind: 'compaction'; readonly row: ChatNoticeRow; readonly inTurn: boolean }
  | { readonly kind: 'card'; readonly row: ChatCardRow }
  | { readonly kind: 'working' }
  | { readonly kind: 'worked'; readonly ms?: number; readonly open: boolean }
  | {
      readonly kind: 'group'
      readonly works: ReadonlyArray<ChatWorkRow>
      readonly ms?: number
      readonly open: boolean
      readonly depth: number
    }
  | {
      readonly kind: 'step'
      readonly row: StepRow
      readonly open: boolean
      readonly depth: number
      readonly thinking: boolean
    }
  | {
      readonly kind: 'reading'
      readonly failed?: string
      readonly rowId: string
      readonly holds: 'calls' | 'turns'
      readonly depth: number
    }
  | {
      readonly kind: 'wentBack'
      readonly row: ChatWentBackRow
      readonly open: boolean
      /** Whether the chat still runs the agent that it had when it went back. */
      readonly sameAgent: boolean
    }
  | { readonly kind: 'leaving'; readonly leaving: Leaving }
  | { readonly kind: 'workEnd' }
  | { readonly kind: 'answer'; readonly row: ChatAssistantRow; readonly settled?: { readonly at?: number } }
  | { readonly kind: 'end'; readonly row: ChatEndRow }
  | { readonly kind: 'turnEnd' }
)

type Boundary = ChatTurnRow | ChatEndRow

type OpeningRow = ChatUserRow | ChatAttnRow | ChatNoticeRow | ChatCardRow | ChatWentBackRow

type Run = {
  readonly before: ReadonlyArray<OpeningRow>
  readonly work: ReadonlyArray<StepRow | ChatWorkRow>
  readonly compactions: ReadonlyArray<ChatNoticeRow>
  readonly answer: ChatAssistantRow | undefined
  readonly boundary: Boundary | undefined
}

export type Shown = Pick<ChatView, 'rows' | 'state' | 'older' | 'unfolded' | 'waiting'> & {
  readonly leaving?: Leaving
}

const worksUnseen = ({ state, waiting }: Pick<ChatView, 'state' | 'waiting'>): boolean =>
  state?.silent === true && waiting.calls.length === 0

export const isCompaction = (row: ChatNoticeRow): boolean =>
  row.event === 'compacting' || row.event === 'compacted' || row.event === 'compaction_failed'

const says = (row: ChatRow | undefined): row is ChatAssistantRow =>
  row?._tag === 'assistant' && row.text.trim() !== ''

type RunRows = { readonly rows: ReadonlyArray<ChatRow>; readonly boundary: Boundary | undefined }

const withoutRepeats = (rows: ReadonlyArray<ChatRow>): ReadonlyArray<ChatRow> => {
  const continued = new Set(
    rows.flatMap((row) => (row._tag === 'notice' && row.event === 'continued' ? [`u/${row.id}`] : [])),
  )
  const byAttn = (row: ChatRow) =>
    (row._tag === 'user' && row.author?.id === 'attn') || (row._tag === 'attn' && row.from.kind === 'attn')
  return rows.filter((row) => !(byAttn(row) && continued.has(row.id)))
}

const foldedRun = ({ rows, boundary }: RunRows): Run => {
  const before: Array<OpeningRow> = []
  const work: Array<StepRow | ChatWorkRow> = []
  const compactions: Array<ChatNoticeRow> = []
  for (const row of withoutRepeats(rows)) {
    switch (row._tag) {
      case 'user':
      case 'attn':
      case 'card':
      case 'went_back':
        before.push(row)
        break
      case 'notice':
        if (row.event === 'interrupted') break
        if (work.length === 0) before.push(row)
        else if (boundary && isCompaction(row)) compactions.push(row)
        else work.push(row)
        break
      case 'assistant':
        if (says(row)) work.push(row)
        break
      case 'reasoning':
      case 'call':
      case 'work':
        work.push(row)
        break
    }
  }
  const answer = boundary?._tag === 'turn' ? work.findLast(says) : work.at(-1)
  return says(answer)
    ? { before, work: work.filter((row) => row !== answer), compactions, answer, boundary }
    : { before, work, compactions, answer: undefined, boundary }
}

const runsOf = (rows: ReadonlyArray<ChatRow>): ReadonlyArray<RunRows> => {
  const runs: Array<RunRows> = []
  let from = 0
  rows.forEach((row, index) => {
    if (row._tag !== 'turn' && row._tag !== 'end') return
    runs.push({ rows: rows.slice(from, index), boundary: row })
    from = index + 1
  })
  if (from < rows.length) runs.push({ rows: rows.slice(from), boundary: undefined })
  return runs
}

const isWithin = (row: FoldedRow, inner: ChatRow): boolean =>
  row._tag !== 'work' || (firstEntry(inner) ?? row.from) <= row.to

const readingItems = (row: FoldedRow, shown: Shown, depth: number): ReadonlyArray<ChatItem> => {
  const unfolded = shown.unfolded.get(row.id)
  const failed = unfolded?.failed
  if (failed === undefined && unfolded && !(unfolded.reading && unfolded.rows.length === 0)) return []
  const holds = row._tag === 'went_back' ? 'turns' : 'calls'
  const more = failed === undefined ? {} : { failed }
  return [{ kind: 'reading', key: `${row.id}/reading`, rowId: row.id, holds, depth, ...more }]
}

const foldedItems = (
  rows: ReadonlyArray<FoldedRow>,
  shown: Shown,
  opened: ReadonlySet<string>,
  depth: number,
): ReadonlyArray<ChatItem> =>
  rows.flatMap((row) => {
    const unfolded = shown.unfolded.get(row.id)
    const reading = readingItems(row, shown, depth)
    const rows = (unfolded?.rows ?? []).filter((inner) => isWithin(row, inner))
    return [...stepItems(rows, shown, opened, depth, false), ...reading]
  })

const stepItems = (
  rows: ReadonlyArray<ChatRow>,
  shown: Shown,
  opened: ReadonlySet<string>,
  depth: number,
  live: boolean,
): ReadonlyArray<ChatItem> => {
  const items: Array<ChatItem> = []
  for (let index = 0; index < rows.length; index++) {
    const row = rows[index]!
    switch (row._tag) {
      case 'work': {
        const works = [row]
        for (let next = rows[index + 1]; next?._tag === 'work'; next = rows[index + 1]) {
          works.push(next)
          index++
        }
        const key = works.at(-1)!.id
        const open = opened.has(key)
        items.push({ kind: 'group', key, works, open, depth })
        if (open) items.push(...foldedItems(works, shown, opened, depth + 1))
        break
      }
      case 'reasoning': {
        const thinking = row.streaming ?? (live && index === rows.length - 1)
        if (thinking || row.text.trim() !== '')
          items.push({ kind: 'step', key: row.id, row, open: opened.has(row.id), depth, thinking })
        break
      }
      case 'assistant':
      case 'notice':
      case 'call': {
        const open = opened.has(row.id)
        items.push({ kind: 'step', key: row.id, row, open, depth, thinking: false })
        if (open && holdsRows(row)) items.push(...foldedItems([row], shown, opened, depth + 1))
        break
      }
    }
  }
  return items
}

const openingItems = (
  row: OpeningRow,
  shown: Shown,
  opened: ReadonlySet<string>,
): ReadonlyArray<ChatItem> => {
  if (row._tag === 'user') return [{ kind: 'user', key: row.id, row }]
  if (row._tag === 'attn') return [{ kind: 'handed', key: row.id, row, open: opened.has(row.id) }]
  if (row._tag === 'card') return [{ kind: 'card', key: row.id, row }]
  if (row._tag === 'went_back') return wentBackItems(row, shown, opened)
  return isCompaction(row)
    ? [{ kind: 'compaction', key: row.id, row, inTurn: false }]
    : [{ kind: 'notice', key: row.id, row }]
}

const wentBackItems = (
  row: ChatWentBackRow,
  shown: Shown,
  opened: ReadonlySet<string>,
): ReadonlyArray<ChatItem> => {
  const open = opened.has(row.id)
  const since = shown.rows.slice(shown.rows.indexOf(row) + 1)
  const sameAgent = !since.some(({ _tag, event }) => _tag === 'notice' && event === 'model')
  const line: ChatItem = { kind: 'wentBack', key: row.id, row, open, sameAgent }
  if (!open) return [line]
  const { state } = shown
  const turns: Shown = {
    ...shown,
    rows: shown.unfolded.get(row.id)?.rows ?? [],
    ...(state === undefined ? {} : { state: { ...state, status: 'idle' } }),
  }
  const draws = isBotsOwn(shown) ? placedRunItems : foldedRunItems
  const items = runsOf(turns.rows).flatMap((run) => draws(run, turns, opened, `${row.id}/last`).items)
  return [
    line,
    ...[...items, ...readingItems(row, shown, 0)].map((item) => ({ ...item, aside: true as const })),
  ]
}

const runsNow = ({ boundary }: RunRows, shown: Shown, hasSteps: boolean): boolean => {
  const status = shown.state?.status ?? 'idle'
  return !boundary && !worksUnseen(shown) && (status === 'working' || (status === 'compacting' && hasSteps))
}

// A chat goes back later than the turns that follow it were said, once those came back.
const undated = new Set<ChatRow['_tag']>(['card', 'work', 'call', 'went_back'])

const startOf = (rows: ReadonlyArray<ChatRow>): number | undefined => {
  for (const row of rows)
    if (!undated.has(row._tag) && 'at' in row && typeof row.at === 'number') return row.at
  return undefined
}

type DrawnRun = { readonly items: ReadonlyArray<ChatItem>; readonly start: number | undefined }

const foldedRunItems = (
  run: RunRows,
  shown: Shown,
  opened: ReadonlySet<string>,
  unended: string,
): DrawnRun => {
  const { before, work, compactions, answer, boundary } = foldedRun(run)
  const live = runsNow(run, shown, work.length > 0)
  const key = boundary?.id ?? unended
  const items: Array<ChatItem> = before.flatMap((row) => openingItems(row, shown, opened))
  if (live) items.push({ kind: 'working', key: `${key}/working` })
  else if (work.length > 0)
    items.push({
      kind: 'worked',
      key: `${key}/worked`,
      open: opened.has(key),
      ...(boundary?.ms === undefined ? {} : { ms: boundary.ms }),
    })
  if (live || opened.has(key)) items.push(...stepItems(work, shown, opened, 0, live && !answer))
  if (!live && work.length > 0 && opened.has(key)) items.push({ kind: 'workEnd', key: `${key}/workEnd` })
  for (const row of compactions) items.push({ kind: 'compaction', key: row.id, row, inTurn: true })
  if (answer)
    items.push({
      kind: 'answer',
      key: answer.id,
      row: answer,
      ...(boundary ? { settled: boundary.at === undefined ? {} : { at: boundary.at } } : {}),
    })
  if (boundary?._tag === 'end') items.push({ kind: 'end', key: boundary.id, row: boundary })
  if (boundary || live || work.length > 0 || answer) items.push({ kind: 'turnEnd', key: `${key}/turnEnd` })
  return { items, start: startOf(before) }
}

const isStep = (row: ChatRow): boolean =>
  says(row) || row._tag === 'reasoning' || row._tag === 'call' || row._tag === 'work'

const placedRunItems = (
  run: RunRows,
  shown: Shown,
  opened: ReadonlySet<string>,
  unended: string,
): DrawnRun => {
  const { boundary } = run
  const rows = withoutRepeats(run.rows)
  const firstStep = rows.findIndex(isStep)
  const opening = firstStep < 0 ? rows.length : firstStep
  const live = runsNow(run, shown, firstStep >= 0)
  const key = boundary?.id ?? unended
  const drawn = (row: ChatRow, index: number): ReadonlyArray<ChatItem> => {
    switch (row._tag) {
      case 'user':
      case 'attn':
      case 'card':
      case 'went_back':
        return openingItems(row, shown, opened)
      case 'notice':
        if (row.event === 'interrupted') return []
        if (index < opening) return openingItems(row, shown, opened)
        return isCompaction(row)
          ? [{ kind: 'compaction', key: row.id, row, inTurn: true }]
          : stepItems([row], shown, opened, 0, false)
      case 'assistant':
        if (!says(row)) return []
        return [
          {
            kind: 'answer',
            key: row.id,
            row,
            ...(row.streaming ? {} : { settled: row.at === undefined ? {} : { at: row.at } }),
          },
        ]
      case 'work': {
        const open = opened.has(row.id)
        return [
          {
            kind: 'group',
            key: row.id,
            works: [row],
            ...(row.ms === undefined ? {} : { ms: row.ms }),
            open,
            depth: 0,
          },
          ...(open ? foldedItems([row], shown, opened, 1) : []),
        ]
      }
      case 'reasoning':
      case 'call':
        return stepItems([row], shown, opened, 0, live && index === rows.length - 1)
      case 'turn':
      case 'end':
        return []
    }
  }
  const items = rows.map(drawn)
  return {
    items: [
      ...items.slice(0, opening).flat(),
      ...(live ? [{ kind: 'working', key: `${key}/working` } as const] : []),
      ...items.slice(opening).flat(),
      ...(boundary?._tag === 'end' ? [{ kind: 'end', key: boundary.id, row: boundary } as const] : []),
      ...(boundary || live || firstStep >= 0 ? [{ kind: 'turnEnd', key: `${key}/turnEnd` } as const] : []),
    ],
    start: startOf(rows),
  }
}

const isBotsOwn = ({ state }: Shown): boolean => state?.shows !== undefined

export const foldKey = (item: Extract<ChatItem, { readonly kind: 'worked' }>): string =>
  item.key.slice(0, -'/worked'.length)

export const chatItems = (shown: Shown, opened: ReadonlySet<string>): ReadonlyArray<ChatItem> => {
  const items: Array<ChatItem> = []
  let day: number | undefined
  const runs = runsOf(shown.rows)
  const runItems = isBotsOwn(shown) ? placedRunItems : foldedRunItems
  for (const run of runs) {
    const { items: drawn, start } = runItems(run, shown, opened, 'live')
    const at = start ?? run.boundary?.at
    if (at !== undefined && drawn.length > 0) {
      const opens = day === undefined ? !shown.older.more : !sameDay(day, at)
      if (opens) items.push({ kind: 'day', key: `day/${drawn[0]!.key}`, at })
      day = run.boundary?.at ?? at
    }
    items.push(...drawn)
  }
  if (
    shown.state?.status === 'working' &&
    shown.leaving === undefined &&
    !worksUnseen(shown) &&
    (runs.length === 0 || runs.at(-1)!.boundary)
  )
    items.push({ kind: 'working', key: 'live/working' }, { kind: 'turnEnd', key: 'live/turnEnd' })
  if (shown.leaving) items.push({ kind: 'leaving', key: 'leaving', leaving: shown.leaving })
  return items
}

export type Way = {
  readonly opened: ReadonlySet<string>
  readonly at: 'shown' | 'reading' | 'earlier' | 'nowhere'
}

const foldsAway = (item: ChatItem, entry: number): boolean =>
  (item.kind === 'group' && !item.open && item.works.some((work) => holdsEntry(work, entry))) ||
  (item.kind === 'step' && !item.open && holdsEntry(item.row, entry))

export const wayTo = (
  shown: Shown,
  opened: ReadonlySet<string>,
  { id, entry }: Pick<ChatCallRow, 'id' | 'entry'>,
): Way => {
  const items = chatItems(shown, opened)
  if (items.some(({ key }) => key === id)) return { opened, at: 'shown' }
  if (items.some((item) => item.kind === 'reading' && item.failed === undefined))
    return { opened, at: 'reading' }
  const fold = items.find((item) => foldsAway(item, entry))
  if (fold) return wayTo(shown, new Set(opened).add(fold.key), { id, entry })
  const first = shown.rows.map(firstEntry).find((at) => at !== undefined)
  return { opened, at: shown.older.more && (first === undefined || first > entry) ? 'earlier' : 'nowhere' }
}

const lastStep = (rows: ReadonlyArray<ChatRow>): ChatRow | undefined =>
  rows.findLast((row) => row._tag !== 'card' && row._tag !== 'notice')

export const wasStopped = (rows: ReadonlyArray<ChatRow>): boolean => {
  const last = lastStep(rows)
  return last?._tag === 'end' && last.outcome === 'interrupted'
}

export const canContinue = ({ rows, state }: Pick<ChatView, 'rows' | 'state'>): boolean =>
  state?.status === 'idle' &&
  rows.findLast((row) => row._tag !== 'card' && !(row._tag === 'notice' && row.event !== 'continued'))
    ?._tag === 'end'

export type ComposerAction = 'Send' | 'Stop' | 'Steer' | 'Queue'

export const composerAction = (
  shown: Pick<ChatView, 'state' | 'waiting'>,
  hasWords: boolean,
): ComposerAction => {
  const { status = 'idle', compaction } = shown.state ?? {}
  if (status === 'idle' || worksUnseen(shown)) return 'Send'
  if (!hasWords) return compaction === 'idle' ? 'Send' : 'Stop'
  return status === 'working' || compaction === 'full' ? 'Steer' : 'Queue'
}

export type ReturnedWords = {
  readonly requestId: string
  /** Why the chat did not go back, when the request was to. */
  readonly stayed?: string
  readonly messages: ReadonlyArray<{ readonly text: string; readonly pictures: ReadonlyArray<ChatPicture> }>
}

const wordsIn = ({ text, pictures = [] }: ChatWithdrawnInput) => ({ text, pictures })

export const returnedBy = (
  rows: ReadonlyArray<ChatRow>,
  stops: ReadonlyArray<string>,
  goBacks: ReadonlyArray<string>,
): ReadonlyArray<ReturnedWords> =>
  rows.flatMap((row) => {
    if (row._tag === 'went_back') {
      const { requestId, withdrawn = [] } = row
      return requestId !== undefined && goBacks.includes(requestId)
        ? [{ requestId, messages: withdrawn.map(wordsIn) }]
        : []
    }
    if (row._tag !== 'notice' || row.event !== 'interrupted') return []
    const { requestId, author: stopper, withdrawn = [] } = row
    if (requestId === undefined) return []
    const messages = withdrawn.filter(({ author }) => author.id === stopper?.id).map(wordsIn)
    if (goBacks.includes(requestId)) return [{ requestId, messages, stayed: row.text }]
    return stops.includes(requestId) ? [{ requestId, messages }] : []
  })
