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
  ChatWithdrawnInput,
  ChatWorkRow,
} from './rows.generated'
import { isHeadingOnlyThought, sameDay } from './words'

type StepRow = ChatAssistantRow | ChatReasoningRow | ChatCallRow | ChatNoticeRow

export type WorkingThought = {
  readonly key: string
  readonly row?: ChatReasoningRow
  readonly thinking: boolean
  readonly count: number
  readonly open: boolean
}

export type ChatItem = { readonly key: string } & (
  | { readonly kind: 'day'; readonly at: number }
  | { readonly kind: 'user'; readonly row: ChatUserRow; readonly reaction?: string }
  | { readonly kind: 'handed'; readonly row: ChatAttnRow; readonly open: boolean }
  | { readonly kind: 'notice'; readonly row: ChatNoticeRow }
  | { readonly kind: 'compaction'; readonly row: ChatNoticeRow }
  | { readonly kind: 'card'; readonly row: ChatCardRow; readonly reaction?: string }
  | { readonly kind: 'working'; readonly thought?: WorkingThought }
  | { readonly kind: 'work'; readonly row: ChatWorkRow; readonly open: boolean; readonly depth: number }
  | {
      readonly kind: 'step'
      readonly row: StepRow
      readonly open: boolean
      readonly depth: number
      readonly thinking: boolean
      /** The same call made again and again, as one line. */
      readonly repeated?: { readonly times: number; readonly ms?: number }
    }
  | {
      readonly kind: 'reading'
      readonly failed?: string
      readonly rowId: string
      readonly depth: number
    }
  | { readonly kind: 'answer'; readonly row: ChatAssistantRow; readonly settled?: { readonly at?: number } }
  | { readonly kind: 'end'; readonly row: ChatEndRow }
  | { readonly kind: 'turnEnd' }
  | { readonly kind: 'replyComes' }
)

type Boundary = ChatTurnRow | ChatEndRow

type OpeningRow = ChatUserRow | ChatAttnRow | ChatNoticeRow | ChatCardRow

export type Shown = Pick<ChatView, 'rows' | 'state' | 'older' | 'unfolded' | 'waiting'> & {
  readonly hiddenNotices?: ReadonlySet<string>
}

const worksUnseen = ({ state, waiting }: Pick<ChatView, 'state' | 'waiting'>): boolean =>
  state?.silent === true && waiting.calls.length === 0

export const isCompaction = (row: ChatNoticeRow): boolean =>
  row.event === 'compacting' || row.event === 'compacted' || row.event === 'compaction_failed'

const says = (row: ChatRow | undefined): row is ChatAssistantRow =>
  row?._tag === 'assistant' && row.text.trim() !== ''

type RunRows = { readonly rows: ReadonlyArray<ChatRow>; readonly boundary: Boundary | undefined }

const byAttn = (row: ChatRow): boolean =>
  (row._tag === 'user' && row.author?.id === 'attn') || (row._tag === 'attn' && row.from.kind === 'attn')

const withoutRepeats = (rows: ReadonlyArray<ChatRow>): ReadonlyArray<ChatRow> => {
  const continued = new Set(
    rows.flatMap((row) => (row._tag === 'notice' && row.event === 'continued' ? [`u/${row.id}`] : [])),
  )
  return rows.filter((row) => !(byAttn(row) && continued.has(row.id)))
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

const readingItems = (row: FoldedRow, shown: Shown, depth: number): ReadonlyArray<ChatItem> => {
  const unfolded = shown.unfolded.get(row.id)
  const failed = unfolded?.failed
  if (failed === undefined && unfolded && !(unfolded.reading && unfolded.rows.length === 0)) return []
  const more = failed === undefined ? {} : { failed }
  return [{ kind: 'reading', key: `${row.id}/reading`, rowId: row.id, depth, ...more }]
}

const isThinking = (row: ChatReasoningRow, live: boolean, isLast: boolean): boolean =>
  row.streaming ?? (live && isLast)

const liveHeadingStubs = (
  rows: ReadonlyArray<ChatRow>,
  live: boolean,
  key: string,
  opened: ReadonlySet<string>,
): {
  readonly thought: WorkingThought | undefined
  readonly hidden: ReadonlySet<string> | undefined
} => {
  let stubs: Set<string> | undefined
  let latest: { readonly row: ChatReasoningRow; readonly thinking: boolean } | undefined
  for (let index = 0; index < rows.length; index++) {
    const row = rows[index]!
    if (row._tag !== 'reasoning') continue
    const thinking = isThinking(row, live, index === rows.length - 1)
    if (isHeadingOnlyThought(row.text, thinking)) {
      stubs ??= new Set()
      stubs.add(row.id)
      latest = { row, thinking }
    } else if (row.text.trim() !== '') {
      latest = undefined
    }
  }
  if (stubs === undefined) return { thought: undefined, hidden: undefined }
  const stubKey = `${key}/working/thoughts`
  const open = opened.has(stubKey)
  return {
    thought: {
      key: stubKey,
      ...(latest === undefined ? { thinking: false } : { row: latest.row, thinking: latest.thinking }),
      count: stubs.size,
      open,
    },
    hidden: open ? undefined : stubs,
  }
}

const isRepeatOf = (one: ChatCallRow, other: ChatRow | undefined): boolean =>
  other?._tag === 'call' &&
  one.status === 'done' &&
  other.status === 'done' &&
  one.diff === undefined &&
  other.diff === undefined &&
  one.kind === other.kind &&
  one.name === other.name &&
  one.subject === other.subject &&
  one.summary === other.summary &&
  (one.output === undefined || one.kind !== 'edit') &&
  JSON.stringify(one.output) === JSON.stringify(other.output)

const repeatsFrom = (rows: ReadonlyArray<ChatRow>, index: number, row: ChatCallRow) => {
  let times = 1
  let ms = row.ms
  for (
    let next = rows[index + 1];
    next?._tag === 'call' && isRepeatOf(row, next);
    next = rows[index + times]
  ) {
    times++
    if (next.ms !== undefined) ms = (ms ?? 0) + next.ms
  }
  return times === 1 ? undefined : { times, ...(ms === undefined ? {} : { ms }) }
}

const callItems = (
  row: ChatCallRow,
  shown: Shown,
  opened: ReadonlySet<string>,
  depth: number,
  repeated?: ReturnType<typeof repeatsFrom>,
): ReadonlyArray<ChatItem> => {
  const open = opened.has(row.id)
  const more = repeated === undefined ? {} : { repeated }
  return [
    { kind: 'step', key: row.id, row, open, depth, thinking: false, ...more },
    ...(open && holdsRows(row) ? foldedItems(row, shown, opened, depth + 1) : []),
  ]
}

const workItems = (
  row: ChatWorkRow,
  shown: Shown,
  opened: ReadonlySet<string>,
  depth: number,
): ReadonlyArray<ChatItem> => {
  const open = opened.has(row.id)
  return [
    { kind: 'work', key: row.id, row, open, depth },
    ...(open ? foldedItems(row, shown, opened, depth + 1) : []),
  ]
}

const thoughtItems = (
  row: ChatReasoningRow,
  opened: ReadonlySet<string>,
  depth: number,
  thinking: boolean,
): ReadonlyArray<ChatItem> =>
  thinking || row.text.trim() !== ''
    ? [{ kind: 'step', key: row.id, row, open: opened.has(row.id), depth, thinking }]
    : []

const foldedItems = (
  folded: FoldedRow,
  shown: Shown,
  opened: ReadonlySet<string>,
  depth: number,
): ReadonlyArray<ChatItem> => {
  const rows = shown.unfolded.get(folded.id)?.rows ?? []
  const items: Array<ChatItem> = []
  for (let index = 0; index < rows.length; index++) {
    const row = rows[index]!
    switch (row._tag) {
      case 'work':
        items.push(...workItems(row, shown, opened, depth))
        break
      case 'reasoning':
        items.push(...thoughtItems(row, opened, depth, row.streaming === true))
        break
      case 'assistant':
      case 'notice':
        items.push({ kind: 'step', key: row.id, row, open: false, depth, thinking: false })
        break
      case 'call': {
        const repeated = repeatsFrom(rows, index, row)
        items.push(...callItems(row, shown, opened, depth, repeated))
        index += (repeated?.times ?? 1) - 1
        break
      }
    }
  }
  return [...items, ...readingItems(folded, shown, depth)]
}

const openingItems = (
  row: OpeningRow,
  shown: Shown,
  opened: ReadonlySet<string>,
): ReadonlyArray<ChatItem> => {
  if (row._tag === 'user') return [{ kind: 'user', key: row.id, row }]
  if (row._tag === 'attn') return [{ kind: 'handed', key: row.id, row, open: opened.has(row.id) }]
  if (row._tag === 'card') return [{ kind: 'card', key: row.id, row }]
  if (shown.hiddenNotices?.has(row.id)) return []
  if (row.event === 'interrupted') return []
  return [{ kind: isCompaction(row) ? 'compaction' : 'notice', key: row.id, row }]
}

const runsNow = ({ boundary }: RunRows, shown: Shown, hasSteps: boolean): boolean => {
  const status = shown.state?.status ?? 'idle'
  return !boundary && !worksUnseen(shown) && (status === 'working' || (status === 'compacting' && hasSteps))
}

const undated = new Set<ChatRow['_tag']>(['card', 'work', 'call'])

const startOf = (rows: ReadonlyArray<ChatRow>): number | undefined => {
  for (const row of rows)
    if (!undated.has(row._tag) && 'at' in row && typeof row.at === 'number') return row.at
  return undefined
}

type DrawnRun = { readonly items: ReadonlyArray<ChatItem>; readonly start: number | undefined }

const isStep = (row: ChatRow): boolean =>
  says(row) || row._tag === 'reasoning' || row._tag === 'call' || row._tag === 'work'

const runItems = (run: RunRows, shown: Shown, opened: ReadonlySet<string>, unended: string): DrawnRun => {
  const { boundary } = run
  const botsOwn = isBotsOwn(shown)
  const rows = withoutRepeats(run.rows)
  const firstStep = rows.findIndex(isStep)
  const live = runsNow(run, shown, firstStep >= 0)
  const key = boundary?.id ?? unended
  const last = rows.findLast(says)
  const { thought, hidden } =
    live && !botsOwn ? liveHeadingStubs(rows, live, key, opened) : { thought: undefined, hidden: undefined }
  const settled = (row: ChatAssistantRow) => {
    if (botsOwn) return row.streaming ? {} : { settled: row.at === undefined ? {} : { at: row.at } }
    if (boundary === undefined || row !== last) return {}
    return { settled: boundary.at === undefined ? {} : { at: boundary.at } }
  }
  const drawn = (row: ChatRow, index: number): ReadonlyArray<ChatItem> => {
    switch (row._tag) {
      case 'user':
      case 'attn':
      case 'card':
      case 'notice':
        return openingItems(row, shown, opened)
      case 'assistant':
        return says(row) ? [{ kind: 'answer', key: row.id, row, ...settled(row) }] : []
      case 'call':
        return callItems(row, shown, opened, 0)
      case 'reasoning':
        return botsOwn || hidden?.has(row.id)
          ? []
          : thoughtItems(row, opened, 0, isThinking(row, live, index === rows.length - 1))
      case 'work':
        return botsOwn ? [] : workItems(row, shown, opened, 0)
      case 'turn':
      case 'end':
        return []
    }
  }
  const working: ReadonlyArray<ChatItem> =
    live && !botsOwn ? [{ kind: 'working', key: `${key}/working`, ...(thought ? { thought } : {}) }] : []
  const steps = firstStep < 0 ? rows.length : firstStep
  return {
    items: [
      ...rows.slice(0, steps).flatMap(drawn),
      ...working,
      ...rows.slice(steps).flatMap((row, index) => drawn(row, steps + index)),
      ...(boundary?._tag === 'end' ? [{ kind: 'end', key: boundary.id, row: boundary } as const] : []),
      ...(boundary || live || firstStep >= 0 ? [{ kind: 'turnEnd', key: `${key}/turnEnd` } as const] : []),
    ],
    start: startOf(rows),
  }
}

const isBotsOwn = ({ state }: Shown): boolean => state?.bot === true

/** Whether the chat still works on a message of the user, also when it has said something about it. */
const replyComes = (shown: Shown): boolean =>
  (shown.state?.status === 'working' || shown.state?.status === 'compacting') &&
  !worksUnseen(shown) &&
  shown.waiting.calls.length === 0 &&
  (shown.state.inbox?.some(({ author }) => author?.id !== 'attn') === true ||
    runsOf(shown.rows).some(
      ({ rows, boundary }) =>
        boundary === undefined && rows.some((row) => row._tag === 'user' && !byAttn(row)),
    ))

/** The question that a card of a bot's chat asks. */
export const askOfCard = ({ subject }: ChatCardRow): string | undefined => {
  const ask = typeof subject === 'object' && subject !== null && 'ask' in subject ? subject.ask : undefined
  return typeof ask === 'string' ? ask : undefined
}

/** Puts the emoji of each reaction on its message, or on the card of the question that the message answers. */
const withReactions = (items: ReadonlyArray<ChatItem>): ReadonlyArray<ChatItem> => {
  const reacted = items.flatMap((item) =>
    item.kind === 'user' && item.row.reaction !== undefined ? [item.row] : [],
  )
  if (reacted.length === 0) return items
  const cards = new Set(items.flatMap((item) => (item.kind === 'card' ? [askOfCard(item.row)] : [])))
  const onCard = (row: ChatUserRow) => row.ask !== undefined && cards.has(row.ask)
  const ofAsk = new Map<string | undefined, string | undefined>(
    reacted.filter(onCard).map(({ ask, reaction }) => [ask, reaction]),
  )
  return items.map((item) => {
    if (item.kind !== 'user' && item.kind !== 'card') return item
    const { reaction } = item.kind === 'card' ? { reaction: ofAsk.get(askOfCard(item.row)) } : item.row
    if (reaction === undefined || (item.kind === 'user' && onCard(item.row))) return item
    return { ...item, reaction }
  })
}

export const chatItems = (shown: Shown, opened: ReadonlySet<string>): ReadonlyArray<ChatItem> => {
  const items: Array<ChatItem> = []
  let day: number | undefined
  const runs = runsOf(shown.rows)
  const botsOwn = isBotsOwn(shown)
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
  if (botsOwn) {
    if (replyComes(shown)) items.push({ kind: 'replyComes', key: 'live/reply' })
  } else if (
    shown.state?.status === 'working' &&
    !worksUnseen(shown) &&
    (runs.length === 0 || runs.at(-1)!.boundary)
  )
    items.push({ kind: 'working', key: 'live/working' }, { kind: 'turnEnd', key: 'live/turnEnd' })
  return withReactions(items)
}

export type Way = {
  readonly opened: ReadonlySet<string>
  readonly at: 'shown' | 'reading' | 'earlier' | 'nowhere'
}

const foldsAway = (item: ChatItem, entry: number): boolean =>
  (item.kind === 'work' || item.kind === 'step') && !item.open && holdsEntry(item.row, entry)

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

export const canContinue = ({ rows, state }: Pick<ChatView, 'rows' | 'state'>): boolean => {
  const last = rows.findLast(
    (row) => row._tag !== 'card' && !(row._tag === 'notice' && row.event !== 'continued'),
  )
  return state?.status === 'idle' && last?._tag === 'end' && last.outcome === 'interrupted'
}

export type ComposerAction = 'Send' | 'Stop' | 'Steer' | 'Queue'

export const composerAction = (
  shown: Pick<ChatView, 'state' | 'waiting'>,
  hasWords: boolean,
  away = false,
): ComposerAction => {
  const { status = 'idle', compaction } = shown.state ?? {}
  if (status === 'idle' || worksUnseen(shown)) return 'Send'
  if (away) return 'Stop'
  if (!hasWords) return compaction === 'idle' ? 'Send' : 'Stop'
  return status === 'working' || compaction === 'full' ? 'Steer' : 'Queue'
}

export type ReturnedWords = {
  readonly requestId: string
  /** Why the chat did not go on from another place, when the request was to. */
  readonly stayed?: string
  readonly messages: ReadonlyArray<{ readonly text: string; readonly pictures: ReadonlyArray<ChatPicture> }>
}

export const wordsIn = ({ text, pictures = [] }: Pick<ChatWithdrawnInput, 'text' | 'pictures'>) => ({
  text,
  pictures,
})

export const returnedBy = (
  rows: ReadonlyArray<ChatRow>,
  stops: ReadonlyArray<string>,
  departures: ReadonlyArray<string>,
): ReadonlyArray<ReturnedWords> =>
  rows.flatMap((row) => {
    if (row._tag !== 'notice' || row.event !== 'interrupted') return []
    const { requestId, author: stopper, withdrawn = [] } = row
    if (requestId === undefined) return []
    const messages = withdrawn.filter(({ author }) => author.id === stopper?.id).map(wordsIn)
    if (departures.includes(requestId)) return [{ requestId, messages, stayed: row.text }]
    return stops.includes(requestId) ? [{ requestId, messages }] : []
  })
