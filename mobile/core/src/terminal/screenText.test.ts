// @vitest-environment node
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { beforeAll, describe, expect, it } from 'vitest'
import { loadGhosttyFromBytes, type Ghostty } from './ghostty/index'
import { fileUnderTap } from '../sessionFiles'
import { lineText, linkNear, rowsNear, textLines } from './screenText'

const wasmPath = fileURLToPath(new URL('../../vendor/ghostty-vt/ghostty-vt.wasm', import.meta.url))

let ghostty: Ghostty

beforeAll(async () => {
  ghostty = await loadGhosttyFromBytes(readFileSync(wasmPath))
})

const shown = (output: string, size: { cols?: number; rows?: number } = {}) => {
  const terminal = ghostty.createTerminal(size.cols ?? 20, size.rows ?? 6, { scrollbackLimit: 1 << 20 })
  terminal.write(output)
  return terminal
}

const texts = (output: string, first: number, count: number, size?: { cols?: number; rows?: number }) =>
  textLines(shown(output, size), first, count).map(lineText)

const tap = (output: string, row: number, col: number, size?: { cols?: number; rows?: number }) => {
  const terminal = shown(output, size)
  const rows = terminal.getScrollbackLength() + terminal.rows
  return linkNear(textLines(terminal, 0, rows), terminal.cols, row, col)
}

const url = 'https://example.com/pull/16482'
const hyperlink = (uri: string, label: string) => `\x1b]8;;${uri}\x1b\\${label}\x1b]8;;\x1b\\`

describe('the text of a terminal screen', () => {
  it('joins the rows a line wrapped over, and keeps hard breaks apart', () => {
    expect(texts('one two three four five six\r\nnext', 0, 3)).toEqual([
      'one two three four five six',
      'next',
    ])
  })

  it('reads a whole wrapped line when only its later rows are asked for', () => {
    expect(texts(`${url}\r\nnext`, 1, 1)).toEqual([url])
  })

  it('joins a line that wraps from scrollback into the screen', () => {
    expect(texts(`${url}\r\na\r\nb`, 1, 2, { rows: 3 })).toEqual([url, 'a'])
  })

  it('keeps a wide character and a combined one whole', () => {
    expect(texts('漢字 é!', 0, 1)).toEqual(['漢字 é!'])
  })
})

describe('the link under a tap', () => {
  it.each<[string, string, number, number, string | null]>([
    ['a URL', `see ${url} now`, 0, 6, url],
    ['the wrapped rest of a URL', `see ${url} now`, 1, 2, url],
    ['a URL before punctuation', 'at https://a.io/x.', 0, 5, 'https://a.io/x'],
    ['a URL in brackets', '(https://a.io/x)', 0, 5, 'https://a.io/x'],
    ['plain words', 'no links here', 0, 3, null],
    ['a scheme inside a word', 'xhttps://a.io', 0, 4, null],
    ['the row under a URL', 'https://a.io\r\n', 1, 2, 'https://a.io'],
    ['two rows under a URL', 'https://a.io\r\n', 2, 2, null],
    ['a labelled hyperlink', `open ${hyperlink(url, 'the PR')}`, 0, 6, url],
    ['a hyperlink to a local file', hyperlink('file:///etc/hosts', 'hosts'), 0, 1, null],
  ])('%s', (_name, output, row, col, link) => {
    expect(tap(output, row, col)).toBe(link)
  })

  it('finds a URL that has scrolled into history', () => {
    expect(tap(`${url}\r\na\r\nb\r\nc\r\nd`, 0, 4, { rows: 3 })).toBe(url)
  })
})

describe('the listed file under a tap', () => {
  const plan = '/shop/docs/a-long-plan-name.md'
  const listed = { folder: '/shop', files: [{ path: plan }] }
  const opens = (output: string, row: number, col: number, size?: { cols?: number; rows?: number }) => {
    const terminal = shown(output, size)
    const rows = terminal.getScrollbackLength() + terminal.rows
    return fileUnderTap(listed, rowsNear(textLines(terminal, 0, rows), terminal.cols, row, col))
  }

  it.each<[string, string, number, number, string | null]>([
    ['the start of a path', 'in docs/a-long-plan-name.md ok', 0, 4, plan],
    ['the rest of it, wrapped by the terminal', 'in docs/a-long-plan-name.md ok', 1, 2, plan],
    ['the word after the wrapped path', 'in docs/a-long-plan-name.md ok', 1, 9, null],
    ['a path that the program broke', '| docs/a-long-p |\r\n| lan-name.md   |', 1, 4, plan],
    ['a path after wide characters', '漢字 docs/a-long-plan-name.md', 0, 5, plan],
    ['the row under a path', 'docs/a-long-plan-name.md\r\n', 2, 2, plan],
    ['a word under a path', 'docs/a-long-plan-name.md\r\nold.md', 2, 2, null],
    ['two rows under a path', 'docs/a-long-plan-name.md\r\n\r\n', 3, 2, null],
  ])('%s', (_name, output, row, col, path) => {
    expect(opens(output, row, col)).toBe(path)
  })

  it('finds a path that has scrolled into history', () => {
    expect(opens('docs/a-long-plan-name.md\r\na\r\nb\r\nc\r\nd', 1, 1, { rows: 3 })).toBe(plan)
  })
})
