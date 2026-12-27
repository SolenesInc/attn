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
})
export type Point = typeof Point.Type

/** A point that is chosen and not sent, with the words that replace its message. */
export const Chosen = Schema.Struct({ point: Point, words: Words, edited: Schema.Boolean })
export type Chosen = typeof Chosen.Type

export const pointAt = (
  { conversation }: Pick<ChatView, 'conversation'>,
  row: ChatUserRow,
): Point | undefined =>
  row.back === undefined || conversation === undefined
    ? undefined
    : { row: row.id, entry: row.entry, conversation, bringsBack: row.back.brings_back }

export const chosenAt = (point: Point, { text, pictures = [] }: ChatUserRow): Chosen => ({
  point,
  words: { text, pictures: pictures.map(({ id, width, height }) => ({ id, width, height })) },
  edited: false,
})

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
  /** The words of the first turns, the point's first. */
  readonly said: ReadonlyArray<string>
  readonly sent: boolean
}

export const deckCards = 4

const saidIn = ({ text, pictures = [] }: ChatUserRow): string => {
  const line = text.trim().replace(/\s+/g, ' ')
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
    leaving: { point, turns: messages.length, said: messages.slice(0, deckCards).map(saidIn), sent },
  }
}
