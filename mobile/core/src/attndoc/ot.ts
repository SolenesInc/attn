import {
  ATTN_DOC_SCHEMA_VERSION,
  type AttnDoc,
  type Block,
  decodeBlock,
  decodeMark,
  type JsonValue,
  type Mark,
  type Run,
} from './codec'
import { utf16ToUtf8Offset, utf8ToUtf16Offset } from './offsets'

export type BlockOp =
  | { readonly op: 'insert'; readonly parent_id: string; readonly index: number; readonly block: Block }
  | {
      readonly op: 'delete'
      readonly block_id: string
      readonly parent_id?: string
      readonly index?: number
      readonly deleted_ids?: ReadonlyArray<string>
    }
  | {
      readonly op: 'move'
      readonly block_id: string
      readonly parent_id: string
      readonly index: number
      readonly from_parent_id?: string
      readonly from_index?: number
    }
  | { readonly op: 'set_attr'; readonly block_id: string; readonly key: string; readonly value?: JsonValue }
  | {
      readonly op: 'replace'
      readonly block_id: string
      readonly block: Block
      readonly deleted_ids?: ReadonlyArray<string>
      readonly old_text?: string
    }
  | {
      readonly op: 'splice'
      readonly block_id: string
      readonly at: number
      readonly del: number
      readonly ins: string
    }
  | {
      readonly op: 'format'
      readonly block_id: string
      readonly start: number
      readonly end: number
      readonly mark: Mark
      readonly mode: 'add' | 'remove'
    }
  | {
      readonly op: 'split'
      readonly block_id: string
      readonly at: number
      readonly new_id: string
      readonly new_type?: string
      readonly parent_id?: string
      readonly index?: number
    }
  | {
      readonly op: 'join'
      readonly target_id: string
      readonly source_id: string
      readonly target_len?: number
    }

const encoder = new TextEncoder()
const utf8ByteLength = (s: string): number => encoder.encode(s).byteLength

export const decodeBlockOp = (raw: unknown): BlockOp => {
  if (typeof raw !== 'object' || raw === null || Array.isArray(raw)) {
    throw new Error('op must be an object')
  }
  const obj = raw as Record<string, unknown>
  const op = obj['op']
  const str = (k: string) => (typeof obj[k] === 'string' ? obj[k] : '')
  const num = (k: string) => (typeof obj[k] === 'number' ? obj[k] : 0)
  const strArr = (k: string): ReadonlyArray<string> =>
    Array.isArray(obj[k]) ? (obj[k] as unknown[]).filter((x): x is string => typeof x === 'string') : []

  switch (op) {
    case 'insert':
      return {
        op: 'insert',
        parent_id: str('parent_id'),
        index: num('index'),
        block: decodeBlock(obj['block']),
      }
    case 'delete':
      return {
        op: 'delete',
        block_id: str('block_id'),
        parent_id: str('parent_id'),
        index: num('index'),
        deleted_ids: strArr('deleted_ids'),
      }
    case 'move': {
      const fromIndex = typeof obj['from_index'] === 'number' ? obj['from_index'] : undefined
      return {
        op: 'move',
        block_id: str('block_id'),
        parent_id: str('parent_id'),
        index: num('index'),
        ...(fromIndex !== undefined ? { from_parent_id: str('from_parent_id'), from_index: fromIndex } : {}),
      }
    }
    case 'set_attr': {
      const val = obj['value']
      return {
        op: 'set_attr',
        block_id: str('block_id'),
        key: str('key'),
        ...(val !== undefined && val !== null ? { value: val as JsonValue } : {}),
      }
    }
    case 'replace': {
      const block = decodeBlock(obj['block'])
      const oldText = typeof obj['old_text'] === 'string' ? obj['old_text'] : undefined
      return {
        op: 'replace',
        block_id: str('block_id') || block.id,
        block,
        deleted_ids: strArr('deleted_ids'),
        ...(oldText !== undefined ? { old_text: oldText } : {}),
      }
    }
    case 'splice':
      return { op: 'splice', block_id: str('block_id'), at: num('at'), del: num('del'), ins: str('ins') }
    case 'format': {
      const mode = obj['mode'] === 'remove' ? 'remove' : 'add'
      return {
        op: 'format',
        block_id: str('block_id'),
        start: num('start'),
        end: num('end'),
        mark: decodeMark(obj['mark']),
        mode,
      }
    }
    case 'split':
      return {
        op: 'split',
        block_id: str('block_id'),
        at: num('at'),
        new_id: str('new_id'),
        new_type: str('new_type'),
        parent_id: str('parent_id'),
        index: num('index'),
      }
    case 'join':
      return {
        op: 'join',
        target_id: str('target_id'),
        source_id: str('source_id'),
        target_len: num('target_len'),
      }
    default:
      throw new Error(`unknown op ${String(op)}`)
  }
}

type MutableBlock = {
  id: string
  t: string
  attrs?: Record<string, JsonValue>
  c?: Run[]
  kids?: MutableBlock[]
  extra?: Record<string, JsonValue>
}

const cloneBlock = (b: Block): MutableBlock => ({
  id: b.id,
  t: b.t,
  ...(b.attrs ? { attrs: { ...b.attrs } } : {}),
  ...(b.c
    ? {
        c: b.c.map((r) => ({ text: r.text, marks: r.marks.map((m) => ({ tag: m.tag, args: [...m.args] })) })),
      }
    : {}),
  ...(b.kids ? { kids: b.kids.map(cloneBlock) } : {}),
  ...(b.extra ? { extra: { ...b.extra } } : {}),
})

const collectIds = (blocks: ReadonlyArray<MutableBlock>, out = new Set<string>()): Set<string> => {
  for (const b of blocks) {
    if (b.id) out.add(b.id)
    if (b.kids) collectIds(b.kids, out)
  }
  return out
}

const collectOrderedIds = (blocks: ReadonlyArray<MutableBlock>, out: string[] = []): string[] => {
  for (const b of blocks) {
    if (b.id) out.push(b.id)
    if (b.kids) collectOrderedIds(b.kids, out)
  }
  return out
}

const findBlock = (blocks: ReadonlyArray<MutableBlock>, id: string): MutableBlock | undefined => {
  for (const b of blocks) {
    if (b.id === id) return b
    if (b.kids) {
      const found = findBlock(b.kids, id)
      if (found) return found
    }
  }
  return undefined
}

const findSlot = (
  blocks: ReadonlyArray<MutableBlock>,
  parentId: string,
  id: string,
): { parentId: string; index: number } | undefined => {
  for (let i = 0; i < blocks.length; i++) {
    const b = blocks[i]!
    if (b.id === id) return { parentId, index: i }
    if (b.kids) {
      const found = findSlot(b.kids, b.id, id)
      if (found) return found
    }
  }
  return undefined
}

const findParentType = (
  blocks: ReadonlyArray<MutableBlock>,
  parentType: string,
  id: string,
): string | undefined => {
  for (const b of blocks) {
    if (b.id === id) return parentType
    if (b.kids) {
      const found = findParentType(b.kids, b.t, id)
      if (found !== undefined) return found
    }
  }
  return undefined
}

const removeBlock = (blocks: MutableBlock[], id: string): MutableBlock | undefined => {
  const idx = blocks.findIndex((b) => b.id === id)
  if (idx >= 0) return blocks.splice(idx, 1)[0]
  for (const b of blocks) {
    if (b.kids) {
      const removed = removeBlock(b.kids, id)
      if (removed) return removed
    }
  }
  return undefined
}

const validateChildPlacement = (parentType: string, childType: string): void => {
  if (parentType === '') {
    if (childType === 'tr' || childType === 'td' || childType === 'col') {
      throw new Error(`${childType} cannot be placed at document root`)
    }
    return
  }
  if (parentType === 'table') {
    if (childType !== 'tr') throw new Error(`table can only contain tr children, got ${childType}`)
    return
  }
  if (parentType === 'tr') {
    if (childType !== 'td') throw new Error(`tr can only contain td children, got ${childType}`)
    return
  }
  if (parentType === 'columns') {
    if (childType !== 'col') throw new Error(`columns can only contain col children, got ${childType}`)
    return
  }
  if (
    parentType === 'td' ||
    parentType === 'divider' ||
    parentType === 'code' ||
    parentType === 'mermaid' ||
    parentType === 'image' ||
    parentType === 'raw_md'
  ) {
    throw new Error(`${parentType} cannot contain child blocks`)
  }
  if (childType === 'tr' || childType === 'td' || childType === 'col') {
    throw new Error(`${childType} cannot be placed inside ${parentType}`)
  }
}

const validateSubtree = (blk: MutableBlock): void => {
  for (const kid of blk.kids ?? []) {
    validateChildPlacement(blk.t, kid.t)
    validateSubtree(kid)
  }
}

const marksEqual = (a: ReadonlyArray<Mark>, b: ReadonlyArray<Mark>): boolean =>
  a.length === b.length &&
  a.every((m, i) => m.tag === b[i]!.tag && JSON.stringify(m.args) === JSON.stringify(b[i]!.args))

const coalesceRuns = (runs: ReadonlyArray<Run>): Run[] => {
  const out: Run[] = []
  for (const r of runs) {
    if (r.text.length === 0) continue
    const prev = out.at(-1)
    if (prev && marksEqual(prev.marks, r.marks)) {
      out[out.length - 1] = { text: prev.text + r.text, marks: prev.marks }
      continue
    }
    out.push(r)
  }
  return out
}

const runsPlainText = (runs?: ReadonlyArray<Run>): string => (runs ?? []).map((r) => r.text).join('')

const marksAtUtf16 = (runs: ReadonlyArray<Run>, u16Pos: number): ReadonlyArray<Mark> => {
  let off = 0
  for (const r of runs) {
    if (u16Pos >= off && u16Pos < off + r.text.length) return r.marks
    off += r.text.length
  }
  return []
}

const applySpliceToRuns = (runs: ReadonlyArray<Run>, atUtf8: number, delUtf8: number, ins: string): Run[] => {
  if (!Number.isInteger(atUtf8) || !Number.isInteger(delUtf8) || atUtf8 < 0 || delUtf8 < 0) {
    throw new Error('splice range invalid')
  }
  const plain = runsPlainText(runs)
  const startU16 = utf8ToUtf16Offset(plain, atUtf8)
  const endU16 = utf8ToUtf16Offset(plain, atUtf8 + delUtf8)
  if (delUtf8 === 0 && ins === '') return [...runs]
  const inherit: ReadonlyArray<Mark> = ins !== '' && startU16 > 0 ? marksAtUtf16(runs, startU16 - 1) : []

  const out: Run[] = []
  let off = 0
  let inserted = false
  for (const r of runs) {
    const rStart = off
    const rEnd = off + r.text.length
    off = rEnd
    if (rEnd <= startU16) {
      out.push(r)
      continue
    }
    if (rStart >= endU16) {
      if (!inserted && ins !== '') {
        out.push({ text: ins, marks: inherit })
        inserted = true
      }
      out.push(r)
      continue
    }
    if (rStart < startU16) out.push({ text: r.text.slice(0, startU16 - rStart), marks: r.marks })
    if (!inserted && ins !== '') {
      out.push({ text: ins, marks: inherit })
      inserted = true
    }
    if (rEnd > endU16) out.push({ text: r.text.slice(endU16 - rStart), marks: r.marks })
  }
  if (!inserted && ins !== '') out.push({ text: ins, marks: inherit })
  return coalesceRuns(out)
}

const mutateMarks = (
  existing: ReadonlyArray<Mark>,
  mark: Mark,
  mode: 'add' | 'remove',
): ReadonlyArray<Mark> => {
  const out: Mark[] = []
  let replaced = false
  for (const m of existing) {
    if (m.tag === mark.tag) {
      if (mode === 'add') {
        out.push(mark)
        replaced = true
      }
      continue
    }
    out.push(m)
  }
  if (mode === 'add' && !replaced) out.push(mark)
  return out
}

const applyFormatToRuns = (
  runs: ReadonlyArray<Run>,
  startUtf8: number,
  endUtf8: number,
  mark: Mark,
  mode: 'add' | 'remove',
): Run[] => {
  const plain = runsPlainText(runs)
  const startU16 = utf8ToUtf16Offset(plain, startUtf8)
  const endU16 = utf8ToUtf16Offset(plain, endUtf8)
  if (startU16 > endU16) throw new Error('format range invalid')
  if (startU16 === endU16) return [...runs]
  const out: Run[] = []
  let off = 0
  for (const r of runs) {
    const rStart = off
    const rEnd = off + r.text.length
    off = rEnd
    if (rEnd <= startU16 || rStart >= endU16) {
      out.push(r)
      continue
    }
    if (rStart < startU16) out.push({ text: r.text.slice(0, startU16 - rStart), marks: r.marks })
    const midStart = Math.max(rStart, startU16)
    const midEnd = Math.min(rEnd, endU16)
    out.push({
      text: r.text.slice(midStart - rStart, midEnd - rStart),
      marks: mutateMarks(r.marks, mark, mode),
    })
    if (rEnd > endU16) out.push({ text: r.text.slice(endU16 - rStart), marks: r.marks })
  }
  return coalesceRuns(out)
}

const splitRunsAt = (runs: ReadonlyArray<Run>, atUtf8: number): [Run[], Run[]] => {
  const plain = runsPlainText(runs)
  const atU16 = utf8ToUtf16Offset(plain, atUtf8)
  const left: Run[] = []
  const right: Run[] = []
  let off = 0
  for (const r of runs) {
    const rStart = off
    const rEnd = off + r.text.length
    off = rEnd
    if (rEnd <= atU16) left.push(r)
    else if (rStart >= atU16) right.push(r)
    else {
      left.push({ text: r.text.slice(0, atU16 - rStart), marks: r.marks })
      right.push({ text: r.text.slice(atU16 - rStart), marks: r.marks })
    }
  }
  return [coalesceRuns(left), coalesceRuns(right)]
}

export const applyBlockOps = (
  doc: AttnDoc,
  ops: ReadonlyArray<BlockOp>,
): { readonly doc: AttnDoc; readonly committed: ReadonlyArray<BlockOp> } => {
  const blocks = doc.blocks.map(cloneBlock)
  let page: { width?: string; extra?: Readonly<Record<string, JsonValue>> } | undefined = doc.page
    ? { ...doc.page }
    : undefined
  const committed: BlockOp[] = []

  const getChildren = (parentId: string): { parentType: string; list: MutableBlock[] } => {
    if (parentId === '') return { parentType: '', list: blocks }
    const parent = findBlock(blocks, parentId)
    if (!parent) throw new Error(`parent block ${parentId} not found`)
    parent.kids ??= []
    return { parentType: parent.t, list: parent.kids }
  }

  for (const op of ops) {
    switch (op.op) {
      case 'insert': {
        if (!op.block.id || !op.block.t) throw new Error('insert requires block with id and type')
        const existing = collectIds(blocks)
        const blk = cloneBlock(op.block)
        for (const id of collectIds([blk])) {
          if (existing.has(id)) throw new Error(`duplicate block id ${id}`)
        }
        validateSubtree(blk)
        const { parentType, list } = getChildren(op.parent_id)
        validateChildPlacement(parentType, blk.t)
        const idx = Math.max(0, Math.min(op.index, list.length))
        list.splice(idx, 0, blk)
        committed.push({ ...op, index: idx })
        break
      }
      case 'delete': {
        const slot = findSlot(blocks, '', op.block_id)
        if (!slot) throw new Error(`block ${op.block_id} not found`)
        const removed = removeBlock(blocks, op.block_id)!
        committed.push({
          op: 'delete',
          block_id: op.block_id,
          parent_id: slot.parentId,
          index: slot.index,
          deleted_ids: collectOrderedIds([removed]),
        })
        break
      }
      case 'move': {
        const blk = findBlock(blocks, op.block_id)
        if (!blk) throw new Error(`block ${op.block_id} not found`)
        if (
          op.parent_id !== '' &&
          (op.parent_id === op.block_id || findBlock(blk.kids ?? [], op.parent_id))
        ) {
          throw new Error(`move would create a cycle: ${op.block_id} into ${op.parent_id}`)
        }
        const { parentType } = getChildren(op.parent_id)
        validateChildPlacement(parentType, blk.t)
        const fromSlot = findSlot(blocks, '', op.block_id)!
        const moved = removeBlock(blocks, op.block_id)!
        const { list } = getChildren(op.parent_id)
        const idx = Math.max(0, Math.min(op.index, list.length))
        list.splice(idx, 0, moved)
        committed.push({
          ...op,
          index: idx,
          from_parent_id: fromSlot.parentId,
          from_index: fromSlot.index,
        })
        break
      }
      case 'set_attr': {
        if (!op.key || op.key === '__proto__' || op.key === 'constructor' || op.key === 'prototype') {
          throw new Error(`invalid set_attr key ${JSON.stringify(op.key)}`)
        }
        if (op.block_id === '' && op.key === 'page.width') {
          if (op.value === undefined || op.value === null) {
            if (page) {
              delete page.width
              if (!page.extra || Object.keys(page.extra).length === 0) page = undefined
            }
          } else if (typeof op.value === 'string') {
            page = { ...page, width: op.value }
          } else {
            throw new Error('page.width must be a string or null')
          }
          committed.push(op)
          break
        }
        const blk = findBlock(blocks, op.block_id)
        if (!blk) throw new Error(`block ${op.block_id} not found`)
        if (op.value === undefined || op.value === null) {
          if (blk.attrs) {
            delete blk.attrs[op.key]
            if (Object.keys(blk.attrs).length === 0) delete blk.attrs
          }
        } else {
          blk.attrs ??= {}
          blk.attrs[op.key] = op.value
        }
        committed.push(op)
        break
      }
      case 'replace': {
        const parentType = findParentType(blocks, '', op.block_id)
        if (parentType === undefined) throw new Error(`block ${op.block_id} not found`)
        const repl = cloneBlock({ ...op.block, id: op.block_id })
        validateSubtree(repl)
        validateChildPlacement(parentType, repl.t)
        const slot = findSlot(blocks, '', op.block_id)!
        const { list } = getChildren(slot.parentId)
        const oldBlock = list[slot.index]!
        const oldIds = collectOrderedIds([oldBlock])
        const oldText = runsPlainText(oldBlock.c)
        const newOrderedIds = collectOrderedIds([repl])
        const newIds = new Set<string>()
        for (const id of newOrderedIds) {
          if (newIds.has(id)) throw new Error(`duplicate block id ${id}`)
          newIds.add(id)
        }
        const otherIds = collectIds(blocks)
        for (const id of oldIds) otherIds.delete(id)
        for (const id of newIds) {
          if (otherIds.has(id)) throw new Error(`duplicate block id ${id}`)
        }
        const deletedIds = oldIds.filter((id) => id !== op.block_id && !newIds.has(id))
        list[slot.index] = repl
        committed.push({ ...op, block: cloneBlock(repl), deleted_ids: deletedIds, old_text: oldText })
        break
      }
      case 'splice': {
        const blk = findBlock(blocks, op.block_id)
        if (!blk) throw new Error(`block ${op.block_id} not found`)
        const nextRuns = applySpliceToRuns(blk.c ?? [], op.at, op.del, op.ins)
        if (nextRuns.length > 0) blk.c = nextRuns
        else delete blk.c
        committed.push(op)
        break
      }
      case 'format': {
        const blk = findBlock(blocks, op.block_id)
        if (!blk) throw new Error(`block ${op.block_id} not found`)
        const nextRuns = applyFormatToRuns(blk.c ?? [], op.start, op.end, op.mark, op.mode)
        if (nextRuns.length > 0) blk.c = nextRuns
        else delete blk.c
        committed.push(op)
        break
      }
      case 'split': {
        if (!op.block_id || !op.new_id) throw new Error('split requires block_id and new_id')
        if (findBlock(blocks, op.new_id)) throw new Error(`duplicate block id ${op.new_id}`)
        const slot = findSlot(blocks, '', op.block_id)
        if (!slot) throw new Error(`block ${op.block_id} not found`)
        const { parentType, list } = getChildren(slot.parentId)
        const blk = list[slot.index]!
        const [left, right] = splitRunsAt(blk.c ?? [], op.at)
        const newType = op.new_type || (blk.t === 'li' || blk.t === 'todo' ? blk.t : 'p')
        validateChildPlacement(parentType, newType)
        if (left.length > 0) blk.c = left
        else delete blk.c
        const sibling: MutableBlock = {
          id: op.new_id,
          t: newType,
          ...(newType === 'todo' ? { attrs: { checked: false } } : {}),
          ...(right.length > 0 ? { c: right } : {}),
        }
        list.splice(slot.index + 1, 0, sibling)
        committed.push({
          ...op,
          new_type: newType,
          parent_id: slot.parentId,
          index: slot.index + 1,
        })
        break
      }
      case 'join': {
        if (!op.target_id || !op.source_id || op.target_id === op.source_id) {
          throw new Error('join requires distinct target_id and source_id')
        }
        const target = findBlock(blocks, op.target_id)
        const source = findBlock(blocks, op.source_id)
        if (!target || !source) throw new Error('join block not found')
        if (findBlock(target.kids ?? [], op.source_id) || findBlock(source.kids ?? [], op.target_id)) {
          throw new Error('cannot join ancestor and descendant')
        }
        for (const kid of source.kids ?? []) validateChildPlacement(target.t, kid.t)
        const targetPlain = runsPlainText(target.c)
        const targetLen = utf16ToUtf8Offset(targetPlain, targetPlain.length)
        const removed = removeBlock(blocks, op.source_id)!
        const combined = coalesceRuns([...(target.c ?? []), ...(removed.c ?? [])])
        if (combined.length > 0) target.c = combined
        else delete target.c
        if (removed.kids && removed.kids.length > 0) {
          target.kids = [...(target.kids ?? []), ...removed.kids]
        }
        committed.push({ ...op, target_len: targetLen })
        break
      }
    }
  }

  return {
    doc: {
      v: doc.v || ATTN_DOC_SCHEMA_VERSION,
      ...(page ? { page } : {}),
      blocks,
      ...(doc.extra ? { extra: doc.extra } : {}),
    },
    committed,
  }
}

type TextSplice = { readonly at: number; readonly del: number; readonly ins: string }

const throughDelete = (at: number, d: TextSplice): number =>
  at <= d.at ? at : at < d.at + d.del ? d.at : at - d.del

const afterDelete = (a: TextSplice, d: TextSplice): TextSplice[] => {
  const start = throughDelete(a.at, d)
  const end = throughDelete(a.at + a.del, d)
  return end === start ? [] : [{ at: start, del: end - start, ins: '' }]
}

const aroundInsert = (d: TextSplice, ins: TextSplice): TextSplice[] => {
  const n = utf8ByteLength(ins.ins)
  if (ins.at <= d.at) return [{ at: d.at + n, del: d.del, ins: '' }]
  if (ins.at >= d.at + d.del) return [d]
  return [
    { at: d.at, del: ins.at - d.at, ins: '' },
    { at: d.at + n, del: d.at + d.del - ins.at, ins: '' },
  ]
}

const transformSplicePair = (a: TextSplice, b: TextSplice, aFirst: boolean): [TextSplice[], TextSplice[]] => {
  if (a.del > 0 && b.del > 0) return [afterDelete(a, b), afterDelete(b, a)]
  if (a.del > 0) return [aroundInsert(a, b), [{ at: throughDelete(b.at, a), del: 0, ins: b.ins }]]
  if (b.del > 0) return [[{ at: throughDelete(a.at, b), del: 0, ins: a.ins }], aroundInsert(b, a)]
  if (a.at < b.at || (a.at === b.at && aFirst)) {
    return [[a], [{ at: b.at + utf8ByteLength(a.ins), del: 0, ins: b.ins }]]
  }
  return [[{ at: a.at + utf8ByteLength(b.ins), del: 0, ins: a.ins }], [b]]
}

const transformOffsetThroughSplice = (
  pos: number,
  at: number,
  del: number,
  ins: string,
  stickRight: boolean,
): number => {
  let next = del > 0 ? throughDelete(pos, { at, del, ins: '' }) : pos
  if (ins !== '' && (at < next || (at === next && !stickRight))) {
    next += utf8ByteLength(ins)
  }
  return next
}

const opTargetsBlock = (op: BlockOp, blockId: string): boolean => {
  if (!blockId) return false
  switch (op.op) {
    case 'insert':
      return op.parent_id === blockId
    case 'move':
      return op.block_id === blockId || op.parent_id === blockId
    case 'join':
      return op.target_id === blockId || op.source_id === blockId
    default:
      return op.block_id === blockId
  }
}

const opTargetsAny = (op: BlockOp, rootId: string, deleted?: ReadonlyArray<string>): boolean =>
  opTargetsBlock(op, rootId) || (deleted ?? []).some((id) => opTargetsBlock(op, id))

const isInlineOpOn = (
  op: BlockOp,
  targetId: string,
): op is Extract<BlockOp, { op: 'splice' | 'format' | 'split' }> =>
  (op.op === 'splice' || op.op === 'format' || op.op === 'split') && op.block_id === targetId

const INLINE_TEXT_BLOCK_TYPES = new Set([
  'p',
  'h1',
  'h2',
  'h3',
  'li',
  'todo',
  'toggle',
  'code',
  'mermaid',
  'td',
  'raw_md',
])

const supportsInlineTextBlockType = (t: string): boolean => INLINE_TEXT_BLOCK_TYPES.has(t)

const isUtf8Start = (bytes: Uint8Array, idx: number): boolean =>
  idx === bytes.length || (bytes[idx]! & 0xc0) !== 0x80

const diffReplaceTextSplices = (blockId: string, oldText: string, newText: string): BlockOp[] => {
  if (oldText === newText) return []
  const oldBytes = encoder.encode(oldText)
  const newBytes = encoder.encode(newText)
  let start = 0
  while (start < oldBytes.length && start < newBytes.length && oldBytes[start] === newBytes[start]) {
    start++
  }
  while (start > 0 && (!isUtf8Start(oldBytes, start) || !isUtf8Start(newBytes, start))) {
    start--
  }
  let oldEnd = oldBytes.length
  let newEnd = newBytes.length
  while (oldEnd > start && newEnd > start && oldBytes[oldEnd - 1] === newBytes[newEnd - 1]) {
    oldEnd--
    newEnd--
  }
  while (
    (oldEnd < oldBytes.length && !isUtf8Start(oldBytes, oldEnd)) ||
    (newEnd < newBytes.length && !isUtf8Start(newBytes, newEnd))
  ) {
    oldEnd++
    newEnd++
  }
  return expandAtomicOps([
    {
      op: 'splice',
      block_id: blockId,
      at: start,
      del: oldEnd - start,
      ins: newText.slice(utf8ToUtf16Offset(newText, start), utf8ToUtf16Offset(newText, newEnd)),
    },
  ])
}

const transformInlineVsReplace = (
  inlineOp: Extract<BlockOp, { op: 'splice' | 'format' | 'split' }>,
  repl: Extract<BlockOp, { op: 'replace' }>,
  inlineFirst: boolean,
): [BlockOp[], BlockOp[]] => {
  if (repl.old_text === undefined || !supportsInlineTextBlockType(repl.block.t)) {
    return [[], [repl]]
  }
  const oldText = repl.old_text
  let spliceStartU16 = 0
  let spliceEndU16 = 0
  let splitAtU16 = 0
  try {
    switch (inlineOp.op) {
      case 'splice':
        if (
          !Number.isInteger(inlineOp.at) ||
          !Number.isInteger(inlineOp.del) ||
          inlineOp.at < 0 ||
          inlineOp.del < 0
        ) {
          return [[], [repl]]
        }
        spliceStartU16 = utf8ToUtf16Offset(oldText, inlineOp.at)
        spliceEndU16 = utf8ToUtf16Offset(oldText, inlineOp.at + inlineOp.del)
        break
      case 'format':
        if (
          !Number.isInteger(inlineOp.start) ||
          !Number.isInteger(inlineOp.end) ||
          inlineOp.start < 0 ||
          inlineOp.end < inlineOp.start
        ) {
          return [[], [repl]]
        }
        utf8ToUtf16Offset(oldText, inlineOp.start)
        utf8ToUtf16Offset(oldText, inlineOp.end)
        break
      case 'split':
        if (!Number.isInteger(inlineOp.at) || inlineOp.at < 0) {
          return [[], [repl]]
        }
        splitAtU16 = utf8ToUtf16Offset(oldText, inlineOp.at)
        break
    }
  } catch {
    return [[], [repl]]
  }

  const newText = runsPlainText(repl.block.c)
  const diffOps = diffReplaceTextSplices(repl.block_id, oldText, newText)
  const [rebasedInline] = transformOpSeq([inlineOp], diffOps, inlineFirst)

  switch (inlineOp.op) {
    case 'splice': {
      const nextBlock = cloneBlock(repl.block)
      for (const sp of rebasedInline) {
        if (sp.op !== 'splice') continue
        try {
          const nextRuns = applySpliceToRuns(nextBlock.c ?? [], sp.at, sp.del, sp.ins)
          if (nextRuns.length > 0) nextBlock.c = nextRuns
          else delete nextBlock.c
        } catch {
          return [[], [repl]]
        }
      }
      const nextOld = oldText.slice(0, spliceStartU16) + inlineOp.ins + oldText.slice(spliceEndU16)
      return [rebasedInline, [{ ...repl, block: nextBlock, old_text: nextOld }]]
    }
    case 'format': {
      const nextBlock = cloneBlock(repl.block)
      for (const fm of rebasedInline) {
        if (fm.op !== 'format') continue
        try {
          const nextRuns = applyFormatToRuns(nextBlock.c ?? [], fm.start, fm.end, fm.mark, fm.mode)
          if (nextRuns.length > 0) nextBlock.c = nextRuns
          else delete nextBlock.c
        } catch {
          return [[], [repl]]
        }
      }
      return [rebasedInline, [{ ...repl, block: nextBlock, old_text: oldText }]]
    }
    case 'split': {
      if (rebasedInline.length !== 1 || rebasedInline[0]!.op !== 'split') {
        return [[], [repl]]
      }
      const sp = rebasedInline[0]!
      let leftRuns: Run[]
      let rightRuns: Run[]
      try {
        ;[leftRuns, rightRuns] = splitRunsAt(repl.block.c ?? [], sp.at)
      } catch {
        return [[], [repl]]
      }
      const leftBlock = cloneBlock(repl.block)
      if (leftRuns.length > 0) leftBlock.c = leftRuns
      else delete leftBlock.c
      const resolvedType = sp.new_type || (leftBlock.t === 'li' || leftBlock.t === 'todo' ? leftBlock.t : 'p')
      const rightBlock: MutableBlock = {
        id: sp.new_id,
        t: resolvedType,
        ...(resolvedType === 'todo' ? { attrs: { checked: false } } : {}),
        ...(rightRuns.length > 0 ? { c: rightRuns } : {}),
      }
      const oldLeft = oldText.slice(0, splitAtU16)
      const oldRight = oldText.slice(splitAtU16)
      const leftRepl: BlockOp = { ...repl, block: leftBlock, old_text: oldLeft }
      const rightRepl: BlockOp = {
        op: 'replace',
        block_id: sp.new_id,
        block: rightBlock,
        deleted_ids: [],
        old_text: oldRight,
      }
      return [rebasedInline, [leftRepl, rightRepl]]
    }
  }
}

const splicesToOps = (blockId: string, parts: ReadonlyArray<TextSplice>): BlockOp[] =>
  parts
    .filter((p) => p.del > 0 || p.ins !== '')
    .map((p) => ({ op: 'splice', block_id: blockId, at: p.at, del: p.del, ins: p.ins }))

const transformSpliceVsSplit = (
  sp: Extract<BlockOp, { op: 'splice' }>,
  split: Extract<BlockOp, { op: 'split' }>,
  spliceFirst: boolean,
): [BlockOp[], BlockOp[]] => {
  if (sp.block_id !== split.block_id) return [[sp], [split]]
  if (sp.del === 0) {
    if (sp.at < split.at || (sp.at === split.at && spliceFirst)) {
      return [[sp], [{ ...split, at: split.at + utf8ByteLength(sp.ins) }]]
    }
    return [[{ ...sp, block_id: split.new_id, at: sp.at - split.at }], [split]]
  }
  if (sp.at + sp.del <= split.at) {
    return [[sp], [{ ...split, at: split.at - sp.del }]]
  }
  if (sp.at >= split.at) {
    return [[{ ...sp, block_id: split.new_id, at: sp.at - split.at }], [split]]
  }
  const leftDel = split.at - sp.at
  const rightDel = sp.at + sp.del - split.at
  const spAfter: BlockOp[] = []
  if (leftDel > 0) spAfter.push({ op: 'splice', block_id: sp.block_id, at: sp.at, del: leftDel, ins: '' })
  if (rightDel > 0) spAfter.push({ op: 'splice', block_id: split.new_id, at: 0, del: rightDel, ins: '' })
  return [spAfter, [{ ...split, at: sp.at }]]
}

const transformFormatVsSplice = (
  f: Extract<BlockOp, { op: 'format' }>,
  s: Extract<BlockOp, { op: 'splice' }>,
): BlockOp[] => {
  if (f.block_id !== s.block_id) return [f]
  const start = transformOffsetThroughSplice(f.start, s.at, s.del, s.ins, false)
  const end = transformOffsetThroughSplice(f.end, s.at, s.del, s.ins, false)
  return end <= start ? [] : [{ ...f, start, end }]
}

const transformFormatVsSplit = (
  f: Extract<BlockOp, { op: 'format' }>,
  split: Extract<BlockOp, { op: 'split' }>,
): BlockOp[] => {
  if (f.block_id !== split.block_id || f.end <= split.at) return [f]
  if (f.start >= split.at)
    return [{ ...f, block_id: split.new_id, start: f.start - split.at, end: f.end - split.at }]
  return [
    { ...f, end: split.at },
    { ...f, block_id: split.new_id, start: 0, end: f.end - split.at },
  ]
}

const transformOpAgainstJoin = (c: BlockOp, s: Extract<BlockOp, { op: 'join' }>): BlockOp[] => {
  const tLen = s.target_len ?? 0
  if (c.op === 'splice' && c.block_id === s.source_id)
    return [{ ...c, block_id: s.target_id, at: c.at + tLen }]
  if (c.op === 'format' && c.block_id === s.source_id) {
    return [{ ...c, block_id: s.target_id, start: c.start + tLen, end: c.end + tLen }]
  }
  if (c.op === 'split' && c.block_id === s.source_id)
    return [{ ...c, block_id: s.target_id, at: c.at + tLen }]
  if (c.op === 'delete' && c.block_id === s.source_id) return []
  if ((c.op === 'set_attr' || c.op === 'replace') && c.block_id === s.source_id) return []
  if (c.op === 'move' && (c.block_id === s.source_id || c.parent_id === s.source_id)) return []
  if (c.op === 'insert' && c.parent_id === s.source_id) return []
  if (c.op === 'join') {
    if (c.source_id === s.source_id) return []
    if (c.target_id === s.source_id) return [{ ...c, target_id: s.target_id }]
  }
  return [c]
}

const adjustSiblingIndex = (c: BlockOp, s: BlockOp, cFirst: boolean): BlockOp => {
  if (c.op !== 'insert' && c.op !== 'move') return c
  if (
    s.op === 'insert' &&
    c.parent_id === s.parent_id &&
    (s.index < c.index || (s.index === c.index && !cFirst))
  ) {
    return { ...c, index: c.index + 1 }
  }
  if (s.op === 'split' && c.parent_id === (s.parent_id ?? '') && (s.index ?? 0) <= c.index) {
    return { ...c, index: c.index + 1 }
  }
  if (s.op === 'delete' && c.parent_id === (s.parent_id ?? '') && (s.index ?? 0) < c.index) {
    return { ...c, index: c.index - 1 }
  }
  return c
}

const idInDeleted = (id: string, rootId: string, deleted?: ReadonlyArray<string>): boolean =>
  id !== '' && (id === rootId || (deleted ?? []).includes(id))

const transformOpPair = (a: BlockOp, b: BlockOp, aFirst: boolean): [BlockOp[], BlockOp[]] => {
  if (a.op === 'delete' && b.op === 'delete') {
    if (
      a.block_id === b.block_id ||
      (b.deleted_ids ?? []).includes(a.block_id) ||
      (a.deleted_ids ?? []).includes(b.block_id)
    ) {
      return [[], []]
    }
  }
  if (
    b.op === 'delete' &&
    a.op === 'move' &&
    !idInDeleted(a.block_id, b.block_id, b.deleted_ids) &&
    idInDeleted(a.parent_id, b.block_id, b.deleted_ids)
  ) {
    const evacParent = a.from_index !== undefined ? (a.from_parent_id ?? '') : (b.parent_id ?? '')
    const evacIdx = a.from_index !== undefined ? a.from_index : (b.index ?? 0)
    const evacuate: BlockOp = { op: 'move', block_id: a.block_id, parent_id: evacParent, index: evacIdx }
    return [[], [evacuate, b]]
  }
  if (
    a.op === 'delete' &&
    b.op === 'move' &&
    !idInDeleted(b.block_id, a.block_id, a.deleted_ids) &&
    idInDeleted(b.parent_id, a.block_id, a.deleted_ids)
  ) {
    const evacParent = b.from_index !== undefined ? (b.from_parent_id ?? '') : (a.parent_id ?? '')
    const evacIdx = b.from_index !== undefined ? b.from_index : (a.index ?? 0)
    const evacuate: BlockOp = { op: 'move', block_id: b.block_id, parent_id: evacParent, index: evacIdx }
    return [[evacuate, a], []]
  }
  if (b.op === 'delete' && opTargetsAny(a, b.block_id, b.deleted_ids)) return [[], [b]]
  if (a.op === 'delete' && opTargetsAny(b, a.block_id, a.deleted_ids)) return [[a], []]

  if (a.op === 'replace' && b.op === 'replace' && a.block_id === b.block_id) {
    return aFirst ? [[a], []] : [[], [b]]
  }
  if (b.op === 'replace' && (b.deleted_ids ?? []).some((id) => opTargetsBlock(a, id))) {
    return [[], [b]]
  }
  if (a.op === 'replace' && (a.deleted_ids ?? []).some((id) => opTargetsBlock(b, id))) {
    return [[a], []]
  }
  if (b.op === 'replace' && isInlineOpOn(a, b.block_id)) {
    return transformInlineVsReplace(a, b, aFirst)
  }
  if (a.op === 'replace' && isInlineOpOn(b, a.block_id)) {
    const [bAfter, aAfter] = transformInlineVsReplace(b, a, !aFirst)
    return [aAfter, bAfter]
  }

  if (a.op === 'splice' && b.op === 'splice') {
    if (a.block_id !== b.block_id) return [[a], [b]]
    const [aParts, bParts] = transformSplicePair(
      { at: a.at, del: a.del, ins: a.ins },
      { at: b.at, del: b.del, ins: b.ins },
      aFirst,
    )
    return [splicesToOps(a.block_id, aParts), splicesToOps(b.block_id, bParts)]
  }
  if (a.op === 'splice' && b.op === 'split') return transformSpliceVsSplit(a, b, aFirst)
  if (a.op === 'split' && b.op === 'splice') {
    const [bAfter, aAfter] = transformSpliceVsSplit(b, a, !aFirst)
    return [aAfter, bAfter]
  }
  if (a.op === 'format' && b.op === 'splice') return [transformFormatVsSplice(a, b), [b]]
  if (a.op === 'splice' && b.op === 'format') return [[a], transformFormatVsSplice(b, a)]
  if (a.op === 'format' && b.op === 'split') return [transformFormatVsSplit(a, b), [b]]
  if (a.op === 'split' && b.op === 'format') return [[a], transformFormatVsSplit(b, a)]
  if (a.op === 'split' && b.op === 'split') {
    if (a.block_id === b.block_id) {
      if (a.at === b.at) return [[], []]
      if (a.at < b.at) return [[a], [{ ...b, block_id: a.new_id, at: b.at - a.at }]]
      return [[{ ...a, block_id: b.new_id, at: a.at - b.at }], [b]]
    }
    return [[a], [b]]
  }
  if (b.op === 'join') {
    let targetLen = b.target_len ?? 0
    if (a.op === 'splice' && a.block_id === b.target_id) {
      targetLen = Math.max(0, targetLen - a.del + utf8ByteLength(a.ins))
    }
    return [transformOpAgainstJoin(a, b), [{ ...b, target_len: targetLen }]]
  }
  if (a.op === 'join') {
    let targetLen = a.target_len ?? 0
    if (b.op === 'splice' && b.block_id === a.target_id) {
      targetLen = Math.max(0, targetLen - b.del + utf8ByteLength(b.ins))
    }
    return [[{ ...a, target_len: targetLen }], transformOpAgainstJoin(b, a)]
  }
  if (a.op === 'insert' && b.op === 'insert') {
    if (a.parent_id === b.parent_id) {
      if (a.index < b.index || (a.index === b.index && aFirst)) return [[a], [{ ...b, index: b.index + 1 }]]
      return [[{ ...a, index: a.index + 1 }], [b]]
    }
    return [[a], [b]]
  }
  if (a.op === 'set_attr' && b.op === 'set_attr' && a.block_id === b.block_id && a.key === b.key) {
    return aFirst ? [[a], []] : [[], [b]]
  }
  if (a.op === 'move' && b.op === 'move' && a.block_id === b.block_id) {
    return aFirst ? [[a], []] : [[], [b]]
  }
  return [[adjustSiblingIndex(a, b, aFirst)], [adjustSiblingIndex(b, a, !aFirst)]]
}

const expandAtomicOps = (ops: ReadonlyArray<BlockOp>): BlockOp[] => {
  const out: BlockOp[] = []
  for (const op of ops) {
    if (op.op === 'splice' && op.del > 0 && op.ins !== '') {
      out.push({ op: 'splice', block_id: op.block_id, at: op.at, del: op.del, ins: '' })
      out.push({ op: 'splice', block_id: op.block_id, at: op.at, del: 0, ins: op.ins })
      continue
    }
    out.push(op)
  }
  return out
}

const transformOpOverPieces = (
  c: BlockOp,
  pieces: ReadonlyArray<BlockOp>,
  aFirst: boolean,
): [BlockOp[], BlockOp[]] => {
  let cAfter: BlockOp[] = [c]
  const piecesAfter: BlockOp[] = []
  for (const p of pieces) {
    let ps: BlockOp[] = [p]
    const nextC: BlockOp[] = []
    for (const x of cAfter) {
      if (ps.length === 1) {
        const [afterX, nextPs] = transformOpPair(x, ps[0]!, aFirst)
        nextC.push(...afterX)
        ps = nextPs
      } else {
        const [afterX, nextPs] = transformOpSeq([x], ps, aFirst)
        nextC.push(...afterX)
        ps = nextPs
      }
    }
    cAfter = nextC
    piecesAfter.push(...ps)
  }
  return [cAfter, piecesAfter]
}

const transformOpSeq = (
  aInit: ReadonlyArray<BlockOp>,
  b: ReadonlyArray<BlockOp>,
  aFirst: boolean,
): [BlockOp[], BlockOp[]] => {
  let a: BlockOp[] = [...aInit]
  const bOut: BlockOp[] = []
  for (const bs of b) {
    let pieces: BlockOp[] = [bs]
    const nextA: BlockOp[] = []
    for (const asItem of a) {
      const [afterA, rem] = transformOpOverPieces(asItem, pieces, aFirst)
      nextA.push(...afterA)
      pieces = rem
    }
    a = nextA
    bOut.push(...pieces)
  }
  return [a, bOut]
}

export const transformBlockOps = (
  clientOps: ReadonlyArray<BlockOp>,
  serverOps: ReadonlyArray<BlockOp>,
  clientFirst: boolean,
): BlockOp[] => {
  const [aAfter] = transformOpSeq(expandAtomicOps(clientOps), expandAtomicOps(serverOps), clientFirst)
  return aAfter
}
