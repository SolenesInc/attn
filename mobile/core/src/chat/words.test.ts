import { expect, it } from 'vitest'
import { pictureNames } from './words'

it.each([
  ['Match these', 2, ['Match these']],
  ['', 1, []],
  [
    '[Picture 2] like [Picture 1]?',
    2,
    [{ at: 1, label: 'Picture 2' }, ' like ', { at: 0, label: 'Picture 1' }, '?'],
  ],
  ['only [Picture 1], no [Picture 2]', 1, ['only ', { at: 0, label: 'Picture 1' }, ', no ', '[Picture 2]']],
  ['as `[Picture 1]` or [Picture 1](a.png)', 1, ['as ', '`[Picture 1]`', ' or [Picture 1](a.png)']],
])('splits %j with %i pictures at each picture it names', (text, count, pieces) => {
  expect(pictureNames(text, count)).toEqual(pieces)
})
