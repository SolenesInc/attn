import { describe, expect, it } from 'vitest'
import { fileNamed, fileUnderTap, splitFiles, type ListedFiles } from './sessionFiles'

const listed: ListedFiles = {
  folder: '/Users/me/shop',
  files: [
    '/Users/me/shop/docs/plan.md',
    '/Users/me/shop/docs/plan.md.bak',
    '/Users/me/shop/main.go',
    '/Users/me/notes/a-long-name-of-a-file.txt',
  ].map((path) => ({ path })),
}
const plan = '/Users/me/shop/docs/plan.md'
const long = '/Users/me/notes/a-long-name-of-a-file.txt'

describe('a listed file in a text', () => {
  it.each([
    ['docs/plan.md', plan],
    ['./docs/plan.md:12', plan],
    ['/Users/me/shop/docs/plan.md:12:3', plan],
    ['~/notes/a-long-name-of-a-file.txt', long],
    ['plan.md', null],
    ['other/main.go', null],
    ['main.go is long', null],
  ])('%s', (text, path) => {
    expect(fileNamed(listed, text)).toBe(path)
  })

  it('leaves the words around it as they are', () => {
    expect(splitFiles(listed, 'See docs/plan.md, main.go:3. Not other.go.')).toEqual([
      'See ',
      { path: plan, text: 'docs/plan.md' },
      ', ',
      { path: '/Users/me/shop/main.go', text: 'main.go:3' },
      '. Not other.go.',
    ])
    expect(splitFiles(listed, 'Nothing here')).toEqual(['Nothing here'])
  })
})

describe('the file under a tap in a terminal', () => {
  const tap = (rows: ReadonlyArray<string>, row: number, word: string) =>
    fileUnderTap(listed, { rows, spots: [{ row, at: rows[row]!.indexOf(word) }] })

  it.each<[string, ReadonlyArray<string>, number, string, string | null]>([
    ['a path', ['Read(docs/plan.md) now'], 0, 'plan', plan],
    ['a path with a line', ['at docs/plan.md:12.'], 0, 'docs', plan],
    ['a path at the end of a sentence', ['I wrote docs/plan.md.'], 0, 'docs', plan],
    ['the longer of two', ['cp docs/plan.md.bak x'], 0, 'docs', `${plan}.bak`],
    ['the word beside it', ['Read docs/plan.md now'], 0, 'now', null],
    ['a path of another folder', ['old/docs/plan.md'], 0, 'plan', null],
    ['a path that is not listed', ['docs/plan.mdx'], 0, 'docs', null],
    ['a path over two rows', ['│ see ~/notes/a-long-na  │', '│   me-of-a-file.txt ok  │'], 0, 'notes', long],
    ['its second row', ['│ see ~/notes/a-long-na  │', '│   me-of-a-file.txt ok  │'], 1, 'file', long],
    ['the box around it', ['│ docs/plan.md │'], 0, '│', null],
  ])('%s', (_name, rows, row, word, path) => {
    expect(tap(rows, row, word)).toBe(path)
  })
})
