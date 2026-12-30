import { Schema } from 'effect'
import { broughtFilesIn, formatBroughtFile } from '../files'

export const ChatPicture = Schema.Struct({
  id: Schema.String,
  width: Schema.Finite,
  height: Schema.Finite,
})
export type ChatPicture = typeof ChatPicture.Type

export const ChatFileStatus = Schema.Literals(['uploading', 'bringing', 'ready', 'failed'])
export type ChatFileStatus = typeof ChatFileStatus.Type

export const ChatFile = Schema.Struct({
  id: Schema.String,
  name: Schema.String,
  size: Schema.NullOr(Schema.Finite),
  mediaType: Schema.NullOr(Schema.String),
  localUri: Schema.NullOr(Schema.String),
  status: ChatFileStatus,
  progress: Schema.Finite,
  path: Schema.NullOr(Schema.String),
  uploaded: Schema.Boolean,
  error: Schema.NullOr(Schema.String),
  errorDismissed: Schema.optionalKey(Schema.Boolean),
})
export type ChatFile = typeof ChatFile.Type

export const ChatPictureUploadStatus = Schema.Literals(['uploading', 'failed'])
export type ChatPictureUploadStatus = typeof ChatPictureUploadStatus.Type

export const ChatPictureUpload = Schema.Struct({
  id: Schema.String,
  name: Schema.String,
  size: Schema.Finite,
  mediaType: Schema.String,
  localUri: Schema.String,
  width: Schema.NullOr(Schema.Finite),
  height: Schema.NullOr(Schema.Finite),
  status: ChatPictureUploadStatus,
  progress: Schema.Finite,
  error: Schema.NullOr(Schema.String),
  errorDismissed: Schema.optionalKey(Schema.Boolean),
})
export type ChatPictureUpload = typeof ChatPictureUpload.Type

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

export type InlineBroughtFile = {
  readonly name: string
  readonly path: string
}

export type ExtractedChatFiles = {
  readonly text: string
  readonly attached: ReadonlyArray<ChatFile>
  readonly inline: ReadonlyArray<InlineBroughtFile>
}

const readyChatFile = (name: string, path: string): ChatFile => ({
  id: path,
  name,
  size: null,
  mediaType: null,
  localUri: null,
  status: 'ready',
  progress: 0,
  path,
  uploaded: true,
  error: null,
})

const stripTrailingBlockSeparator = (prefix: string): string => {
  if (prefix.trim() === '') return ''
  const withoutIndent = prefix.replace(/[ \t]+$/, '')
  if (withoutIndent.endsWith('\r\n\r\n')) return withoutIndent.slice(0, -4)
  if (withoutIndent.endsWith('\n\n')) return withoutIndent.slice(0, -2)
  if (withoutIndent.endsWith('\r\n')) return withoutIndent.slice(0, -2)
  if (withoutIndent.endsWith('\n')) return withoutIndent.slice(0, -1)
  return withoutIndent
}

const formatAttachedBlock = (prose: string, paths: ReadonlyArray<string>): string => {
  if (paths.length === 0) return prose
  const block = paths.map(formatBroughtFile).join(' ')
  return prose.trim() === '' ? block : `${prose}\n\n${block}`
}

export const extractChatFiles = (text: string): ExtractedChatFiles => {
  const found = broughtFilesIn(text)
  if (found.length === 0) return { text, attached: [], inline: [] }

  let trailingStart: number | null = null
  const last = found[found.length - 1]!
  if (text.slice(last.end).trim() === '') {
    for (let i = found.length - 1; i >= 0; i--) {
      if (i < found.length - 1 && text.slice(found[i]!.end, found[i + 1]!.start).trim() !== '') break
      const prefix = text.slice(0, found[i]!.start)
      if (prefix.trim() === '' || /\n[ \t]*$/.test(prefix)) trailingStart = i
    }
  }

  const inlineSeen = new Set<string>()
  const inline: Array<InlineBroughtFile> = []
  const inlineEnd = trailingStart ?? found.length
  for (let i = 0; i < inlineEnd; i++) {
    const file = found[i]!
    if (inlineSeen.has(file.path)) continue
    inlineSeen.add(file.path)
    inline.push({ name: file.name, path: file.path })
  }

  if (trailingStart === null) return { text, attached: [], inline }

  const attachedSeen = new Set<string>()
  const attached: Array<ChatFile> = []
  for (let i = trailingStart; i < found.length; i++) {
    const file = found[i]!
    if (attachedSeen.has(file.path)) continue
    attachedSeen.add(file.path)
    attached.push(readyChatFile(file.name, file.path))
  }

  return {
    text: stripTrailingBlockSeparator(text.slice(0, found[trailingStart]!.start)),
    attached,
    inline,
  }
}

export const serializeChatFiles = (text: string, files: ReadonlyArray<ChatFile>): string => {
  const extracted = extractChatFiles(text)
  const present = new Set<string>(extracted.inline.map((file) => file.path))
  const paths: Array<string> = []
  for (const file of extracted.attached) {
    if (file.path !== null && !present.has(file.path)) {
      present.add(file.path)
      paths.push(file.path)
    }
  }
  let added = 0
  for (const file of files) {
    if (file.status !== 'ready' || file.path === null || file.path === '' || present.has(file.path)) continue
    present.add(file.path)
    paths.push(file.path)
    added++
  }
  return added === 0 ? text : formatAttachedBlock(extracted.text, paths)
}

export const wordsWithFiles = (words: Words, files: ReadonlyArray<ChatFile>): Words => {
  const text = serializeChatFiles(words.text, files)
  return text === words.text ? words : { ...words, text }
}

export const withBroughtFile = (words: Words, path: string): Words => {
  if (path === '' || broughtFilesIn(words.text).some((file) => file.path === path)) return words
  const extracted = extractChatFiles(words.text)
  const paths = [...extracted.attached.flatMap((file) => (file.path ? [file.path] : [])), path]
  return { ...words, text: formatAttachedBlock(extracted.text, paths) }
}

export const withoutBroughtFile = (words: Words, path: string): Words => {
  const extracted = extractChatFiles(words.text)
  if (extracted.attached.some((file) => file.path === path)) {
    const remaining = extracted.attached
      .filter((file) => file.path !== path)
      .flatMap((file) => (file.path ? [file.path] : []))
    return { ...words, text: formatAttachedBlock(extracted.text, remaining) }
  }
  const matches = broughtFilesIn(words.text).filter((file) => file.path === path)
  if (matches.length === 0) return words
  let next = words.text
  for (let i = matches.length - 1; i >= 0; i--) {
    const { start, end } = matches[i]!
    const beforeSpace = start > 0 && next[start - 1] === ' '
    const afterSpace = end < next.length && next[end] === ' '
    const atLineStart = start === 0 || next[start - 1] === '\n'
    const atLineEnd = end === next.length || next[end] === '\n'
    if (beforeSpace && afterSpace) next = next.slice(0, start) + next.slice(end + 1)
    else if (beforeSpace && atLineEnd) next = next.slice(0, start - 1) + next.slice(end)
    else if (atLineStart && afterSpace) next = next.slice(0, start) + next.slice(end + 1)
    else next = next.slice(0, start) + next.slice(end)
  }
  return { ...words, text: next }
}

export const chatDraftSendable = (
  words: Words,
  files: ReadonlyArray<ChatFile> = [],
  pendingPictures: ReadonlyArray<ChatPictureUpload> = [],
): boolean => {
  if (pendingPictures.length > 0) return false
  if (files.some((file) => file.status !== 'ready' || !file.path)) return false
  const composed = wordsWithFiles(words, files)
  return composed.text.trim() !== '' || composed.pictures.length > 0
}
