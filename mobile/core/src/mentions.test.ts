import { describe, expect, it } from 'vitest'
import { mentionOf, namingWords, shortId, wordIndex, writtenIds } from './mentions'

const heron = '3f9a2c4e-8b1d-4c6e-9a7f-2d5e8c1b4a6f'

describe('the short id that copying gives', () => {
  it.each([
    [heron, 'ag-7yd2rk'],
    ['3f9a2c4d-1111-4c6e-9a7f-2d5e8c1b4a6f', 'ag-7yd2rk'],
    ['00000000-0000-4000-8000-000000000000', 'ag-000000'],
    ['00000003-0000-4000-8000-000000000000', 'ag-000000'],
    ['00000004-0000-4000-8000-000000000000', 'ag-000001'],
    ['ffffffff-ffff-4fff-bfff-ffffffffffff', 'ag-zzzzzz'],
    ['ag-7yd2rk', null],
    ['3f9a2c4e', null],
    ['3F9A2C4E-8b1d-4c6e-9a7f-2d5e8c1b4a6f', null],
    ['worker-chat', null],
  ])('of session %s', (id, short) => {
    expect(shortId({ kind: 'session', id })).toBe(short)
  })

  it.each([
    ['s-8yn82w', 's-8yn82w'],
    ['s-8yn82', null],
    ['s-8yn82l', null],
  ])('of seed %s', (id, short) => {
    expect(shortId({ kind: 'seed', id })).toBe(short)
  })
})

describe('the address of a link', () => {
  it.each([
    ['attn://seed/s-8yn82w', { kind: 'seed', id: 's-8yn82w' }],
    ['http://attn.localhost/#seed/s-8yn82w', { kind: 'seed', id: 's-8yn82w' }],
    [`attn://session/${heron}`, { kind: 'session', id: heron }],
    [`http://attn.localhost/#session/${heron}`, { kind: 'session', id: heron }],
    ['attn://bot/b-4m2k8p', { kind: 'bot', id: 'b-4m2k8p' }],
    ['http://attn.localhost/#bot/b-4m2k8p', null],
    ['https://attn.localhost/#seed/s-8yn82w', null],
    ['http://attn.localhost:80/#seed/s-8yn82w', null],
    ['http://attn.localhost/seed/s-8yn82w', null],
    ['http://attn.localhost/?q#seed/s-8yn82w', null],
    ['http://attn.localhost/#seed/s-8yn82w/x', null],
    ['http://attn.localhost/#seed/fix-checkout-total', null],
    ['http://attn.localhost/#session/ag-7yd2rk', null],
    ['http://attn.localhost.example.com/#seed/s-8yn82w', null],
  ])('%s', (href, mention) => {
    expect(mentionOf(href)).toEqual(mention)
  })
})

describe('the words of a text that name something', () => {
  const index = wordIndex({
    seed: (slug) => (slug === 'fix-ag-7yd2rk' || slug === 'ag-7yd2rk' ? 's-0d0d0d' : null),
    session: (ref) => (ref === 'ag-7yd2rk' || ref === '3f9a2c4e' ? heron : null),
  })
  const named = (text: string) =>
    index.split(text).flatMap((piece) => (typeof piece === 'string' ? [] : [[piece.text, piece.mention.id]]))

  it('takes a short session id for a session before a slug, and a longer slug before the id inside it', () => {
    expect(named('ag-7yd2rk, fix-ag-7yd2rk, 3f9a2c4e')).toEqual([
      ['ag-7yd2rk', heron],
      ['fix-ag-7yd2rk', 's-0d0d0d'],
      ['3f9a2c4e', heron],
    ])
  })

  it('leaves short forms plain that the home has not named', () => {
    expect(index.split('ag-000000 and 1ae70d37, xag-7yd2rk ag-7yd2rkx')).toEqual([
      'ag-000000 and 1ae70d37, xag-7yd2rk ag-7yd2rkx',
    ])
  })

  it('asks about a short form once it is whole', () => {
    expect(writtenIds('by ag-7yd2rk', true).refs).toEqual([])
    expect(writtenIds('by ag-7yd2rk.', true)).toEqual({
      seeds: [],
      sessions: [],
      slugs: [],
      refs: ['ag-7yd2rk'],
    })
    expect(writtenIds(`1ae70d37 and ${heron}`, false)).toEqual({
      seeds: [],
      sessions: [heron],
      slugs: [],
      refs: ['1ae70d37'],
    })
  })
  it('cuts a text at each word that may name something, with the ids inside a longer word after it', () => {
    expect(namingWords(`s-4n8r2k by ${heron}, fix-ag-7yd2rk at 1ae70d37 in s-4n8r2kx`)).toEqual([
      { text: 's-4n8r2k', words: ['s-4n8r2k'] },
      ' by ',
      { text: heron, words: [heron] },
      ', ',
      { text: 'fix-ag-7yd2rk', words: ['fix-ag-7yd2rk', 'ag-7yd2rk'] },
      ' at ',
      { text: '1ae70d37', words: ['1ae70d37'] },
      ' in ',
      { text: 's-4n8r2kx', words: ['s-4n8r2kx'] },
    ])
    expect(namingWords('Ship it')).toEqual(['Ship it'])
  })
})
