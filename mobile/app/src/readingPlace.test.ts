import { assert, describe, it } from '@effect/vitest'
import { offsetOf, readingPlaceAt } from './readingPlace'

type Block = { y: number; height: number; first?: Block | undefined; next?: Block | undefined }

const measure = ({ y, height }: Block) => ({ y, height })

const page = (heights: ReadonlyArray<number>, top = 60) => {
  const gap = 10
  let y = top
  const blocks = heights.map((height): Block => {
    const block = { y, height }
    y += height + gap
    return block
  })
  blocks.forEach((block, index) => (block.next = blocks[index + 1]))
  const body: Block = { y: top, height: y - top, first: blocks[0] }
  return { scroll: { y: top, height: 700, first: body } as Block, blocks }
}

const turn = (blocks: ReadonlyArray<Block>, heights: ReadonlyArray<number>) => {
  let y = blocks[0]!.y
  blocks.forEach((block, index) => {
    block.y = y
    block.height = heights[index]!
    y += block.height + 10
  })
}

describe('the reading place of a page that changes its width', () => {
  it('stays at the same share of the paragraph at the top', () => {
    const { scroll, blocks } = page([100, 200, 400])
    const place = readingPlaceAt(scroll, 110 + 50, measure)!
    turn(blocks, [50, 100, 200])
    assert.strictEqual(offsetOf(scroll, place, measure), 60 + 25)
  })

  it('stays above a paragraph when it was between two', () => {
    const { scroll, blocks } = page([100, 200])
    const place = readingPlaceAt(scroll, 104, measure)!
    turn(blocks, [50, 100])
    assert.strictEqual(offsetOf(scroll, place, measure), 54)
  })

  it('is none at the start of a page', () => {
    assert.isUndefined(readingPlaceAt(page([100]).scroll, 0, measure))
  })
})
