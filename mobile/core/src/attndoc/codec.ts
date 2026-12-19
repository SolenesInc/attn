export const ATTN_DOC_SCHEMA_VERSION = 1

export type JsonValue =
  null | boolean | number | string | ReadonlyArray<JsonValue> | { readonly [key: string]: JsonValue }

export type Mark = {
  readonly tag: string
  readonly args: ReadonlyArray<JsonValue>
}

export type Run = {
  readonly text: string
  readonly marks: ReadonlyArray<Mark>
}

export type Block = {
  readonly id: string
  readonly t: string
  readonly attrs?: Readonly<Record<string, JsonValue>>
  readonly c?: ReadonlyArray<Run>
  readonly kids?: ReadonlyArray<Block>
  readonly extra?: Readonly<Record<string, JsonValue>>
}

export type Page = {
  readonly width?: string
  readonly extra?: Readonly<Record<string, JsonValue>>
}

export type AttnDoc = {
  readonly v: number
  readonly page?: Page
  readonly blocks: ReadonlyArray<Block>
  readonly extra?: Readonly<Record<string, JsonValue>>
}

export type FallbackReason = 'conflict_markers' | 'invalid_json' | 'unsupported_version'

export type IdRepair = {
  readonly oldId: string
  readonly newId: string
}

export type ParseResult =
  | { readonly ok: true; readonly doc: AttnDoc; readonly repairedIds: ReadonlyArray<IdRepair> }
  | { readonly ok: false; readonly reason: FallbackReason; readonly detail: string }

const isRecord = (v: unknown): v is Record<string, JsonValue> =>
  typeof v === 'object' && v !== null && !Array.isArray(v)

const hasConflictMarkers = (raw: string): boolean => {
  let hasOpen = false
  let hasSep = false
  let hasClose = false
  for (const line of raw.split('\n')) {
    const trimmed = line.endsWith('\r') ? line.slice(0, -1) : line
    if (trimmed === '<<<<<<<' || trimmed.startsWith('<<<<<<< ')) hasOpen = true
    else if (trimmed === '=======') hasSep = true
    else if (trimmed === '>>>>>>>' || trimmed.startsWith('>>>>>>> ')) hasClose = true
  }
  return hasOpen && (hasSep || hasClose)
}

export const decodeMark = (item: unknown): Mark => {
  if (!Array.isArray(item) || item.length === 0 || typeof item[0] !== 'string' || item[0] === '') {
    throw new Error('mark must be [non-empty tag, ...args]')
  }
  return { tag: item[0], args: item.slice(1) as ReadonlyArray<JsonValue> }
}

const decodeMarks = (raw: unknown): ReadonlyArray<Mark> => {
  if (!Array.isArray(raw)) throw new Error('marks must be an array')
  return raw.map((item, i) => {
    try {
      return decodeMark(item)
    } catch {
      throw new Error(`mark ${i} must be [non-empty tag, ...args]`)
    }
  })
}

const decodeRuns = (raw: unknown): ReadonlyArray<Run> => {
  if (!Array.isArray(raw)) throw new Error('c must be an array')
  return raw.map((item, i) => {
    if (typeof item === 'string') return { text: item, marks: [] }
    if (Array.isArray(item) && item.length === 2 && typeof item[0] === 'string') {
      return { text: item[0], marks: decodeMarks(item[1]) }
    }
    throw new Error(`run ${i} must be string or [text, marks]`)
  })
}

export const decodeBlock = (raw: unknown): Block => {
  if (!isRecord(raw)) throw new Error('block must be an object')
  const idRaw = raw['id']
  const id = idRaw === undefined || idRaw === null ? '' : idRaw
  if (typeof id !== 'string') throw new Error('block id must be a string')
  const t = raw['t']
  if (typeof t !== 'string' || t === '') throw new Error('block type "t" must be a non-empty string')

  let attrs: Record<string, JsonValue> | undefined
  if (raw['attrs'] !== undefined && raw['attrs'] !== null) {
    if (!isRecord(raw['attrs'])) throw new Error('block attrs must be an object')
    if (Object.keys(raw['attrs']).length > 0) attrs = { ...raw['attrs'] }
  }

  let c: ReadonlyArray<Run> | undefined
  if (raw['c'] !== undefined && raw['c'] !== null) {
    const runs = decodeRuns(raw['c'])
    if (runs.length > 0) c = runs
  }

  let kids: ReadonlyArray<Block> | undefined
  if (raw['kids'] !== undefined && raw['kids'] !== null) {
    if (!Array.isArray(raw['kids'])) throw new Error('block kids must be an array')
    if (raw['kids'].length > 0) kids = raw['kids'].map(decodeBlock)
  }

  const extra: Record<string, JsonValue> = {}
  for (const [k, v] of Object.entries(raw)) {
    if (k === 'id' || k === 't' || k === 'attrs' || k === 'c' || k === 'kids') continue
    extra[k] = v
  }

  return {
    id,
    t,
    ...(attrs !== undefined ? { attrs } : {}),
    ...(c !== undefined ? { c } : {}),
    ...(kids !== undefined ? { kids } : {}),
    ...(Object.keys(extra).length > 0 ? { extra } : {}),
  }
}

const repairBlockIds = (
  blocks: ReadonlyArray<Block>,
  seen: Set<string>,
  repairs: Array<IdRepair>,
): ReadonlyArray<Block> =>
  blocks.map((blk) => {
    let id = blk.id
    if (id === '' || seen.has(id)) {
      let next: string
      if (id === '') {
        let n = 1
        while (seen.has(`b_missing_${n}`)) n++
        next = `b_missing_${n}`
      } else {
        let n = 2
        while (seen.has(`${id}_dup${n}`)) n++
        next = `${id}_dup${n}`
      }
      repairs.push({ oldId: id, newId: next })
      id = next
    }
    seen.add(id)
    const kids = blk.kids ? repairBlockIds(blk.kids, seen, repairs) : undefined
    return {
      ...blk,
      id,
      ...(kids !== undefined ? { kids } : {}),
    }
  })

export const parseAttnDocTolerant = (raw: string): ParseResult => {
  if (hasConflictMarkers(raw)) {
    return { ok: false, reason: 'conflict_markers', detail: 'file contains git merge conflict markers' }
  }
  let parsed: unknown
  try {
    parsed = JSON.parse(raw)
  } catch (error) {
    return {
      ok: false,
      reason: 'invalid_json',
      detail: error instanceof Error ? error.message : String(error),
    }
  }
  if (!isRecord(parsed)) {
    return { ok: false, reason: 'invalid_json', detail: 'expected a JSON object' }
  }
  const v = parsed['v']
  if (v === undefined) {
    return { ok: false, reason: 'unsupported_version', detail: 'missing schema version field "v"' }
  }
  if (typeof v !== 'number' || !Number.isInteger(v)) {
    return { ok: false, reason: 'invalid_json', detail: 'schema version "v" must be an integer' }
  }
  if (v !== ATTN_DOC_SCHEMA_VERSION) {
    return {
      ok: false,
      reason: 'unsupported_version',
      detail: `unsupported schema version ${v} (want ${ATTN_DOC_SCHEMA_VERSION})`,
    }
  }
  const rawBlocks = parsed['blocks']
  if (!Array.isArray(rawBlocks)) {
    return { ok: false, reason: 'invalid_json', detail: 'missing "blocks" array' }
  }

  let page: Page | undefined
  if (parsed['page'] !== undefined && parsed['page'] !== null) {
    if (!isRecord(parsed['page'])) {
      return { ok: false, reason: 'invalid_json', detail: 'invalid "page" object' }
    }
    let width: string | undefined
    const pageExtra: Record<string, JsonValue> = {}
    for (const [k, val] of Object.entries(parsed['page'])) {
      if (k === 'width' && val !== null) {
        if (typeof val !== 'string') {
          return { ok: false, reason: 'invalid_json', detail: 'page.width must be a string' }
        }
        width = val
      } else {
        pageExtra[k] = val
      }
    }
    if (width !== undefined || Object.keys(pageExtra).length > 0) {
      page = {
        ...(width !== undefined ? { width } : {}),
        ...(Object.keys(pageExtra).length > 0 ? { extra: pageExtra } : {}),
      }
    }
  }

  const extra: Record<string, JsonValue> = {}
  for (const [k, val] of Object.entries(parsed)) {
    if (k === 'v' || k === 'page' || k === 'blocks') continue
    extra[k] = val
  }

  let blocks: ReadonlyArray<Block>
  try {
    blocks = rawBlocks.map(decodeBlock)
  } catch (error) {
    return {
      ok: false,
      reason: 'invalid_json',
      detail: error instanceof Error ? error.message : String(error),
    }
  }

  const repairs: Array<IdRepair> = []
  const repairedBlocks = repairBlockIds(blocks, new Set<string>(), repairs)
  return {
    ok: true,
    doc: {
      v,
      ...(page !== undefined ? { page } : {}),
      blocks: repairedBlocks,
      ...(Object.keys(extra).length > 0 ? { extra } : {}),
    },
    repairedIds: repairs,
  }
}

export const parseAttnDocStrict = (raw: string): AttnDoc => {
  const result = parseAttnDocTolerant(raw)
  if (!result.ok) throw new Error(`attndoc: ${result.reason}: ${result.detail}`)
  if (result.repairedIds.length > 0) {
    const first = result.repairedIds[0]!
    throw new Error(
      first.oldId === '' ? 'attndoc: block has empty id' : `attndoc: duplicate block id "${first.oldId}"`,
    )
  }
  return result.doc
}

const canonicalValue = (value: JsonValue): string => {
  if (value === null || typeof value !== 'object') return JSON.stringify(value)
  if (Array.isArray(value)) return `[${value.map(canonicalValue).join(',')}]`
  if (!isRecord(value)) return JSON.stringify(value)
  const keys = Object.keys(value).toSorted()
  return `{${keys.map((k) => `${JSON.stringify(k)}:${canonicalValue(value[k]!)}`).join(',')}}`
}

const canonicalRun = (run: Run): string => {
  if (run.marks.length === 0) return JSON.stringify(run.text)
  const marks = run.marks
    .map((m) => `[${[JSON.stringify(m.tag), ...m.args.map(canonicalValue)].join(',')}]`)
    .join(',')
  return `[${JSON.stringify(run.text)},[${marks}]]`
}

const canonicalBlock = (blk: Block, depth: number): string => {
  const indent = '  '.repeat(depth)
  let out = `${indent}{"id":${JSON.stringify(blk.id)},"t":${JSON.stringify(blk.t)}`
  if (blk.attrs && Object.keys(blk.attrs).length > 0) {
    out += `,"attrs":${canonicalValue(blk.attrs)}`
  }
  if (blk.c && blk.c.length > 0) {
    out += `,"c":[${blk.c.map(canonicalRun).join(',')}]`
  }
  if (blk.extra) {
    for (const k of Object.keys(blk.extra).toSorted()) {
      out += `,${JSON.stringify(k)}:${canonicalValue(blk.extra[k]!)}`
    }
  }
  if (blk.kids && blk.kids.length > 0) {
    const kids = blk.kids.map((kid) => canonicalBlock(kid, depth + 1)).join(',\n')
    return `${out},"kids":[\n${kids}\n${indent}]}`
  }
  return `${out}}`
}

export const marshalAttnDocCanonical = (doc: AttnDoc): string => {
  let out = `{"v":${doc.v}`
  if (doc.page) {
    const fields: Record<string, JsonValue> = {
      ...doc.page.extra,
      ...(doc.page.width !== undefined ? { width: doc.page.width } : {}),
    }
    if (Object.keys(fields).length > 0) out += `,"page":${canonicalValue(fields)}`
  }
  if (doc.extra) {
    for (const k of Object.keys(doc.extra).toSorted()) {
      out += `,${JSON.stringify(k)}:${canonicalValue(doc.extra[k]!)}`
    }
  }
  if (doc.blocks.length === 0) return `${out},"blocks":[]}\n`
  const blocks = doc.blocks.map((blk) => canonicalBlock(blk, 1)).join(',\n')
  return `${out},"blocks":[\n${blocks}\n]}\n`
}

export const plainTextOfRuns = (runs: ReadonlyArray<Run> | undefined): string =>
  runs ? runs.map((run) => run.text).join('') : ''

const collectMermaid = (blocks: ReadonlyArray<Block>, out: Array<string>) => {
  for (const blk of blocks) {
    if (blk.t === 'mermaid') {
      const code = plainTextOfRuns(blk.c)
      if (code.trim() !== '') out.push(code)
    }
    if (blk.kids) collectMermaid(blk.kids, out)
  }
}

export const mermaidCodesOfDoc = (doc: AttnDoc): ReadonlyArray<string> => {
  const out: Array<string> = []
  collectMermaid(doc.blocks, out)
  return out
}
