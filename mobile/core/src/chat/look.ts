import { Schema } from 'effect'
import { noWords, together, Words } from './draft'
import { entryIn, isRecord, readJson } from './rows'
import type { ChatUserRow } from './rows.generated'
import type { ChatTree } from './tree'

/** What the chat's agent writes about the messages that the user leaves. The protocol calls it a note. */
export const Summary = Schema.Union([
  Schema.TaggedStruct('Coming', { requestId: Schema.String }),
  Schema.TaggedStruct('Written', { text: Schema.String }),
  Schema.TaggedStruct('Failed', { why: Schema.String }),
])
export type Summary = typeof Summary.Type

export const ChangedFile = Schema.Struct({
  path: Schema.String,
  added: Schema.Finite,
  removed: Schema.Finite,
  how: Schema.Literals(['changes', 'goes away', 'comes back']),
})
export type ChangedFile = typeof ChangedFile.Type

export const ChangedFiles = Schema.Struct({
  added: Schema.Finite,
  removed: Schema.Finite,
  /** How many files stay because attn kept no copy. */
  leftOut: Schema.Finite,
  commits: Schema.Finite,
  files: Schema.Array(ChangedFile),
})
export type ChangedFiles = typeof ChangedFiles.Type

/** What restoring the files of a place would do. */
export const PlaceFiles = Schema.Union([
  Schema.TaggedStruct('Coming', {}),
  Schema.TaggedStruct('Differ', ChangedFiles.fields),
  Schema.TaggedStruct('Stay', { why: Schema.String }),
])
export type PlaceFiles = typeof PlaceFiles.Type

/** A place that the user looks at, and what a message sent from there takes along. */
export const Look = Schema.Struct({
  /** The place that the next message follows, 0 for the start. */
  place: Schema.Finite,
  /** The message that gets a new version, and the words for it, while the draft waits. */
  edits: Schema.NullOr(Schema.Struct({ said: Schema.String, words: Words, changed: Schema.Boolean })),
  summary: Schema.NullOr(Summary),
  /** Null until the home is asked. */
  files: Schema.NullOr(PlaceFiles),
  restores: Schema.Boolean,
})
export type Look = typeof Look.Type

export const lookAt = (place: number, edited: Words | null = null): Look => ({
  place,
  edits: edited && { said: lineOf(edited), words: edited, changed: false },
  summary: null,
  files: null,
  restores: false,
})

/** What the agent gets of the summary with the next send. */
export const summaryFor = ({ summary }: Look): string | null =>
  summary?._tag === 'Written' && summary.text.trim() !== '' ? summary.text.trim() : null

/** Whether the files go back with the next send. */
export const restoresFiles = ({ files, restores }: Look): boolean => restores && files?._tag !== 'Stay'

/** How a message left the place where the chat was, as its row tells. */
export const departureOf = (
  { entry, versions, restored, note }: Pick<ChatUserRow, 'entry' | 'versions' | 'restored' | 'note'>,
  tree: ChatTree | undefined,
): string | undefined => {
  if (versions !== undefined && versions[0] !== entry) return 'New branch'
  const departed = tree?.departed.has(entry) || restored !== undefined || note !== undefined
  return departed ? 'Back in this branch' : undefined
}

/** What the user wrote for a new version. The message's own words are still in the chat. */
export const writtenFor = (look: Look | null): Words =>
  look?.edits?.changed ? together([look.edits.words]) : noWords

/** A message as one line. */
export const lineOf = ({
  text,
  pictures,
}: {
  readonly text: string
  readonly pictures: { readonly length: number }
}) => {
  const line = text.trim().replace(/\s+/g, ' ')
  if (line !== '') return line
  return pictures.length === 1 ? 'Picture' : `${pictures.length} pictures`
}

const numberIn = (value: Readonly<Record<string, unknown>>, field: string) => entryIn(value[field]) ?? 0

const hows = { goes_away: 'goes away', comes_back: 'comes back' } as const

const fileIn = (value: unknown): ChangedFile => {
  if (!isRecord(value) || typeof value['path'] !== 'string') throw new Error('a changed file is malformed')
  const how = value['how']
  return {
    path: value['path'],
    added: numberIn(value, 'added'),
    removed: numberIn(value, 'removed'),
    how: how === 'goes_away' || how === 'comes_back' ? hows[how] : 'changes',
  }
}

export const readChangedFiles = (deflated: Uint8Array): ChangedFiles => {
  const page = readJson(deflated)
  if (!isRecord(page)) throw new Error('the changed files are malformed')
  const files = page['files'] ?? []
  if (!Array.isArray(files)) throw new Error('the changed files are malformed')
  return {
    added: numberIn(page, 'added'),
    removed: numberIn(page, 'removed'),
    leftOut: numberIn(page, 'left_out'),
    commits: numberIn(page, 'commits'),
    files: files.map(fileIn),
  }
}

/** How one file changes: the lines of its diff, or why there are none to show. */
export type FileDiff = { readonly patch: string } | { readonly none: 'binary' | 'too long' }

export const readFileDiff = (deflated: Uint8Array): FileDiff => {
  const page = readJson(deflated)
  if (!isRecord(page)) throw new Error('the change of a file is malformed')
  if (page['binary'] === true) return { none: 'binary' }
  if (page['too_long'] === true) return { none: 'too long' }
  return { patch: typeof page['patch'] === 'string' ? page['patch'] : '' }
}

export type Folder = {
  readonly path: string
  readonly files: ReadonlyArray<ChangedFile>
  readonly added: number
  readonly removed: number
}

const splitAt = (path: string) => path.lastIndexOf('/')

export const nameOf = ({ path }: { readonly path: string }): string => path.slice(splitAt(path) + 1)

/** The files whose path has those words, by their folder. */
export const foldersOf = (files: ReadonlyArray<ChangedFile>, sought: string): ReadonlyArray<Folder> => {
  const words = sought.trim().toLowerCase()
  const folders = new Map<string, Array<ChangedFile>>()
  for (const file of files) {
    if (!file.path.toLowerCase().includes(words)) continue
    const path = file.path.slice(0, Math.max(0, splitAt(file.path)))
    const others = folders.get(path)
    if (others) others.push(file)
    else folders.set(path, [file])
  }
  return [...folders]
    .map(([path, held]) => ({
      path,
      files: held,
      added: held.reduce((sum, { added }) => sum + added, 0),
      removed: held.reduce((sum, { removed }) => sum + removed, 0),
    }))
    .sort((one, other) => (one.path < other.path ? -1 : 1))
}
