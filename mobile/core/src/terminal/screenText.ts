import { isTarget, mentionOf, wordsAt, type Target } from '../mentions'
import type { Tapped } from '../sessionFiles'
import type { GhosttyCell, GhosttyTerminal } from './ghostty/index'

export type TextCell = { readonly text: string; readonly uri: string | null }
export type TextLine = { readonly row: number; readonly cells: ReadonlyArray<TextCell> }

// A 45-column phone terminal holds a 450-character URL in this many rows.
const joinedRows = 10

const webScheme = /^(?:https?|mailto):/i
const written = /(?<![A-Za-z0-9_])(?:https?:\/\/|mailto:|attn:\/\/)[^\s<>()"`]+/gi
const trailing = /[.,;:!?'\]]+$/

const wraps = (terminal: GhosttyTerminal, row: number): boolean => {
  const history = terminal.getScrollbackLength()
  return row < history ? terminal.scrollbackRowWrapsIntoNext(row) : terminal.rowWrapsIntoNext(row - history)
}

const rowCells = (
  terminal: GhosttyTerminal,
  screen: ReadonlyArray<GhosttyCell>,
  row: number,
): Array<TextCell> => {
  const history = terminal.getScrollbackLength()
  const active = row - history
  const cells: ReadonlyArray<GhosttyCell> =
    row < history
      ? (terminal.getScrollbackLine(row) ?? [])
      : screen.slice(active * terminal.cols, (active + 1) * terminal.cols)
  return cells.map((cell, col) => {
    const text =
      cell.width === 0
        ? ''
        : cell.grapheme_len > 0
          ? row < history
            ? terminal.getScrollbackGraphemeString(row, col)
            : terminal.getGraphemeString(active, col)
          : String.fromCodePoint(cell.codepoint || 32)
    const uri =
      cell.hyperlink_id === 0
        ? null
        : row < history
          ? terminal.getScrollbackHyperlinkUri(row, col)
          : terminal.getHyperlinkUri(active, col)
    return { text, uri }
  })
}

export const textLines = (terminal: GhosttyTerminal, first: number, count: number): Array<TextLine> => {
  const end = terminal.getScrollbackLength() + terminal.rows
  const last = Math.min(end, first + count)
  let start = Math.max(0, first)
  while (start > 0 && first - start < joinedRows && wraps(terminal, start - 1)) start -= 1
  const screen = terminal.getViewport()
  const lines: Array<TextLine> = []
  for (let row = start; row < last;) {
    const line = { row, cells: rowCells(terminal, screen, row) }
    while (row + 1 < end && row - line.row + 1 < joinedRows && wraps(terminal, row)) {
      row += 1
      line.cells.push(...rowCells(terminal, screen, row))
    }
    lines.push(line)
    row += 1
  }
  return lines
}

export const lineText = (line: TextLine): string =>
  line.cells
    .map((cell) => cell.text)
    .join('')
    .trimEnd()

/** The cells that hold the characters of a line's text from `from` up to `to`. */
const cellsOf = (line: TextLine, from: number, to: number) => {
  let length = 0
  let start = 0
  for (const [index, { text }] of line.cells.entries()) {
    if (length <= from) start = index
    length += text.length
    if (length >= to) return { start, end: index + 1 }
  }
  return { start, end: line.cells.length }
}

const textBefore = (line: TextLine, index: number) =>
  line.cells.slice(0, index).reduce((length, { text }) => length + text.length, 0)

type Address = { readonly url: string; readonly start: number; readonly end: number }

const addressOnRow = (line: TextLine, index: number): Address | null => {
  const uri = line.cells[index]?.uri
  if (uri === undefined) return null
  if (uri !== null) {
    let start = index
    let end = index + 1
    while (line.cells[start - 1]?.uri === uri) start -= 1
    while (line.cells[end]?.uri === uri) end += 1
    return { url: uri, start, end }
  }
  const at = textBefore(line, index)
  const text = line.cells.map((one) => one.text).join('')
  for (const match of text.matchAll(written)) {
    const url = match[0].replace(trailing, '')
    if (at >= match.index && at < match.index + url.length)
      return { url, ...cellsOf(line, match.index, match.index + url.length) }
  }
  return null
}

const targetOf = (url: string): Target | null => {
  const mention = mentionOf(url)
  return mention !== null && isTarget(mention) ? mention : null
}

const rowsMeant = (row: number) => [row, row - 1, row + 1]

export const linkNear = (
  lines: ReadonlyArray<TextLine>,
  cols: number,
  row: number,
  col: number,
): string | null => {
  for (const near of rowsMeant(row)) {
    const line = lines.findLast((candidate) => candidate.row <= near)
    const url = line ? addressOnRow(line, (near - line.row) * cols + col)?.url : undefined
    if (url !== undefined && webScheme.test(url) && targetOf(url) === null) return url
  }
  return null
}

/** A seed or session under a tap: the one a link names, or the words that the home may know as one. */
export type ReferenceHit = {
  readonly names: { readonly target: Target } | { readonly words: ReadonlyArray<string> }
  /** The columns that it fills in the row that the tap hit. */
  readonly from: number
  readonly to: number
}

export const referenceAt = (
  lines: ReadonlyArray<TextLine>,
  cols: number,
  row: number,
  col: number,
): ReferenceHit | null => {
  const line = lines.findLast((candidate) => candidate.row <= row)
  if (line === undefined) return null
  const rowStart = (row - line.row) * cols
  let index = rowStart + col
  while (index > 0 && line.cells[index]?.text === '') index -= 1
  const hit = (names: ReferenceHit['names'], { start, end }: Pick<Address, 'start' | 'end'>) => ({
    names,
    from: Math.max(start, rowStart) - rowStart,
    to: Math.min(end, rowStart + cols) - rowStart,
  })
  const address = addressOnRow(line, index)
  if (address !== null) {
    const target = targetOf(address.url)
    return target && hit({ target }, address)
  }
  const at = textBefore(line, index)
  const found = wordsAt(line.cells.map(({ text }) => text).join(''), at)
  const [first] = found
  return first === undefined
    ? null
    : hit({ words: found.map(({ word }) => word) }, cellsOf(line, first.at, first.at + first.word.length))
}

// A path that a program broke itself goes on over at most this many lines to each side of a tap.
const brokenLines = 4

/** What a tap may have meant: the row that it hit, or the one above or below when it hit no words. */
export const rowsNear = (lines: ReadonlyArray<TextLine>, cols: number, row: number, col: number): Tapped => {
  const tapped = lines.findLastIndex((line) => line.row <= row)
  const first = Math.max(0, tapped - brokenLines)
  const near = lines.slice(first, tapped + brokenLines + 1)
  const line = lines[tapped]
  const words = line?.cells.slice((row - line.row) * cols, (row - line.row + 1) * cols) ?? []
  const isBlank = words.slice(col).every(({ text }) => text.trim() === '')
  return {
    rows: near.map(lineText),
    spots: (isBlank ? rowsMeant(row) : [row]).flatMap((meant) => {
      const index = near.findLastIndex((line) => line.row <= meant)
      const line = near[index]
      const cell = line === undefined ? -1 : (meant - line.row) * cols + col
      return line?.cells[cell] === undefined ? [] : [{ row: index, at: textBefore(line, cell) }]
    }),
  }
}
