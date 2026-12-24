import { describe, expect, it } from 'vitest'
import { textBlocks } from './longText'

const rowsOf = (block: string) =>
  block.split('\n').reduce((rows, line) => rows + Math.max(1, Math.ceil(line.length / 40)), 0)

describe('long text on a phone', () => {
  it.each([
    ['many short lines', Array.from({ length: 5000 }, (_, i) => `line ${i}`).join('\n')],
    ['empty lines', '\n'.repeat(3000)],
    ['lines that wrap', Array.from({ length: 900 }, () => 'x'.repeat(130)).join('\n')],
  ])('draws %s in pieces a phone can draw, and loses none of it', (_, text) => {
    const blocks = textBlocks(text)
    expect(blocks.join('\n')).toBe(text)
    expect(Math.max(...blocks.map(rowsOf))).toBeLessThanOrEqual(200)
  })

  it('cuts one line that is too tall alone', () => {
    const line = '0123456789'.repeat(5000)
    const blocks = textBlocks(line)
    expect(blocks.join('')).toBe(line)
    expect(Math.max(...blocks.map(rowsOf))).toBeLessThanOrEqual(200)
  })

  it('keeps a short text whole', () => {
    expect(textBlocks('a\n\nb\n')).toEqual(['a\n\nb\n'])
    expect(textBlocks('')).toEqual([''])
  })
})
