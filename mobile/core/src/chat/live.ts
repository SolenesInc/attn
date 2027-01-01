import type { ChatView } from './chat'
import { firstEntry, holdsRows, type ChatRow } from './rows'
import type { ChatBackgroundTask, ChatCallRow, ChatReasoningRow } from './rows.generated'
import { counted, heldBack, isHeadingOnlyThought, thoughtPreview } from './words'

type Chat = Pick<ChatView, 'rows' | 'state' | 'waiting'>

export const liveKey = 'live/calls'
export const backgroundKey = 'live/background'

/** What a working chat has done since its last words. */
export type LiveWork = {
  readonly calls: number
  readonly failed: number
  readonly thoughts: number
  readonly latestThought: string
  readonly current: ChatCallRow | undefined
  /** The rows that show in the transcript only while the live line is open. */
  readonly folded: ReadonlySet<string>
}

const nothing: LiveWork = {
  calls: 0,
  failed: 0,
  thoughts: 0,
  latestThought: '',
  current: undefined,
  folded: new Set(),
}

export const worksUnseen = ({ state, waiting }: Pick<Chat, 'state' | 'waiting'>): boolean =>
  state?.silent === true && waiting.calls.length === 0

export const works = (chat: Pick<Chat, 'state' | 'waiting'>): boolean =>
  (chat.state?.status === 'working' || chat.state?.status === 'compacting') && !worksUnseen(chat)

export const isThinking = (chat: Chat, row: ChatReasoningRow): boolean =>
  row.streaming ?? (works(chat) && chat.rows.at(-1) === row)

const goesOnWithLiveWork = new Set<ChatRow['_tag']>(['call', 'reasoning', 'notice', 'card'])

const callsFrom = ({ rows }: Chat): number =>
  rows.findLastIndex(({ _tag }) => !goesOnWithLiveWork.has(_tag)) + 1

const thoughtsFrom = ({ rows, state }: Chat, from: number): number => {
  const runEntry = state?.stopTarget?.entry ?? 0
  if (runEntry <= 0) return from
  const first = rows.findIndex((row) => (firstEntry(row) ?? 0) >= runEntry)
  return first < 0 ? rows.length : first
}

const madeRules = ({ approval }: ChatCallRow): boolean =>
  approval?.choice === 'session' || approval?.choice === 'always'

const offersAct = ({ can = [] }: ChatCallRow): boolean => can.length > 0

const staysInTranscript = (call: ChatCallRow): boolean =>
  offersAct(call) ||
  call.approval?.state === 'waiting' ||
  holdsRows(call) ||
  madeRules(call) ||
  heldBack(call)

export const liveWork = (chat: Chat): LiveWork => {
  if (!works(chat) || chat.state?.bot === true) return nothing
  const { rows, state } = chat
  const background = new Set(state?.background?.map(({ call }) => call))
  const firstCall = callsFrom(chat)
  const firstThought = thoughtsFrom(chat, firstCall)
  const folded = new Set<string>()
  let calls = 0
  let failed = 0
  let current: ChatCallRow | undefined
  let thoughts = 0
  let recent: ReadonlyArray<ChatReasoningRow> = []
  for (let index = Math.min(firstCall, firstThought); index < rows.length; index++) {
    const row = rows[index]!
    if (row._tag === 'call' && index >= firstCall && !background.has(row.id)) {
      calls++
      if (row.status === 'failed') failed++
      if (row.status === 'running' || current?.status !== 'running') current = row
      if (!staysInTranscript(row)) folded.add(row.id)
    } else if (row._tag === 'reasoning' && index >= firstThought) {
      if (isHeadingOnlyThought(row.text, isThinking(chat, row))) {
        thoughts++
        folded.add(row.id)
        recent = [row, ...recent.slice(0, 1)]
      } else if (row.text.trim() !== '') recent = []
    }
  }
  const latestThought =
    recent.map((row) => thoughtPreview(row.text, 'latest', isThinking(chat, row))).find(Boolean) ?? ''
  return { calls, failed, thoughts, latestThought, current, folded }
}

export const liveCount = ({ calls, thoughts }: LiveWork): string =>
  [calls > 0 && counted(calls, 'call', 'calls'), thoughts > 0 && counted(thoughts, 'thought', 'thoughts')]
    .filter(Boolean)
    .join(' · ')

const unnamed = { command: 'A command', agent: 'A subagent', other: 'A task' } as const

export const taskSaid = ({ description, kind }: ChatBackgroundTask): string => description ?? unnamed[kind]

export const backgroundCount = (tasks: ReadonlyArray<ChatBackgroundTask>): string => {
  const all = (kind: ChatBackgroundTask['kind']) => tasks.every((task) => task.kind === kind)
  const noun = all('command') ? 'commands' : all('agent') ? 'subagents' : 'tasks'
  return `${tasks.length} ${noun}`
}
