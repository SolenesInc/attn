import { Schema } from 'effect'
import type { ChatView } from './chat'
import { noWords, together, Words } from './draft'
import type { ChatRow } from './rows'
import type { ChatUserRow } from './rows.generated'

/** The user's message that a chat goes back to: it and everything after it leave with the next send. */
export const Point = Schema.Struct({
  row: Schema.String,
  entry: Schema.Finite,
  conversation: Schema.String,
  bringsBack: Schema.Boolean,
  summarizes: Schema.Boolean,
})
export type Point = typeof Point.Type

/** What the chat's agent writes about the turns that leave. The protocol calls it a note. */
export const Summary = Schema.Union([
  Schema.TaggedStruct('Coming', { requestId: Schema.String }),
  Schema.TaggedStruct('Written', { text: Schema.String }),
  Schema.TaggedStruct('Failed', { why: Schema.String }),
])
export type Summary = typeof Summary.Type

/** What taking the files back with the turns would do. */
export const PointFiles = Schema.Union([
  Schema.TaggedStruct('Coming', {}),
  /** The agent changed them, and the new count is on its way. */
  Schema.TaggedStruct('Moved', {}),
  Schema.TaggedStruct('Change', {
    changes: Schema.Finite,
    added: Schema.Finite,
    removed: Schema.Finite,
    leftOut: Schema.Finite,
  }),
  Schema.TaggedStruct('Stay', { why: Schema.String }),
])
export type PointFiles = typeof PointFiles.Type

/** A point that is chosen and not sent, with the words that replace its message. */
export const Chosen = Schema.Struct({
  point: Point,
  words: Words,
  edited: Schema.Boolean,
  summary: Schema.NullOr(Summary),
  /** Null until the home is asked. */
  files: Schema.NullOr(PointFiles),
  /** The person chose that the files go back too. */
  takesFiles: Schema.Boolean,
})
export type Chosen = typeof Chosen.Type

export const pointAt = (
  { conversation }: Pick<ChatView, 'conversation'>,
  row: ChatUserRow,
): Point | undefined =>
  row.back === undefined || conversation === undefined
    ? undefined
    : {
        row: row.id,
        entry: row.entry,
        conversation,
        bringsBack: row.back.brings_back,
        summarizes: row.back.note === true,
      }

export const chosenAt = (point: Point, { text, pictures = [] }: ChatUserRow): Chosen => ({
  point,
  words: { text, pictures: pictures.map(({ id, width, height }) => ({ id, width, height })) },
  edited: false,
  summary: null,
  files: null,
  takesFiles: false,
})

/** What the agent gets of the summary with the next send. */
export const summaryFor = ({ summary }: Chosen): string | null =>
  summary?._tag === 'Written' && summary.text.trim() !== '' ? summary.text.trim() : null

/** Whether the files go back with the next send. A choice made counts unless they cannot, as the agent may still change them. */
export const returnsFiles = ({ files, takesFiles }: Chosen): boolean => takesFiles && files?._tag !== 'Stay'

export const stands = (
  point: Point,
  { conversation, rows, older }: Pick<ChatView, 'conversation' | 'rows' | 'older'>,
): boolean =>
  conversation === undefined ||
  (conversation === point.conversation && (older.more || rows.some(({ id }) => id === point.row)))

/** What the person wrote for a point that is gone. The message's own words are still in the chat. */
export const writtenFor = (chosen: Chosen | null): Words =>
  chosen?.edited ? together([chosen.words]) : noWords

export type Leaving = {
  readonly point: Point
  readonly turns: number
  /** The first words of the message chosen. */
  readonly said: string
  readonly sent: boolean
}

export const lineOf = (text: string): string => text.trim().replace(/\s+/g, ' ')

const saidIn = ({ text, pictures = [] }: ChatUserRow): string => {
  const line = lineOf(text)
  if (line !== '') return line
  return pictures.length === 1 ? 'Picture' : `${pictures.length} pictures`
}

export type Folded = { readonly rows: ReadonlyArray<ChatRow>; readonly leaving: Leaving | undefined }

/** Takes the turns from the point on out of the rows. */
export const foldedAt = (rows: ReadonlyArray<ChatRow>, point: Point | null, sent: boolean): Folded => {
  const from = point === null ? -1 : rows.findIndex(({ id }) => id === point.row)
  if (point === null || from < 0) return { rows, leaving: undefined }
  const messages = rows.slice(from).filter((row) => row._tag === 'user')
  return {
    rows: rows.slice(0, from),
    leaving: { point, turns: messages.length, said: saidIn(messages[0]!), sent },
  }
}
