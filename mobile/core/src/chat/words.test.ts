import { expect, it } from 'vitest'
import type { ChatCallRow } from './rows.generated'
import { pictureNames, waitingFor } from './words'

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

it.each([
  [
    "a server's tool that its agent calls a command",
    { kind: 'execute', name: 'execute', server: 'github' },
    'Use github',
  ],
  ['a command', { kind: 'execute', name: 'execute' }, 'Run a command'],
  ['a tool of no kind', { kind: 'other', name: 'Notebook' }, 'Use Notebook'],
])('asks for %s by what the person decides on', (_, call, asks) => {
  expect(waitingFor(call as ChatCallRow)).toBe(asks)
})
