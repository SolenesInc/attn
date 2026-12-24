import type { ChatView } from './chat'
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
  ChatWorkRow,
} from './rows.generated'
import { sameDay } from './words'

type StepRow = ChatAssistantRow | ChatReasoningRow | ChatCallRow | ChatNoticeRow

export type ChatItem = { readonly key: string } & (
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
  | { readonly kind: 'reading'; readonly failed?: string; readonly rowId: string; readonly depth: number }
  | { readonly kind: 'workEnd' }
  | { readonly kind: 'answer'; readonly row: ChatAssistantRow; readonly settled?: { readonly at?: number } }
  | { readonly kind: 'end'; readonly row: ChatEndRow }
  | { readonly kind: 'turnEnd' }
)

type Boundary = ChatTurnRow | ChatEndRow

type Run = {
  readonly before: ReadonlyArray<ChatUserRow | ChatAttnRow | ChatNoticeRow | ChatCardRow>
  readonly work: ReadonlyArray<StepRow | ChatWorkRow>
  readonly compactions: ReadonlyArray<ChatNoticeRow>
  readonly answer: ChatAssistantRow | undefined
  readonly boundary: Boundary | undefined
}

export type Shown = Pick<ChatView, 'rows' | 'state' | 'older' | 'unfolded' | 'waiting'>

const worksUnseen = ({ state, waiting }: Pick<ChatView, 'state' | 'waiting'>): boolean =>
  state?.silent === true && waiting.calls.length === 0

export const isCompaction = (row: ChatNoticeRow): boolean =>
  row.event === 'compacting' || row.event === 'compacted' || row.event === 'compaction_failed'

const says = (row: ChatRow | undefined): row is ChatAssistantRow =>
  row?._tag === 'assistant' && row.text.trim() !== ''

const runOf = (rows: ReadonlyArray<ChatRow>, boundary: Boundary | undefined): Run => {
  const continued = new Set(
    rows.flatMap((row) => (row._tag === 'notice' && row.event === 'continued' ? [`u/${row.id}`] : [])),
  )
  const before: Array<ChatUserRow | ChatAttnRow | ChatNoticeRow | ChatCardRow> = []
  const work: Array<StepRow | ChatWorkRow> = []
  const compactions: Array<ChatNoticeRow> = []
  for (const row of rows) {
    switch (row._tag) {
      case 'user':
        if (row.author?.id === 'attn' && continued.has(row.id)) break
        before.push(row)
        break
      case 'attn':
        if (row.from.kind === 'attn' && continued.has(row.id)) break
        before.push(row)
        break
      case 'card':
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

const runsOf = (rows: ReadonlyArray<ChatRow>): ReadonlyArray<Run> => {
  const runs: Array<Run> = []
  let from = 0
  rows.forEach((row, index) => {
    if (row._tag !== 'turn' && row._tag !== 'end') return
    runs.push(runOf(rows.slice(from, index), row))
    from = index + 1
  })
  if (from < rows.length) runs.push(runOf(rows.slice(from), undefined))
  return runs
}

const foldedItems = (
  rows: ReadonlyArray<FoldedRow>,
  shown: Shown,
  opened: ReadonlySet<string>,
  depth: number,
): ReadonlyArray<ChatItem> =>
  rows.flatMap((row) => {
    const unfolded = shown.unfolded.get(row.id)
    const reading: ReadonlyArray<ChatItem> =
      unfolded?.failed !== undefined
        ? [{ kind: 'reading', key: `${row.id}/reading`, rowId: row.id, failed: unfolded.failed, depth }]
        : unfolded === undefined || (unfolded.reading && unfolded.rows.length === 0)
          ? [{ kind: 'reading', key: `${row.id}/reading`, rowId: row.id, depth }]
          : []
    return [...stepItems(unfolded?.rows ?? [], shown, opened, depth, false), ...reading]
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

const runStart = ({ before }: Run): number | undefined =>
  before.find((row) => row._tag !== 'card' && row.at !== undefined)?.at

const runItems = (run: Run, shown: Shown, opened: ReadonlySet<string>): ReadonlyArray<ChatItem> => {
  const { before, work, compactions, answer, boundary } = run
  const status = shown.state?.status ?? 'idle'
  const live =
    !boundary && !worksUnseen(shown) && (status === 'working' || (status === 'compacting' && work.length > 0))
  const key = boundary?.id ?? 'live'
  const items: Array<ChatItem> = before.map((row) => {
    if (row._tag === 'user') return { kind: 'user', key: row.id, row }
    if (row._tag === 'attn') return { kind: 'handed', key: row.id, row, open: opened.has(row.id) }
    if (row._tag === 'card') return { kind: 'card', key: row.id, row }
    return isCompaction(row)
      ? { kind: 'compaction', key: row.id, row, inTurn: false }
      : { kind: 'notice', key: row.id, row }
  })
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
  return items
}

export const foldKey = (item: Extract<ChatItem, { readonly kind: 'worked' }>): string =>
  item.key.slice(0, -'/worked'.length)

export const chatItems = (shown: Shown, opened: ReadonlySet<string>): ReadonlyArray<ChatItem> => {
  const items: Array<ChatItem> = []
  let day: number | undefined
  const runs = runsOf(shown.rows)
  for (const run of runs) {
    const drawn = runItems(run, shown, opened)
    const at = runStart(run) ?? run.boundary?.at
    if (at !== undefined && drawn.length > 0) {
      const opens = day === undefined ? !shown.older.more : !sameDay(day, at)
      if (opens) items.push({ kind: 'day', key: `day/${drawn[0]!.key}`, at })
      day = run.boundary?.at ?? at
    }
    items.push(...drawn)
  }
  if (
    shown.state?.status === 'working' &&
    !worksUnseen(shown) &&
    (runs.length === 0 || runs.at(-1)!.boundary)
  )
    items.push({ kind: 'working', key: 'live/working' }, { kind: 'turnEnd', key: 'live/turnEnd' })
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
  readonly messages: number
  readonly texts: ReadonlyArray<string>
  readonly pictures: ReadonlyArray<ChatPicture>
}

export const returnedBy = (
  rows: ReadonlyArray<ChatRow>,
  stops: ReadonlyArray<string>,
): ReadonlyArray<ReturnedWords> =>
  rows.flatMap((row) => {
    if (row._tag !== 'notice' || row.event !== 'interrupted') return []
    const { requestId, author: stopper, withdrawn = [] } = row
    if (requestId === undefined || !stops.includes(requestId)) return []
    const own = withdrawn.filter(({ author }) => author.id === stopper?.id)
    return [
      {
        requestId,
        messages: own.length,
        texts: own.map(({ text }) => text).filter((text) => text.trim() !== ''),
        pictures: own.flatMap(({ pictures = [] }) => pictures),
      },
    ]
  })
