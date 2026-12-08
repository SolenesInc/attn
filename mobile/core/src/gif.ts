// The kept canvases of one reel, as reel.rs holds them in the app: a 1208x720 GIF of 809 frames, kept every 50 frames, held 59 MB and stepped back in 5.5 ms (median) in the phone's web view (seed s-7qqgjf, phone-measurements.md).
export const HELD = 48 << 20

export type GifFrame = {
  readonly left: number
  readonly top: number
  readonly width: number
  readonly height: number
  readonly interlaced: boolean
  readonly palette: Uint8Array
  readonly dispose: number
  readonly transparent: number
  readonly delay: number
  readonly control: number
  readonly image: number
  readonly data: number
  readonly end: number
}

export type Gif = {
  readonly width: number
  readonly height: number
  readonly header: number
  readonly frames: ReadonlyArray<GifFrame>
}

const paletteSize = (flags: number) => (flags & 0x80 ? 3 << ((flags & 7) + 1) : 0)

export const readGif = (bytes: Uint8Array): Gif | null => {
  if (bytes.length < 13 || bytes[0] !== 0x47 || bytes[1] !== 0x49 || bytes[2] !== 0x46 || bytes[3] !== 0x38)
    return null
  const word = (at: number) => bytes[at]! | (bytes[at + 1]! << 8)
  const header = 13 + paletteSize(bytes[10]!)
  const global = bytes.subarray(13, header)
  const frames: Array<GifFrame> = []
  let at = header
  let control = { dispose: 0, transparent: -1, delay: 0, at: -1 }
  const skipBlocks = () => {
    while (at < bytes.length && bytes[at] !== 0) at += bytes[at]! + 1
    at += 1
  }
  while (at < bytes.length) {
    const start = at
    const kind = bytes[at++]
    if (kind === 0x21) {
      const label = bytes[at++]
      if (label === 0xf9 && at + 5 < bytes.length) {
        const flags = bytes[at + 1]!
        control = {
          dispose: (flags >> 2) & 7,
          transparent: flags & 1 ? bytes[at + 4]! : -1,
          delay: word(at + 2),
          at: start,
        }
      }
      skipBlocks()
    } else if (kind === 0x2c) {
      if (at + 9 > bytes.length) break
      const flags = bytes[at + 8]!
      const local = paletteSize(flags)
      const data = at + 9 + local
      const left = word(at)
      const top = word(at + 2)
      const width = word(at + 4)
      const height = word(at + 6)
      at = data + 1
      skipBlocks()
      if (at > bytes.length) break
      frames.push({
        left,
        top,
        width,
        height,
        interlaced: (flags & 0x40) !== 0,
        palette: local ? bytes.subarray(data - local, data) : global,
        dispose: control.dispose,
        transparent: control.transparent,
        delay: control.delay,
        control: control.at,
        image: start,
        data,
        end: at,
      })
      control = { dispose: 0, transparent: -1, delay: 0, at: -1 }
    } else break
  }
  return frames.length === 0 ? null : { width: word(6), height: word(8), header, frames }
}
export const stillOf = (bytes: Uint8Array): Uint8Array => {
  const gif = readGif(bytes)
  const first = gif?.frames[0]
  if (!gif || !first || gif.frames.length < 2) return bytes
  const control = first.control >= 0 ? bytes.subarray(first.control, first.control + 8) : new Uint8Array()
  const image = bytes.subarray(first.image, first.end)
  const still = new Uint8Array(gif.header + control.length + image.length + 1)
  still.set(bytes.subarray(0, gif.header))
  still.set(control, gif.header)
  still.set(image, gif.header + control.length)
  still[still.length - 1] = 0x3b
  return still
}
const seconds = (delay: number) => (delay <= 1 ? 0.1 : delay / 100)

const prefix = new Uint16Array(4096)
const suffix = new Uint8Array(4096)
const stack = new Uint8Array(4097)

const decodeLzw = (bytes: Uint8Array, start: number, out: Uint8Array): number => {
  const least = bytes[start]!
  const clear = 1 << least
  const end = clear + 1
  let size = least + 1
  let mask = (1 << size) - 1
  let next = clear + 2
  let old = -1
  let first = 0
  for (let code = 0; code < clear; code++) suffix[code] = code
  let at = start + 1
  let blockEnd = at
  let bits = 0
  let datum = 0
  let written = 0
  let stacked = 0
  while (written < out.length) {
    if (stacked > 0) {
      out[written++] = stack[--stacked]!
      continue
    }
    if (bits < size) {
      if (at >= blockEnd) {
        const length = bytes[at] ?? 0
        if (length === 0) break
        at += 1
        blockEnd = at + length
      }
      if (at >= bytes.length) break
      datum |= bytes[at++]! << bits
      bits += 8
      continue
    }
    let code = datum & mask
    datum >>= size
    bits -= size
    if (code === clear) {
      size = least + 1
      mask = (1 << size) - 1
      next = clear + 2
      old = -1
      continue
    }
    if (code === end || code > next) break
    if (old === -1) {
      stack[stacked++] = suffix[code]!
      old = code
      first = code
      continue
    }
    const read = code
    if (code === next) {
      stack[stacked++] = first
      code = old
    }
    while (code > clear) {
      stack[stacked++] = suffix[code]!
      code = prefix[code]!
    }
    first = suffix[code]!
    stack[stacked++] = first
    if (next < 4096) {
      prefix[next] = old
      suffix[next] = first
      next += 1
      if ((next & mask) === 0 && next < 4096) {
        size += 1
        mask = (1 << size) - 1
      }
    }
    old = read
  }
  return written
}

const interlacedRows = (height: number) => {
  const rows: Array<number> = []
  for (const [start, step] of [
    [0, 8],
    [4, 8],
    [2, 4],
    [1, 2],
  ] as const)
    for (let row = start; row < height; row += step) rows.push(row)
  return rows
}

type Leaving = { readonly frame: GifFrame; readonly before: Uint32Array | null }
type Kept = { readonly canvas: Uint32Array; readonly leaving: Leaving | null }

export class Reel {
  readonly width: number
  readonly height: number
  readonly canvas: Uint8ClampedArray<ArrayBuffer>
  private readonly pixels: Uint32Array
  private readonly bytes: Uint8Array
  private readonly frames: ReadonlyArray<GifFrame>
  private readonly ends: ReadonlyArray<number>
  private readonly stride: number
  private readonly kept: Array<Kept | undefined>
  private readonly colors = new Uint32Array(256)
  private indexed = new Uint8Array(0)
  private shown = -1
  private leaving: Leaving | null = null
  static open(bytes: Uint8Array, held = HELD): Reel | null {
    const gif = readGif(bytes)
    return gif && gif.width * gif.height * 4 <= held ? new Reel(bytes, gif, held) : null
  }

  private constructor(bytes: Uint8Array, gif: Gif, held: number) {
    this.bytes = bytes
    this.width = gif.width
    this.height = gif.height
    this.frames = gif.frames
    let elapsed = 0
    this.ends = gif.frames.map((frame) => (elapsed += seconds(frame.delay)))
    this.canvas = new Uint8ClampedArray(gif.width * gif.height * 4)
    this.pixels = new Uint32Array(this.canvas.buffer)
    this.stride = Math.max(1, Math.ceil((this.canvas.length * gif.frames.length) / held))
    this.kept = Array.from({ length: Math.ceil(gif.frames.length / this.stride) })
  }

  get count(): number {
    return this.frames.length
  }

  get duration(): number {
    return this.ends[this.ends.length - 1]!
  }
  frameAt(time: number): number {
    const turned = time % this.duration
    const within = turned < 0 ? turned + this.duration : turned
    let low = 0
    let high = this.ends.length
    while (low < high) {
      const middle = (low + high) >> 1
      if (this.ends[middle]! <= within) low = middle + 1
      else high = middle
    }
    return Math.min(low, this.frames.length - 1)
  }
  starts(frame: number): number {
    return frame === 0 ? 0 : this.ends[frame - 1]!
  }
  show(frame: number): Uint8ClampedArray<ArrayBuffer> {
    const wanted = Math.min(Math.max(0, frame), this.frames.length - 1)
    let slot = Math.floor(wanted / this.stride)
    while (slot >= 0 && this.kept[slot] === undefined) slot -= 1
    const nearest = slot * this.stride
    if (this.shown < 0 || this.shown > wanted || (slot >= 0 && this.shown < nearest)) this.restart(slot)
    while (this.shown < wanted) this.advance()
    return this.canvas
  }

  private restart(slot: number) {
    const kept = this.kept[slot]
    if (kept === undefined) {
      this.pixels.fill(0)
      this.leaving = null
      this.shown = -1
      return
    }
    this.pixels.set(kept.canvas)
    this.leaving = kept.leaving
    this.shown = slot * this.stride
  }

  private advance() {
    const leaving = this.leaving
    if (leaving?.frame.dispose === 2) this.clear(leaving.frame)
    else if (leaving?.frame.dispose === 3 && leaving.before) this.pixels.set(leaving.before)
    const index = this.shown + 1
    const frame = this.frames[index]!
    const before = frame.dispose === 3 ? this.pixels.slice() : null
    this.draw(frame)
    this.leaving = { frame, before }
    this.shown = index
    const slot = index / this.stride
    if (Number.isInteger(slot) && this.kept[slot] === undefined)
      this.kept[slot] = { canvas: this.pixels.slice(), leaving: this.leaving }
  }

  private clear(frame: GifFrame) {
    const right = Math.min(frame.left + frame.width, this.width)
    const bottom = Math.min(frame.top + frame.height, this.height)
    for (let row = frame.top; row < bottom; row++)
      this.pixels.fill(0, row * this.width + frame.left, row * this.width + right)
  }

  private draw(frame: GifFrame) {
    const area = frame.width * frame.height
    if (this.indexed.length < area) this.indexed = new Uint8Array(area)
    const indexed = this.indexed
    const decoded = decodeLzw(this.bytes, frame.data, indexed.subarray(0, area))
    const { pixels, colors, width, height } = this
    const palette = frame.palette
    const known = Math.floor(palette.length / 3)
    for (let color = 0; color < known; color++)
      colors[color] =
        0xff000000 | (palette[color * 3 + 2]! << 16) | (palette[color * 3 + 1]! << 8) | palette[color * 3]!
    const rows = frame.interlaced ? interlacedRows(frame.height) : null
    const columns = Math.min(frame.width, width - frame.left)
    const transparent = frame.transparent
    for (let row = 0; row < frame.height; row++) {
      const y = frame.top + (rows ? rows[row]! : row)
      if (y >= height) continue
      const from = row * frame.width
      const to = y * width + frame.left
      const last = Math.min(columns, decoded - from)
      for (let column = 0; column < last; column++) {
        const color = indexed[from + column]!
        if (color !== transparent && color < known) pixels[to + column] = colors[color]!
      }
    }
  }
}
