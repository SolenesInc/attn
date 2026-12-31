import type { Nodes } from 'mdast'
import { describe, expect, it } from 'vitest'
import { parseMarkdown, textOf } from './asks/markdown'
import { partOfMark, revisedPlan, withoutChanges, type Change } from './plans'

const plan = `# Booking the club boats

Members book boats on a **paper sheet** in the boathouse. Nobody can see from home what is free.

- Show which boats are free for the next 14 days.
- Stop two crews from booking the same boat.

1. Pick a boat.
2. Press [Book](https://example.com/book).

| Way | Cost a year |
| --- | --- |
| Spreadsheet | 0 kr |
| Booking service | 2,400 kr |

\`\`\`sh
book --boat 4
\`\`\`

Ask Sam.

Use the booking service.
`

const edits: ReadonlyArray<readonly [string, (text: string) => string]> = [
  ['nothing', (text) => text],
  ['a word', (text) => text.replace('14 days', '30 days')],
  ['words inside bold', (text) => text.replace('**paper sheet**', '**sheet of paper**')],
  ['the end of a sentence', (text) => text.replace('the same boat.', 'the same boat at the same time.')],
  ['a whole paragraph', (text) => text.replace('Ask Sam.\n\n', '')],
  ['a new paragraph', (text) => text.replace('Ask Sam.', 'Ask Sam.\n\nThen wait for Monday.')],
  ['a list item', (text) => text.replace('- Stop two crews from booking the same boat.\n', '')],
  ['a table cell', (text) => text.replace('2,400 kr', '3,000 kr')],
  ['a table row', (text) => text.replace('| Spreadsheet | 0 kr |\n', '')],
  ['code', (text) => text.replace('--boat 4', '--boat 5')],
  ['a link', (text) => text.replace('example.com/book', 'example.com/boats')],
  ['everything', () => 'Nothing is left of it.\n'],
  ['all to nothing', () => ''],
]

const wordsWithout = (node: Nodes, left: Change): string => {
  if (node.data?.change === left) return ''
  if ('value' in node) return `${node.value}`
  if (!('children' in node)) return ''
  const isInline = node.type === 'paragraph' || node.type === 'heading' || node.type === 'tableCell'
  const inside = node.children.map((child) => wordsWithout(child, left)).join('')
  return isInline ? ` ${inside} ` : inside
}

const flat = (text: string) =>
  text
    .replace(/\s+/g, ' ')
    .replace(/ (?=[.,:;])/g, '')
    .trim()

const changedWords = (node: Nodes, change: Change): ReadonlyArray<string> =>
  node.data?.change === change
    ? [textOf(node).trim()]
    : 'children' in node
      ? node.children.flatMap((child) => changedWords(child, change))
      : []

describe('a revised plan', () => {
  for (const [name, edit] of edits)
    it(`reads as the old plan and as the new one after a change of ${name}`, () => {
      const [before, now] = [plan, edit(plan)]
      const { shown } = revisedPlan(before, now)
      const read = (text: string) => flat(wordsWithout(parseMarkdown(text).root, 'old'))
      expect(flat(wordsWithout(shown.root, 'new'))).toBe(read(before))
      expect(flat(wordsWithout(shown.root, 'old'))).toBe(read(now))
      const hidden = withoutChanges(revisedPlan(before, now), new Set())
      expect(flat(wordsWithout(hidden.root, 'old'))).toBe(read(now))
      expect(JSON.stringify(hidden.root)).not.toContain('"change"')
    })

  it('changes no more words than the revision did', () => {
    const { shown, parts } = revisedPlan(plan, plan.replace('14 days', '30 days'))
    expect(parts.filter(({ isChanged }) => isChanged)).toHaveLength(1)
    expect(changedWords(shown.root, 'old')).toEqual(['14'])
    expect(changedWords(shown.root, 'new')).toEqual(['30'])
  })

  it('changes only the cell of a table that the revision changed', () => {
    const table = (who: string) => `| Boat | Seats | Who |\n|---|---|---|\n| Heron | 4 | ${who} |\n`
    const { shown } = revisedPlan(table('Everyone'), table('Adults'))
    expect(changedWords(shown.root, 'old')).toEqual(['Everyone'])
    expect(changedWords(shown.root, 'new')).toEqual(['Adults'])
  })
})

describe('the part that a mark is on', () => {
  const twice = 'Ask Sam.\n\nBook the boat.\n\nAsk Sam.\n'

  it('is the nearest of two equal paragraphs', () => {
    const read = revisedPlan(twice, twice)
    expect(partOfMark(read, { quote: 'Ask Sam.', line: 1 }, 'before')?.before).toBe(0)
    expect(partOfMark(read, { quote: 'Ask Sam.', line: 5 }, 'before')?.before).toBe(2)
  })

  it('stays known when the revision removed the paragraph, and when only the revision has it', () => {
    const read = revisedPlan(twice, 'Ask Sam.\n\nAsk Sam.\n\nPay by card.\n')
    expect(partOfMark(read, { quote: 'Book the boat.', line: 3 }, 'before')?.now).toBeNull()
    expect(partOfMark(read, { quote: 'Pay by card.', line: 5 }, 'before')?.before).toBeNull()
    expect(partOfMark(read, { quote: 'Never written.', line: 1 }, 'before')).toBeNull()
  })
})
