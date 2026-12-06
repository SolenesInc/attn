import { describe, expect, it } from 'vitest'
import { applicationWheelInput, cursorRowInViewport } from './ghosttyScroll'

describe('applicationWheelInput', () => {
  it('uses SGR mouse wheel reports for a mouse-tracking program', () => {
    expect(applicationWheelInput(-2, 7, 9, true)).toBe('\x1b[<64;7;9M\x1b[<64;7;9M')
    expect(applicationWheelInput(1, 7, 9, true)).toBe('\x1b[<65;7;9M')
    expect(applicationWheelInput(1, 1, 1, true, false)).toBe('\x1b[Ma!!')
  })

  it('uses arrow input for alternate screens without mouse tracking and limits burst size', () => {
    expect(applicationWheelInput(-8, 1, 1, false)).toBe('\x1b[A'.repeat(5))
    expect(applicationWheelInput(2, 1, 1, false)).toBe('\x1b[B\x1b[B')
  })
})

describe('cursorRowInViewport', () => {
  it('moves the cursor with its live buffer line as the viewport scrolls upward', () => {
    expect(cursorRowInViewport(10, 0, 25)).toBe(10)
    expect(cursorRowInViewport(10, 3, 25)).toBe(13)
  })

  it('hides the cursor once its live buffer line is below the historical viewport', () => {
    expect(cursorRowInViewport(20, 5, 25)).toBeNull()
  })
})
