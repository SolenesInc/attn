// @vitest-environment node
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { beforeAll, describe, expect, it } from 'vitest'
import { loadGhosttyFromBytes, type Ghostty } from './ghostty/index'
import type { Target } from '../mentions'
import { fileUnderTap } from '../sessionFiles'
import { lineText, linkNear, referenceAt, rowsNear, textLines } from './screenText'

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

const heron = '3f9a2c4e-8b1d-4c6e-9a7f-2d5e8c1b4a6f'
const toHeron: Target = { kind: 'session', id: heron }
const toCheckout: Target = { kind: 'seed', id: 's-8yn82w' }

describe('the seed or session under a tap', () => {
  const hitAt = (output: string, row: number, col: number, size?: { cols?: number; rows?: number }) => {
    const terminal = shown(output, size)
    const rows = terminal.getScrollbackLength() + terminal.rows
    return referenceAt(textLines(terminal, 0, rows), terminal.cols, row, col)
  }
  const local = `http://attn.localhost/#session/${heron}`
  const reply = `${hyperlink(local, 'Heron')} fixed ${hyperlink('http://attn.localhost/#seed/s-8yn82w', 'checkout')}.\r\nA heron waded.`

  it.each<[string, string, number, number, ReturnType<typeof hitAt>]>([
    ['the name of a local session link', reply, 0, 4, { names: { target: toHeron }, from: 0, to: 5 }],
    ['the words between two links', reply, 0, 5, null],
    ['the phrase of a local seed link', reply, 0, 12, { names: { target: toCheckout }, from: 12, to: 20 }],
    ['the same name without a link', reply, 1, 3, null],
    [
      'a link in the form of a chat',
      hyperlink('attn://seed/s-8yn82w', 'checkout'),
      0,
      0,
      { names: { target: toCheckout }, from: 0, to: 8 },
    ],
    [
      'the part of a wrapped link on the row that was hit',
      `so then ${hyperlink('attn://seed/s-8yn82w', 'the long checkout fix')}`,
      1,
      1,
      { names: { target: toCheckout }, from: 0, to: 9 },
    ],
    [
      'an address that the program printed',
      '(attn://seed/s-8yn82w)',
      0,
      3,
      { names: { target: toCheckout }, from: 1, to: 20 },
    ],
    ['a bot', hyperlink('attn://bot/b-4m2k8p', 'Ledger'), 0, 1, null],
    ['a seed id', 'ask s-8yn82w, ok', 0, 4, { names: { words: ['s-8yn82w'] }, from: 4, to: 12 }],
    ['the comma after it', 'ask s-8yn82w, ok', 0, 12, null],
    ['the blank before it', 'ask s-8yn82w, ok', 0, 3, null],
    ['the empty row under it', 'ask s-8yn82w, ok\r\n', 1, 5, null],
    ['a short session id', 'ag-7yd2rk', 0, 8, { names: { words: ['ag-7yd2rk'] }, from: 0, to: 9 }],
    [
      'the rest of a wrapped full session id',
      `by ${heron}`,
      1,
      2,
      { names: { words: [heron] }, from: 0, to: 19 },
    ],
    [
      'an id inside a word like a slug',
      'fix-s-8yn82w',
      0,
      6,
      { names: { words: ['fix-s-8yn82w', 's-8yn82w'] }, from: 0, to: 12 },
    ],
    [
      'an id after wide characters',
      '漢字 s-8yn82w',
      0,
      5,
      { names: { words: ['s-8yn82w'] }, from: 5, to: 13 },
    ],
    ['the right half of a wide character beside an id', '漢s-8yn82w', 0, 1, null],
  ])('%s', (_name, output, row, col, hit) => {
    expect(hitAt(output, row, col)).toEqual(hit)
  })

  it('finds a link that has scrolled into history', () => {
    expect(hitAt(`${reply}\r\nb\r\nc\r\nd`, 0, 1, { rows: 3 })?.names).toEqual({ target: toHeron })
  })

  it.each([0, 1, 2])('never gives the browser a link to one, tapped on row %i', (row) => {
    for (const address of [local, 'http://attn.localhost/#seed/s-8yn82w', 'attn://seed/s-8yn82w'])
      for (const written of [hyperlink(address, 'Heron'), address])
        expect(tap(`\r\n${written}\r\n`, row, 1, { cols: 90 })).toBe(null)
  })

  it('still finds a web link beside one', () => {
    expect(tap(`${hyperlink(local, 'Heron')}\r\n\r\n${url}`, 1, 1, { cols: 90 })).toBe(url)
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
