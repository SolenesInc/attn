import { describe, expect, it } from 'vitest'
import { Reel, stillOf } from './gif'

const browser: ReadonlyArray<readonly [delay: number, seconds: number]> = [
  [0, 0.1],
  [1, 0.1],
  [2, 0.02],
  [7, 0.07],
  [10, 0.1],
  [250, 2.5],
]

const draws = (seed: number) => {
  let state = seed >>> 0
  return (below: number) => {
    state = (state + 0x6d2b79f5) >>> 0
    let mixed = Math.imul(state ^ (state >>> 15), 1 | state)
    mixed ^= mixed + Math.imul(mixed ^ (mixed >>> 7), 61 | mixed)
    return (((mixed ^ (mixed >>> 14)) >>> 0) % below) | 0
  }
}

type Frame = {
  readonly left: number
  readonly top: number
  readonly width: number
  readonly height: number
  readonly delay: number
  readonly dispose: number
  readonly transparent: number
  readonly palette: Uint8Array | null
  readonly interlaced: boolean
  readonly pixels: Uint8Array
}

const interlaced = (height: number) =>
  [0, 4, 2, 1].flatMap((start, pass) => {
    const step = [8, 8, 4, 2][pass]!
    return Array.from({ length: Math.max(0, Math.ceil((height - start) / step)) }, (_, n) => start + n * step)
  })

/** Codes stay 5 bits wide: a clear every 12 literals keeps the table below 32 entries. */
const lzw = (indices: ReadonlyArray<number>) => {
  const codes = [16]
  indices.forEach((index, n) => {
    if (n > 0 && n % 12 === 0) codes.push(16)
    codes.push(index)
  })
  codes.push(17)
  const packed: Array<number> = []
  let datum = 0
  let bits = 0
  for (const code of codes) {
    datum |= code << bits
    bits += 5
    while (bits >= 8) {
      packed.push(datum & 0xff)
      datum >>= 8
      bits -= 8
    }
  }
  if (bits > 0) packed.push(datum & 0xff)
  const blocks = [4]
  for (let at = 0; at < packed.length; at += 255) {
    const block = packed.slice(at, at + 255)
    blocks.push(block.length, ...block)
  }
  return [...blocks, 0]
}

const word = (value: number) => [value & 0xff, value >> 8]

const encode = (width: number, height: number, global: Uint8Array, frames: ReadonlyArray<Frame>) => {
  const bytes = [
    ...new TextEncoder().encode('GIF89a'),
    ...word(width),
    ...word(height),
    0xf3,
    0,
    0,
    ...global,
  ]
  bytes.push(0x21, 0xff, 11, ...new TextEncoder().encode('NETSCAPE2.0'), 3, 1, 0, 0, 0)
  for (const frame of frames) {
    const transparent = frame.transparent >= 0
    bytes.push(0x21, 0xf9, 4, (frame.dispose << 2) | (transparent ? 1 : 0), ...word(frame.delay))
    bytes.push(transparent ? frame.transparent : 0, 0)
    bytes.push(0x2c, ...word(frame.left), ...word(frame.top), ...word(frame.width), ...word(frame.height))
    bytes.push((frame.palette ? 0x83 : 0) | (frame.interlaced ? 0x40 : 0), ...(frame.palette ?? []))
    const rows = frame.interlaced
      ? interlaced(frame.height)
      : Array.from({ length: frame.height }, (_, row) => row)
    bytes.push(
      ...lzw(rows.flatMap((row) => [...frame.pixels.subarray(row * frame.width, (row + 1) * frame.width)])),
    )
  }
  bytes.push(0x3b)
  return Uint8Array.from(bytes)
}

const composed = (width: number, height: number, global: Uint8Array, frames: ReadonlyArray<Frame>) => {
  const canvas = new Uint8ClampedArray(width * height * 4)
  let saved: Uint8ClampedArray | null = null
  return frames.map((frame, index) => {
    const before = frames[index - 1]
    if (before?.dispose === 2)
      for (let y = before.top; y < Math.min(before.top + before.height, height); y++)
        canvas.fill(
          0,
          (y * width + before.left) * 4,
          (y * width + Math.min(before.left + before.width, width)) * 4,
        )
    if (before?.dispose === 3 && saved) canvas.set(saved)
    if (frame.dispose === 3) saved = canvas.slice()
    const palette = frame.palette ?? global
    for (let y = 0; y < frame.height && frame.top + y < height; y++)
      for (let x = 0; x < frame.width && frame.left + x < width; x++) {
        const color = frame.pixels[y * frame.width + x]!
        if (color === frame.transparent) continue
        const at = ((frame.top + y) * width + frame.left + x) * 4
        canvas.set([...palette.subarray(color * 3, color * 3 + 3), 255], at)
      }
    return canvas.slice()
  })
}

const clip = (draw: (below: number) => number, width: number, height: number, count: number) => {
  const colors = () => Uint8Array.from({ length: 16 * 3 }, () => draw(256))
  const global = colors()
  const frames = Array.from({ length: count }, (_, index): Frame => {
    const w = index === 0 ? width : 1 + draw(width)
    const h = index === 0 ? height : 1 + draw(height)
    return {
      left: draw(width - w + 1),
      top: draw(height - h + 1),
      width: w,
      height: h,
      delay: browser[draw(browser.length)]![0],
      dispose: draw(4),
      transparent: draw(3) === 0 ? draw(16) : -1,
      palette: draw(4) === 0 ? colors() : null,
      interlaced: draw(4) === 0,
      pixels: Uint8Array.from({ length: w * h }, () => draw(16)),
    }
  })
  return {
    bytes: encode(width, height, global, frames),
    frames,
    expected: composed(width, height, global, frames),
  }
}

const firstDifference = (shown: Uint8ClampedArray, expected: Uint8ClampedArray) =>
  shown.length === expected.length ? shown.findIndex((byte, at) => byte !== expected[at]) : 0

describe('a GIF reel', () => {
  it('shows any frame, in any order, as a play from the start composes it, on the clock a browser plays it by', () => {
    for (let seed = 1; seed <= 60; seed++) {
      const draw = draws(seed)
      const width = 4 + draw(28)
      const height = 4 + draw(28)
      const count = 2 + draw(40)
      const { bytes, frames, expected } = clip(draw, width, height, count)
      const reel = Reel.open(bytes, width * height * 4 * (1 + draw(8)))!
      expect(reel.count, `seed ${seed}`).toBe(count)
      const seconds = frames.map((frame) => browser.find(([delay]) => delay === frame.delay)![1])
      expect(reel.duration).toBeCloseTo(
        seconds.reduce((sum, shows) => sum + shows, 0),
        9,
      )
      seconds.forEach((shows, frame) => {
        const middle = reel.starts(frame) + shows / 2
        expect(reel.frameAt(middle), `seed ${seed}`).toBe(frame)
        expect(reel.frameAt(reel.starts(frame)), `seed ${seed}: a frame begins where it starts`).toBe(frame)
        expect(reel.frameAt(reel.duration + middle), `seed ${seed}: the play loops`).toBe(frame)
      })
      for (let step = 0; step < 3 * count; step++) {
        const frame = draw(count)
        expect(
          firstDifference(reel.show(frame), expected[frame]!),
          `seed ${seed}, step ${step}: frame ${frame} of ${count}`,
        ).toBe(-1)
      }
    }
  })

  it('makes a still of the first frame alone, and leaves a still as it is', () => {
    for (let seed = 1; seed <= 20; seed++) {
      const draw = draws(seed)
      const { bytes, expected } = clip(draw, 4 + draw(28), 4 + draw(28), 2 + draw(10))
      const still = stillOf(bytes)
      const reel = Reel.open(still)!
      expect(reel.count, `seed ${seed}`).toBe(1)
      expect(firstDifference(reel.show(0), expected[0]!), `seed ${seed}`).toBe(-1)
      expect(stillOf(still)).toBe(still)
    }
    const png = Uint8Array.from([0x89, 0x50, 0x4e, 0x47])
    expect(stillOf(png)).toBe(png)
  })

  it('refuses a canvas larger than the reel may hold', () => {
    const { bytes } = clip(draws(3), 8, 8, 2)
    expect(Reel.open(bytes, 8 * 8 * 4 - 1)).toBeNull()
    expect(Reel.open(bytes, 8 * 8 * 4)).not.toBeNull()
  })
})
