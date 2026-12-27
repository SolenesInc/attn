import { inflateSync } from 'fflate'
import type {
  ChatAssistantRow,
  ChatAttnRow,
  ChatCallRow,
  ChatCardRow,
  ChatEndRow,
  ChatNoticeRow,
  ChatReasoningRow,
  ChatTurnRow,
  ChatUserRow,
  ChatWentBackRow,
  ChatWorkRow,
} from './rows.generated'

export type ChatRow =
  | ChatUserRow
  | ChatAttnRow
  | ChatAssistantRow
  | ChatReasoningRow
  | ChatCallRow
  | ChatWorkRow
  | ChatNoticeRow
  | ChatTurnRow
  | ChatEndRow
  | ChatCardRow
  | ChatWentBackRow

const rowTags: Readonly<Record<ChatRow['_tag'], true>> = {
  user: true,
  attn: true,
  assistant: true,
  reasoning: true,
  call: true,
  work: true,
  notice: true,
  turn: true,
  end: true,
  card: true,
  went_back: true,
}

export type WireRow = ChatRow | { readonly _tag: 'unknown to this app'; readonly id: string }

const shownTags = new Set(Object.keys(rowTags))

export const isShown = (row: WireRow): row is ChatRow => shownTags.has(row._tag)

export const isRecord = (value: unknown): value is Readonly<Record<string, unknown>> =>
  typeof value === 'object' && value !== null && !Array.isArray(value)

const isRow = (value: unknown): value is WireRow =>
  isRecord(value) && typeof value['_tag'] === 'string' && typeof value['id'] === 'string'

export const rowsIn = (value: unknown): ReadonlyArray<WireRow> => {
  if (!Array.isArray(value) || !value.every(isRow)) throw new Error('a chat’s rows are malformed')
  return value
}

export const entryIn = (value: unknown): number | undefined => {
  if (value !== undefined && typeof value !== 'number') throw new Error('a chat’s entry is not a number')
  return value
}

export const firstEntry = (row: ChatRow): number | undefined => (row._tag === 'work' ? row.from : row.entry)

export const lastEntry = (row: ChatRow): number | undefined => (row._tag === 'work' ? row.to : row.entry)

export const waits = (row: WireRow): row is ChatCallRow =>
  isShown(row) && row._tag === 'call' && row.approval?.state === 'waiting'

export type FoldedRow = ChatWorkRow | ChatCallRow | ChatWentBackRow

export const holdsRows = (row: ChatRow): row is FoldedRow =>
  row._tag === 'work' || row._tag === 'went_back' || (row._tag === 'call' && row.calls !== undefined)

export const holdsEntry = (row: ChatRow, entry: number): boolean => {
  if (!holdsRows(row) || row._tag === 'went_back') return false
  const [from, to] = row._tag === 'work' ? [row.from, row.to] : [row.entry, row.to ?? row.entry]
  return from <= entry && entry <= to
}

export type Page = { readonly rows: ReadonlyArray<ChatRow>; readonly before: number | undefined }

export const readPage = (deflated: Uint8Array): Page => {
  const page: unknown = JSON.parse(new TextDecoder().decode(inflateSync(deflated)))
  if (!isRecord(page)) throw new Error('a page of a chat is malformed')
  return { rows: rowsIn(page['rows']).filter(isShown), before: entryIn(page['before']) }
}
