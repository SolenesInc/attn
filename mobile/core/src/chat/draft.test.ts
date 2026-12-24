import { describe, expect, it } from 'vitest'
import { heard, met, nothingKept, together, withoutPicture, type Kept, type Words } from './draft'

const shot = (id: string) => ({ id, width: 4, height: 3 })
const words = (text: string, ...pictures: ReadonlyArray<string>): Words => ({
  text,
  pictures: pictures.map(shot),
})
const at = (generation: number, confirmed: Words, sent: Words | null = null): Kept => ({
  ...nothingKept,
  generation,
  confirmed,
  sent,
})

describe('a draft that meets its home after a time apart', () => {
  it.each<[string, Kept, Words, number, Words, 'mine' | 'theirs' | 'both']>([
    ['neither changed', at(3, words('a')), words('a'), 3, words('a'), 'mine'],
    ['only the phone changed', at(3, words('a')), words('ab'), 3, words('a'), 'mine'],
    ['only the home changed', at(3, words('a')), words('a'), 4, words('b'), 'theirs'],
    ['both changed', at(3, words('a')), words('ab'), 4, words('b'), 'both'],
    ['both changed to the same', at(3, words('a')), words('b'), 4, words('b'), 'mine'],
    ['a save whose answer was lost', at(3, words('a'), words('ab')), words('abc'), 4, words('ab'), 'mine'],
    ['the chat has no draft there', at(3, words('a')), words('ab'), 0, words(''), 'mine'],
    ['a picture was added at home', at(3, words('a')), words('a'), 4, words('a', 'p'), 'theirs'],
  ])('%s', (_, kept, mine, generation, theirs, take) => {
    expect(met(kept, mine, generation, theirs)).toEqual({ take, kept: at(generation, theirs) })
  })
})

it('follows a newer save by another device only while the home has everything written here', () => {
  const synced = at(3, words('a'))
  expect(heard(synced, words('a'), 4, words('b'))).toEqual({ take: 'theirs', kept: at(4, words('b')) })
  expect(heard(synced, words('ab'), 4, words('b'))).toEqual({ take: 'mine', kept: synced })
  expect(heard(synced, words('a'), 3, words('late'))).toEqual({ take: 'mine', kept: synced })
})

it('numbers the pictures of messages put together again, each picture once', () => {
  expect(
    together([
      words('[Picture 2] over [Picture 1]', 'a', 'b'),
      words('  '),
      words('not `[Picture 1]` but [Picture 1] and [Picture 2]', 'b', 'c'),
    ]),
  ).toEqual(
    words('[Picture 2] over [Picture 1]\n\nnot `[Picture 1]` but [Picture 2] and [Picture 3]', 'a', 'b', 'c'),
  )
})

it('takes a picture off with its name, and numbers the ones after it again', () => {
  expect(withoutPicture(words('[Picture 1] [Picture 2] [Picture 3]', 'a', 'b', 'c'), 'b')).toEqual(
    words('[Picture 1]  [Picture 2]', 'a', 'c'),
  )
})
