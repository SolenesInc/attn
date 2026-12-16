// @vitest-environment happy-dom
import { describe, expect, it, vi } from 'vitest'
import { CellFlags } from 'attn-phone-core/terminal/ghostty/index'
import { TERMINAL_FLOATS_PER_QUAD } from './terminalVertexBuffer'
import {
  INITIAL_ATLAS_SIZE,
  MAX_ATLAS_SIZE,
  WebGlTerminalRenderer,
  type PaneSurface,
  type SurfaceEvent,
} from './GhosttyWebGlRenderer'

interface FillTextCall {
  text: string
  x: number
  y: number
  font: string
}

function makeRecordingContext() {
  return {
    font: '10px sans-serif',
    fillStyle: '#000000',
    textBaseline: 'alphabetic',
    fillTextCalls: [] as FillTextCall[],
    nextPixel: null as null | { r: number; g: number; b: number; a: number },
    measureText(text: string) {
      const sizeMatch = /^(\d+(?:\.\d+)?)px/.exec(this.font)
      const size = sizeMatch ? Number.parseFloat(sizeMatch[1]) : 14
      return { width: text.length * 8 * (size / 14) }
    },
    clearRect() {},
    fillRect() {},
    fillText(text: string, x: number, y: number) {
      this.fillTextCalls.push({ text, x, y, font: this.font })
    },
    getImageData(_x: number, _y: number, w: number, h: number) {
      const data = new Uint8ClampedArray(Math.max(1, w * h * 4))
      const px = this.nextPixel
      if (px) {
        for (let i = 0; i < data.length; i += 4) {
          data[i] = px.r
          data[i + 1] = px.g
          data[i + 2] = px.b
          data[i + 3] = px.a
        }
      }
      return { data, width: w, height: h }
    },
  }
}

type RecordingContext = ReturnType<typeof makeRecordingContext>

interface RecordedDraw {
  kind: 'atlas' | 'image'
  floats: number
  vertices: number
  firstFloat: number | null
}

function makeGlRecorder() {
  const textures: object[] = []
  const calls: Array<
    | { op: 'bufferData'; floats: number; firstFloat: number | null }
    | { op: 'drawArrays'; vertices: number }
    | { op: 'bindTexture'; atlas: boolean }
  > = []
  return {
    textures,
    calls,
    reset() {
      calls.length = 0
    },
    draws(): RecordedDraw[] {
      const draws: RecordedDraw[] = []
      let atlasBound = true
      let pending: { floats: number; firstFloat: number | null } = { floats: 0, firstFloat: null }
      for (const call of calls) {
        if (call.op === 'bindTexture') atlasBound = call.atlas
        else if (call.op === 'bufferData') pending = { floats: call.floats, firstFloat: call.firstFloat }
        else {
          draws.push({
            kind: atlasBound ? 'atlas' : 'image',
            floats: pending.floats,
            vertices: call.vertices,
            firstFloat: pending.firstFloat,
          })
        }
      }
      return draws
    },
  }
}

type GlRecorder = ReturnType<typeof makeGlRecorder>

function makeFakeGl(recorder?: GlRecorder) {
  const truthy = new Set(['getShaderParameter', 'getProgramParameter'])
  const handles = new Set(['createShader', 'createProgram', 'createBuffer', 'getUniformLocation'])
  return new Proxy(
    {},
    {
      get(_target, prop: string) {
        if (prop === 'createTexture') {
          return () => {
            const texture = {}
            recorder?.textures.push(texture)
            return texture
          }
        }
        if (recorder && prop === 'bufferData') {
          return (_target2: unknown, data: Float32Array) => {
            recorder.calls.push({
              op: 'bufferData',
              floats: data.length,
              firstFloat: data.length > 0 ? data[0] : null,
            })
          }
        }
        if (recorder && prop === 'drawArrays') {
          return (_mode: unknown, _first: number, count: number) => {
            recorder.calls.push({ op: 'drawArrays', vertices: count })
          }
        }
        if (recorder && prop === 'bindTexture') {
          return (_target2: unknown, texture: object) => {
            recorder.calls.push({ op: 'bindTexture', atlas: texture === recorder.textures[0] })
          }
        }
        if (truthy.has(prop)) return () => true
        if (handles.has(prop)) return () => ({})
        if (prop === 'getAttribLocation') return () => 0
        return () => undefined
      },
    },
  )
}

function makeFakeCanvas(canvas: HTMLCanvasElement, recorder?: GlRecorder) {
  let ctx2d: RecordingContext | null = null
  const properties = {
    _w: 0,
    _h: 0,
    get width() {
      return this._w
    },
    set width(v: number) {
      this._w = v
      if (ctx2d) ctx2d.font = '10px sans-serif'
    },
    get height() {
      return this._h
    },
    set height(v: number) {
      this._h = v
      if (ctx2d) ctx2d.font = '10px sans-serif'
    },
    getContext(type: string) {
      if (type === '2d') {
        ctx2d = ctx2d ?? makeRecordingContext()
        return ctx2d
      }
      if (type === 'webgl2') {
        return makeFakeGl(recorder)
      }
      return null
    },
    get recordingContext() {
      return ctx2d
    },
  }
  return Object.defineProperties(canvas, Object.getOwnPropertyDescriptors(properties)) as HTMLCanvasElement &
    typeof properties
}

function makeRenderer(
  fontSize = 14,
  fontFamily = 'monospace',
  recorder?: GlRecorder,
  onSurfaceEvent?: (event: SurfaceEvent, surface: PaneSurface) => void,
) {
  const created: ReturnType<typeof makeFakeCanvas>[] = []
  const realCreate = document.createElement.bind(document)
  const spy = vi.spyOn(document, 'createElement').mockImplementation((tag: string) => {
    if (tag === 'canvas') {
      const canvas = makeFakeCanvas(realCreate('canvas'))
      created.push(canvas)
      return canvas
    }
    return realCreate(tag)
  })

  let renderer: WebGlTerminalRenderer
  const mainCanvas = makeFakeCanvas(realCreate('canvas'), recorder)
  try {
    renderer = new WebGlTerminalRenderer(
      mainCanvas,
      fontSize,
      fontFamily,
      {
        background: '#000000',
        foreground: '#ffffff',
        cursor: '#ffffff',
      },
      onSurfaceEvent,
    )
  } finally {
    spy.mockRestore()
  }

  const atlasContext = created[1].recordingContext as RecordingContext
  return { renderer: renderer as any, atlasContext, canvas: mainCanvas }
}

const QUAD_BYTES = TERMINAL_FLOATS_PER_QUAD * Float32Array.BYTES_PER_ELEMENT
const ROW_FG_BYTES = 50 * 50 * QUAD_BYTES
const ROW_BG_MIN_BYTES = 50 * QUAD_BYTES

function makeControllableTerminal(cols: number, rows: number) {
  const cells = Array.from({ length: cols * rows }, () => ({
    codepoint: 65,
    grapheme_len: 0,
    width: 1,
    flags: 0,
    fg_r: 255,
    fg_g: 255,
    fg_b: 255,
    bg_r: 0,
    bg_g: 0,
    bg_b: 0,
  }))
  const state = {
    dirty: 2,
    rows: new Set(Array.from({ length: rows }, (_, row) => row)),
    cursor: { x: 0, y: 0, visible: false },
  }
  const markClean = vi.fn()
  const terminal = {
    cols,
    rows,
    update: () => state.dirty,
    isRowDirty: (row: number) => state.rows.has(row),
    markClean,
    getCursor: () => state.cursor,
    getViewport: () => cells,
    getScrollbackLength: () => 0,
    getGraphemeString: () => '',
    getScrollbackGraphemeString: () => '',
  }
  return { terminal, cells, state, markClean }
}

describe('WebGlTerminalRenderer dirty rows', () => {
  it('rebuilds only a dirty row and its neighbors while submitting a complete cached frame', () => {
    const { renderer } = makeRenderer()
    const { terminal, cells, state, markClean } = makeControllableTerminal(50, 50)
    renderer.resize(50, 50)

    const initial = renderer.render(terminal)
    expect(initial).toMatchObject({
      fullPaint: true,
      paintedRows: 50,
      submittedQuads: 2500,
      retainedRowVertexBytes: ROW_FG_BYTES + ROW_BG_MIN_BYTES,
      modelPrintable: 2500,
      quads: 2500,
    })

    for (let col = 0; col < 50; col += 1) cells[25 * 50 + col].codepoint = 0
    state.dirty = 1
    state.rows = new Set([25])
    const partial = renderer.render(terminal)

    expect(partial).toMatchObject({
      fullPaint: false,
      paintedRows: 3,
      paintedCells: 150,
      submittedQuads: 2450,
      retainedRowVertexBytes: ROW_FG_BYTES + ROW_BG_MIN_BYTES,
      modelPrintable: 2450,
      quads: 2450,
    })
    expect(markClean).toHaveBeenCalledTimes(2)
  })

  it('repaints both cursor rows when a partial frame names no dirty rows', () => {
    const { renderer } = makeRenderer()
    const { terminal, state } = makeControllableTerminal(50, 50)
    renderer.resize(50, 50)
    state.cursor = { x: 0, y: 10, visible: true }
    renderer.render(terminal)

    state.dirty = 1
    state.rows = new Set()
    state.cursor = { x: 0, y: 30, visible: true }

    expect(renderer.render(terminal)).toMatchObject({ fullPaint: false, paintedRows: 6 })
  })

  it('repaints the row a hidden cursor was drawn on', () => {
    const { renderer } = makeRenderer()
    const { terminal, state } = makeControllableTerminal(50, 50)
    renderer.resize(50, 50)
    state.cursor = { x: 0, y: 10, visible: true }
    renderer.render(terminal)

    state.dirty = 1
    state.rows = new Set([40])
    state.cursor = { x: 0, y: 10, visible: false }

    expect(renderer.render(terminal)).toMatchObject({ fullPaint: false, paintedRows: 6 })
  })

  it('paints a bare same-row cursor move that the model reports as not dirty', () => {
    const { renderer } = makeRenderer()
    const { terminal, state } = makeControllableTerminal(50, 50)
    renderer.resize(50, 50)
    state.cursor = { x: 0, y: 10, visible: true }
    renderer.render(terminal)

    state.dirty = 0
    state.rows = new Set()
    state.cursor = { x: 7, y: 10, visible: true }

    expect(renderer.render(terminal)).toMatchObject({ fullPaint: false, paintedRows: 3 })
  })

  it('still returns null when nothing changed and the cursor stayed put', () => {
    const { renderer } = makeRenderer()
    const { terminal, state } = makeControllableTerminal(50, 50)
    renderer.resize(50, 50)
    state.cursor = { x: 4, y: 10, visible: true }
    renderer.render(terminal)

    state.dirty = 0
    state.rows = new Set()

    expect(renderer.render(terminal)).toBeNull()
  })

  it('does not paint at all when a hidden cursor moves with nothing else dirty', () => {
    const { renderer } = makeRenderer()
    const { terminal, state } = makeControllableTerminal(50, 50)
    renderer.resize(50, 50)
    state.cursor = { x: 4, y: 10, visible: false }
    renderer.render(terminal)

    state.dirty = 0
    state.rows = new Set()
    state.cursor = { x: 31, y: 10, visible: false }

    expect(renderer.render(terminal)).toBeNull()
  })

  it('releases a row cache that grows beyond the two MiB guardrail', () => {
    const { renderer } = makeRenderer()
    const { terminal, cells, state } = makeControllableTerminal(100, 30)
    for (const cell of cells) {
      cell.bg_r = 64
      cell.flags = CellFlags.UNDERLINE | CellFlags.STRIKETHROUGH
    }
    renderer.resize(100, 30)

    const built = renderer.render(terminal)
    expect(built).toMatchObject({
      fullPaint: true,
      retainedRowVertexBytes: 0,
      modelPrintable: 3000,
    })

    state.dirty = 1
    state.rows = new Set([15])
    const afterRelease = renderer.render(terminal)
    expect(afterRelease).toMatchObject({
      fullPaint: true,
      paintedRows: 30,
      retainedRowVertexBytes: 0,
    })
    expect(afterRelease!.retainedRowVertexBytes).toBe(0)
    expect(afterRelease!.retainedStagingBytes).toBeGreaterThan(0)
  })

  it('repaints a clean terminal after restoring a released drawing buffer', () => {
    const { renderer } = makeRenderer()
    const { terminal, state } = makeControllableTerminal(80, 24)
    renderer.resize(80, 24)
    expect(renderer.render(terminal, true)).not.toBeNull()

    renderer.releaseDrawingBuffer()
    expect(renderer.surface().bufferReleased).toBe(true)

    state.dirty = 0
    state.rows = new Set()
    const painted = renderer.render(terminal)
    expect(renderer.surface().bufferReleased).toBe(false)
    expect(painted).toMatchObject({ fullPaint: true, paintedRows: 24 })
  })

  it('flags chromatic rasters as color glyphs and neutral ones as tinted', () => {
    const { renderer, atlasContext } = makeRenderer()

    expect(renderer.getGlyph('A', 0).colored).toBe(false)

    atlasContext.nextPixel = { r: 240, g: 40, b: 30, a: 255 }
    expect(renderer.getGlyph('🔥', 0).colored).toBe(true)

    atlasContext.nextPixel = { r: 255, g: 255, b: 255, a: 255 }
    expect(renderer.getGlyph('B', 0).colored).toBe(false)
  })
})

describe('WebGlTerminalRenderer glyph atlas grow path', () => {
  it('keeps the intended font on the glyph that triggers a grow and an at-cap reset', () => {
    const { renderer, atlasContext } = makeRenderer(14, 'monospace')
    const intendedFont = `${14 * renderer.dpr}px monospace`

    renderer.getGlyph('A', 0)
    const normalDraw = atlasContext.fillTextCalls[atlasContext.fillTextCalls.length - 1]
    expect(normalDraw?.text).toBe('A')
    expect(normalDraw?.font).toBe(intendedFont)

    expect(renderer.atlasSize).toBe(INITIAL_ATLAS_SIZE)
    renderer.atlasY = INITIAL_ATLAS_SIZE
    atlasContext.fillTextCalls.length = 0

    renderer.getGlyph('B', 0)

    expect(renderer.atlasSize).toBe(MAX_ATLAS_SIZE)
    const growDraw = atlasContext.fillTextCalls[atlasContext.fillTextCalls.length - 1]
    expect(growDraw?.text).toBe('B')
    expect(growDraw?.font).toBe(intendedFont)
    expect(growDraw?.font).not.toBe('10px sans-serif')

    renderer.atlasY = MAX_ATLAS_SIZE
    atlasContext.fillTextCalls.length = 0
    renderer.getGlyph('C', 0)
    expect(renderer.atlasSize).toBe(MAX_ATLAS_SIZE)
    const resetDraw = atlasContext.fillTextCalls[atlasContext.fillTextCalls.length - 1]
    expect(resetDraw?.text).toBe('C')
    expect(resetDraw?.font).toBe(intendedFont)
  })
})
