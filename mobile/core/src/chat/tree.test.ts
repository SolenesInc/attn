import { expect, it } from 'vitest'
import { forgottenFrom, takesVersions, treeOf, wayBack, type TreePlace } from './tree'

const place = (entry: number, after: number, goesOn = true): TreePlace => ({
  entry,
  after,
  said: String(entry),
  pictures: 0,
  added: 0,
  removed: 0,
  goesOn,
  whyNot: '',
})

const drawn = (places: ReadonlyArray<TreePlace>) => {
  const { rows } = treeOf(places)
  return rows.map(({ place: { entry }, depth }) => `${'  '.repeat(depth)}${entry}`)
}

it.each([
  ['one branch', [place(1, 0), place(2, 1), place(3, 2)], ['1', '2', '3']],
  ['a branch left behind', [place(1, 0), place(2, 1), place(3, 1)], ['1', '  2', '3']],
  [
    'an older branch gone on in',
    [place(1, 0), place(2, 1), place(3, 1), place(4, 2)],
    ['1', '  3', '2', '4'],
  ],
  [
    'branches in a branch',
    [place(1, 0), place(2, 1), place(3, 2), place(4, 2), place(5, 1)],
    ['1', '  2', '    3', '  4', '5'],
  ],
  ['other versions of the first message', [place(1, 0), place(2, 0), place(3, 0)], ['  1', '  2', '3']],
])('stands the newest message on the straight line in %s', (_, places, expected) => {
  expect(drawn(places)).toEqual(expected)
})

it('counts what the agent forgets, and takes a version only where the place before it goes on', () => {
  const tree = treeOf([place(1, 0), place(2, 1, false), place(3, 2), place(4, 1)])
  expect(forgottenFrom(tree, 3, 4)).toBe(2)
  expect(forgottenFrom(tree, 4, 0)).toBe(2)
  expect([1, 2, 3, 4].map((entry) => takesVersions(tree, entry))).toEqual([true, true, false, true])
})

it('lays out a chat of 20,000 messages in one branch', () => {
  const tree = treeOf(Array.from({ length: 20_000 }, (_, at) => place(at + 1, at)))
  expect(tree.rows.at(-1)).toMatchObject({ place: { entry: 20_000 }, depth: 0 })
  expect(wayBack(tree, 20_000).size).toBe(20_000)
})
