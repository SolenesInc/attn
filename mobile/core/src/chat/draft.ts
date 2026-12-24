import { Schema } from 'effect'

export const ChatPicture = Schema.Struct({
  id: Schema.String,
  width: Schema.Finite,
  height: Schema.Finite,
})
export type ChatPicture = typeof ChatPicture.Type

/** A message: its Markdown, which names a picture by its place, as `[Picture 1]`, and the pictures. */
export const Words = Schema.Struct({ text: Schema.String, pictures: Schema.Array(ChatPicture) })
export type Words = typeof Words.Type

export const noWords: Words = { text: '', pictures: [] }

/** What the home has of a chat's draft, and the save whose answer has not come. */
export const Kept = Schema.Struct({
  generation: Schema.Finite,
  confirmed: Words,
  sent: Schema.NullOr(Words),
  saving: Schema.NullOr(Schema.Finite),
})
export type Kept = typeof Kept.Type

export const nothingKept: Kept = { generation: 0, confirmed: noWords, sent: null, saving: null }

/** What this phone's storage has of a draft that its home has not confirmed. */
export const DraftCopy = Schema.Struct({
  pairingId: Schema.String,
  sessionId: Schema.String,
  words: Words,
  sending: Schema.NullOr(Words),
  kept: Kept,
})
export type DraftCopy = typeof DraftCopy.Type

export const saysNothing = ({ text, pictures }: Words): boolean => text === '' && pictures.length === 0

export const sameWords = (one: Words, other: Words): boolean =>
  one.text === other.text &&
  one.pictures.length === other.pictures.length &&
  one.pictures.every(({ id }, at) => id === other.pictures[at]?.id)

export const homeHas = ({ confirmed, sent }: Kept, words: Words): boolean =>
  sent === null && sameWords(confirmed, words)

export type Heard = { readonly take: 'mine' | 'theirs' | 'both'; readonly kept: Kept }

const holding = (generation: number, confirmed: Words): Kept => ({
  generation,
  confirmed,
  sent: null,
  saving: null,
})

/** Hears of a save by another device while the phone is connected. */
export const heard = (kept: Kept, words: Words, generation: number, theirs: Words): Heard =>
  generation > kept.generation && homeHas(kept, words)
    ? { take: 'theirs', kept: holding(generation, theirs) }
    : { take: 'mine', kept }

/** Meets the home's draft after a time apart. */
export const met = (kept: Kept, words: Words, generation: number, theirs: Words): Heard => {
  const known =
    generation <= kept.generation ||
    sameWords(kept.confirmed, theirs) ||
    sameWords(words, theirs) ||
    (kept.sent !== null && sameWords(kept.sent, theirs))
  const take = known ? 'mine' : sameWords(words, kept.confirmed) ? 'theirs' : 'both'
  return { take, kept: holding(generation, theirs) }
}

const pictureName = /(`[^`]*`|\[Picture [1-9]\d*\](?!\())/

/** The text with its picture names changed, outside code. A picture that `to` has no number for loses its name. */
const renumbered = (text: string, to: (number: number) => number | null): string =>
  text
    .split(pictureName)
    .map((piece) => {
      const number = Number(/^\[Picture ([1-9]\d*)\]$/.exec(piece)?.[1] ?? 0)
      if (number === 0) return piece
      const next = to(number)
      return next === null ? '' : `[Picture ${next}]`
    })
    .join('')

export const withoutPicture = ({ text, pictures }: Words, id: string): Words => {
  const gone = pictures.findIndex((picture) => picture.id === id) + 1
  if (gone === 0) return { text, pictures }
  return {
    text: renumbered(text, (number) => (number === gone ? null : number > gone ? number - 1 : number)),
    pictures: pictures.filter((picture) => picture.id !== id),
  }
}

/** Several messages as one, with every picture under its new number. */
export const together = (messages: ReadonlyArray<Words>): Words => {
  const pictures: Array<ChatPicture> = []
  const texts = messages.map((message) => {
    const places = message.pictures.map((picture) => {
      const held = pictures.findIndex(({ id }) => id === picture.id)
      return held >= 0 ? held + 1 : pictures.push(picture)
    })
    return renumbered(message.text, (number) => places[number - 1] ?? number)
  })
  return { text: texts.filter((text) => text.trim() !== '').join('\n\n'), pictures }
}

/** Whether every word and picture of `part` is in `whole`. */
export const includes = (whole: Words, part: Words): boolean =>
  whole.text.includes(part.text) && part.pictures.every(({ id }, at) => whole.pictures[at]?.id === id)
