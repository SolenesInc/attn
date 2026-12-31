/** The files that a home listed for a session, and the folder that its relative paths are from. */
export type ListedFiles = {
  readonly folder: string
  readonly files: ReadonlyArray<{ readonly path: string }>
}

export type FilePiece = string | { readonly path: string; readonly text: string }

/** The rows of a terminal around a tap, and the places in them that it may have meant, the likeliest first. */
export type Tapped = {
  readonly rows: ReadonlyArray<string>
  readonly spots: ReadonlyArray<{ readonly row: number; readonly at: number }>
}

const homeFolder = /^\/(?:Users|home)\/[^/]+(?=\/)/
const lineSuffix = /(?::\d+(?:-\d+)?){1,2}$/
const sentenceEnd = /[.:!?*]+$/
const word = /[^\s`"'<>()[\]{}|,;*]+/g

const cleaned = (path: string) => path.replace(/^(?:\.\/)+/, '')

/** The ways an agent writes the path: whole, from the session's folder, and from the home folder. */
const namesOf = (folder: string, path: string): ReadonlyArray<string> => [
  path,
  ...(folder !== '' && path.startsWith(`${folder}/`) ? [path.slice(folder.length + 1)] : []),
  ...(homeFolder.test(path) ? [path.replace(homeFolder, '~')] : []),
]

const indexes = new WeakMap<ListedFiles, ReadonlyMap<string, string>>()

const indexOf = (listed: ListedFiles): ReadonlyMap<string, string> => {
  const known = indexes.get(listed)
  if (known) return known
  const index = new Map(
    listed.files.flatMap(({ path }) => namesOf(listed.folder, path).map((name) => [name, path] as const)),
  )
  indexes.set(listed, index)
  return index
}

const lookupFile = (index: ReadonlyMap<string, string>, wordText: string): string | null => {
  const whole = wordText.startsWith('./') ? cleaned(wordText) : wordText
  const direct = index.get(whole)
  if (direct !== undefined) return direct
  if (!whole.includes(':')) return null
  return index.get(whole.replace(lineSuffix, '')) ?? null
}

/** The listed file that the whole text names. */
export const fileNamed = (listed: ListedFiles, text: string): string | null =>
  lookupFile(indexOf(listed), text.trim())

/** The text with each word that names a listed file taken out as its own piece. */
export const splitFiles = (listed: ListedFiles, text: string): ReadonlyArray<FilePiece> => {
  if (listed.files.length === 0 || text.length === 0) return [text]
  const index = indexOf(listed)
  const pieces: Array<FilePiece> = []
  let last = 0
  for (const match of text.matchAll(word)) {
    const raw = match[0]
    const lastCh = raw[raw.length - 1]
    const written =
      lastCh === '.' || lastCh === ':' || lastCh === '!' || lastCh === '?' || lastCh === '*'
        ? raw.replace(sentenceEnd, '')
        : raw
    const path = written === '' ? null : lookupFile(index, written)
    if (path === null) continue
    if (match.index > last) pieces.push(text.slice(last, match.index))
    pieces.push({ path, text: written })
    last = match.index + written.length
  }
  if (last === 0) return [text]
  if (last < text.length) pieces.push(text.slice(last))
  return pieces
}

const edge = /[\s\u2500-\u259f|]/
const inPath = /[A-Za-z0-9_~/.-]/

const fileAt = (listed: ListedFiles, rows: ReadonlyArray<string>, row: number, at: number): string | null => {
  let text = ''
  let tapped = -1
  const breaks = new Set<number>([0])
  rows.forEach((one, index) => {
    let start = 0
    let end = one.length
    while (start < end && edge.test(one[start]!)) start += 1
    while (end > start && edge.test(one[end - 1]!)) end -= 1
    if (index === row && at >= start && at < end) tapped = text.length + at - start
    text += one.slice(start, end)
    breaks.add(text.length)
  })
  if (tapped < 0) return null
  const starts = (index: number) =>
    breaks.has(index) || !inPath.test(text[index - 1]!) || text.slice(index - 2, index) === './'
  const ends = (index: number) => {
    if (breaks.has(index) || !inPath.test(text[index]!)) return true
    return text[index] === '.' && (breaks.has(index + 1) || !inPath.test(text[index + 1]!))
  }
  let best: { readonly name: string; readonly path: string } | null = null
  for (const [name, path] of indexOf(listed)) {
    if (best !== null && name.length <= best.name.length) continue
    for (let from = text.indexOf(name); from >= 0 && from <= tapped; from = text.indexOf(name, from + 1)) {
      if (tapped < from + name.length && starts(from) && ends(from + name.length)) best = { name, path }
    }
  }
  return best?.path ?? null
}

/**
 * The listed file whose path is under a tap. A path may go on over rows that the program broke itself, with a box or an
 * indent around them. The longest path wins.
 */
export const fileUnderTap = (listed: ListedFiles, { rows, spots }: Tapped): string | null => {
  for (const { row, at } of spots) {
    const path = fileAt(listed, rows, row, at)
    if (path !== null) return path
  }
  return null
}
