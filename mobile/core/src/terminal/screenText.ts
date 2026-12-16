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

const linkOnRow = (line: TextLine, index: number): string | null => {
  const cell = line.cells[index]
  if (!cell) return null
  if (cell.uri !== null) return webScheme.test(cell.uri) ? cell.uri : null
  const at = line.cells.slice(0, index).reduce((length, before) => length + before.text.length, 0)
  const text = line.cells.map((one) => one.text).join('')
  for (const match of text.matchAll(written)) {
    const url = match[0].replace(trailing, '')
    if (at >= match.index && at < match.index + url.length) return url
  }
  return null
}

export const linkNear = (
  lines: ReadonlyArray<TextLine>,
  cols: number,
  row: number,
  col: number,
): string | null => {
  for (const near of [row, row - 1, row + 1]) {
    const line = lines.findLast((candidate) => candidate.row <= near)
    const link = line ? linkOnRow(line, (near - line.row) * cols + col) : null
    if (link !== null) return link
  }
  return null
}
