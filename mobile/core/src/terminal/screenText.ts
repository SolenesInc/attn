import type { Tapped } from '../sessionFiles'
import type { GhosttyCell, GhosttyTerminal } from './ghostty/index'

export type TextCell = { readonly text: string; readonly uri: string | null }
export type TextLine = { readonly row: number; readonly cells: ReadonlyArray<TextCell> }

// A 45-column phone terminal holds a 450-character URL in this many rows.
const joinedRows = 10

const webScheme = /^(?:https?|mailto):/i
const written = /(?<![A-Za-z0-9_])(?:https?:\/\/|mailto:)[^\s<>()"`]+/gi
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

const textBefore = (line: TextLine, index: number) =>
  line.cells.slice(0, index).reduce((length, { text }) => length + text.length, 0)

const linkOnRow = (line: TextLine, index: number): string | null => {
  const cell = line.cells[index]
  if (!cell) return null
  if (cell.uri !== null) return webScheme.test(cell.uri) ? cell.uri : null
  const at = textBefore(line, index)
  const text = line.cells.map((one) => one.text).join('')
  for (const match of text.matchAll(written)) {
    const url = match[0].replace(trailing, '')
    if (at >= match.index && at < match.index + url.length) return url
  }
  return null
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
    const link = line ? linkOnRow(line, (near - line.row) * cols + col) : null
    if (link !== null) return link
  }
  return null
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
