import {
  ATTN_DOC_SCHEMA_VERSION,
  type AttnDoc,
  type Block,
  decodeBlock,
  decodeMark,
  type JsonValue,
  type Mark,
  marshalAttnDocCanonical,
  type Run,
} from './codec'
import { utf8ToUtf16Offset } from './offsets'

type OldKidTexts = Readonly<Record<string, string>>

export type BlockOp =
  | { readonly op: 'insert'; readonly parent_id: string; readonly index: number; readonly block: Block }
  | {
      readonly op: 'delete'
      readonly block_id: string
      readonly parent_id?: string
      readonly index?: number
      readonly deleted_ids?: ReadonlyArray<string>
      readonly split_off?: ReadonlyArray<string>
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
      readonly old_texts?: OldKidTexts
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
      readonly parent_id?: string
      readonly index?: number
      readonly target_type?: string
      readonly target_len?: number
      readonly target_mark_tags?: ReadonlyArray<string>
      readonly target_kids_len?: number
      readonly source?: Block
    }

type DeleteOp = Extract<BlockOp, { op: 'delete' }>
type SplitOp = Extract<BlockOp, { op: 'split' }>
type MoveOp = Extract<BlockOp, { op: 'move' }>
type ReplaceOp = Extract<BlockOp, { op: 'replace' }>
type InlineOp = Extract<BlockOp, { op: 'splice' | 'format' | 'split' }>
type JoinOp = Extract<BlockOp, { op: 'join' }>
type CommittedJoin = Required<Extract<BlockOp, { op: 'join' }>>

// Apply clamps an index to the number of blocks. A document has at most one block per byte.
const DOCUMENT_END = 2 ** 30

const encoder = new TextEncoder()
const utf8ByteLength = (s: string): number => encoder.encode(s).byteLength

const decodeOldKidTexts = (raw: unknown): OldKidTexts =>
  typeof raw === 'object' && raw !== null && !Array.isArray(raw)
    ? Object.fromEntries(
        Object.entries(raw).filter((entry): entry is [string, string] => typeof entry[1] === 'string'),
      )
    : {}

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
        old_texts: decodeOldKidTexts(obj['old_texts']),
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
    case 'join': {
      const source = obj['source']
      return {
        op: 'join',
        target_id: str('target_id'),
        source_id: str('source_id'),
        parent_id: str('parent_id'),
        index: num('index'),
        target_type: str('target_type'),
        target_len: num('target_len'),
        target_mark_tags: strArr('target_mark_tags'),
        target_kids_len: num('target_kids_len'),
        ...(source !== undefined && source !== null ? { source: decodeBlock(source) } : {}),
      }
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

const findBlock = <B extends { readonly id: string; readonly kids?: ReadonlyArray<B> }>(
  blocks: ReadonlyArray<B>,
  id: string,
): B | undefined => {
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
        const oldTexts = rewrittenKidTexts(oldBlock.kids ?? [], repl.kids ?? [])
        list[slot.index] = repl
        committed.push({
          ...op,
          block: cloneBlock(repl),
          deleted_ids: deletedIds,
          old_text: oldText,
          old_texts: oldTexts,
        })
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
        const slot = findSlot(blocks, '', op.source_id)!
        const rec: CommittedJoin = {
          ...op,
          parent_id: slot.parentId,
          index: slot.index,
          target_type: target.t,
          target_len: utf8ByteLength(runsPlainText(target.c)),
          target_mark_tags: distinctMarkTags(target.c),
          target_kids_len: target.kids?.length ?? 0,
          source: cloneBlock(source),
        }
        const removed = removeBlock(blocks, op.source_id)!
        const combined = coalesceRuns([...(target.c ?? []), ...(removed.c ?? [])])
        if (combined.length > 0) target.c = combined
        else delete target.c
        if (removed.kids && removed.kids.length > 0) {
          target.kids = [...(target.kids ?? []), ...removed.kids]
        }
        committed.push(rec)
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
    case 'delete':
    case 'move':
    case 'split':
      return op.block_id === blockId || op.parent_id === blockId
    case 'join':
      return op.target_id === blockId || op.source_id === blockId || op.parent_id === blockId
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
  'quote',
  'callout',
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

const dropInlineAgainstReplace = (
  inlineOp: Extract<BlockOp, { op: 'splice' | 'format' | 'split' }>,
  repl: Extract<BlockOp, { op: 'replace' }>,
): [BlockOp[], BlockOp[]] => {
  if (
    inlineOp.op === 'split' &&
    inlineOp.new_id !== '' &&
    !(repl.deleted_ids ?? []).includes(inlineOp.new_id)
  ) {
    return [[], [{ ...repl, deleted_ids: [...(repl.deleted_ids ?? []), inlineOp.new_id] }]]
  }
  return [[], [repl]]
}

const blockTexts = (blocks: ReadonlyArray<Block>, out = new Map<string, string>()): Map<string, string> => {
  for (const b of blocks) {
    out.set(b.id, runsPlainText(b.c))
    blockTexts(b.kids ?? [], out)
  }
  return out
}

const rewrittenKidTexts = (before: ReadonlyArray<Block>, after: ReadonlyArray<Block>): OldKidTexts => {
  const old = blockTexts(before)
  const rewritten: Array<[string, string]> = []
  for (const [id, text] of blockTexts(after)) {
    const was = old.get(id)
    if (was !== undefined && was !== text) rewritten.push([id, was])
  }
  return Object.fromEntries(rewritten)
}

const oldKidText = (oldTexts: OldKidTexts, kid: Block): string =>
  Object.hasOwn(oldTexts, kid.id) ? oldTexts[kid.id]! : runsPlainText(kid.c)

const withOldKidTexts = (oldTexts: OldKidTexts, more: Iterable<readonly [string, string]>): OldKidTexts =>
  Object.fromEntries([...Object.entries(oldTexts), ...more])

const holdsParent = (repl: ReplaceOp, parentId: string): boolean =>
  parentId === repl.block_id || (parentId !== '' && findBlock(repl.block.kids ?? [], parentId) !== undefined)

const staysInsideReplace = (c: BlockOp, repl: ReplaceOp): boolean => {
  const keeps = (id: string): boolean => id !== '' && findBlock(repl.block.kids ?? [], id) !== undefined
  switch (c.op) {
    case 'insert':
      return holdsParent(repl, c.parent_id)
    case 'move':
      return keeps(c.block_id)
    case 'join':
      return keeps(c.target_id) && c.source_id !== repl.block_id
    default:
      return keeps(c.block_id)
  }
}

const transformOpInsideReplace = (
  c: BlockOp,
  repl: ReplaceOp,
  cFirst: boolean,
): [BlockOp[], BlockOp[]] | undefined => {
  if (!staysInsideReplace(c, repl)) return undefined
  if (c.op === 'splice' || c.op === 'format' || c.op === 'split') {
    return transformInlineInsideReplace(c, repl, cFirst)
  }
  if (c.op === 'move' && !holdsParent(repl, c.parent_id)) return transformMoveOutOfReplace(c, repl)
  const blocks: Block[] = [{ ...repl.block, id: repl.block_id }]
  const outsideJoin =
    c.op === 'join' && findBlock(repl.block.kids ?? [], c.source_id) === undefined
      ? committedJoin(c)
      : undefined
  if (outsideJoin) blocks.push(outsideJoin.source)
  let after: ReturnType<typeof applyBlockOps>
  try {
    after = applyBlockOps({ v: ATTN_DOC_SCHEMA_VERSION, blocks }, [c])
  } catch {
    return undefined
  }
  let oldTexts = repl.old_texts ?? {}
  let committed = after.committed[0]!
  if (outsideJoin) {
    committed = {
      ...(committed as CommittedJoin),
      parent_id: outsideJoin.parent_id,
      index: outsideJoin.index,
    }
  }
  if (
    (c.op === 'delete' || c.op === 'replace') &&
    (committed.op === 'delete' || committed.op === 'replace')
  ) {
    const gone = (c.deleted_ids ?? []).filter((id) => !findBlock(after.doc.blocks, id))
    committed = {
      ...committed,
      deleted_ids: unionDistinctStrings(committed.deleted_ids ?? [], gone),
    }
  }
  if (c.op === 'join') {
    const joined =
      oldKidText(oldTexts, findBlock(blocks, c.target_id)!) +
      oldKidText(oldTexts, findBlock(blocks, c.source_id)!)
    oldTexts = withOldKidTexts(oldTexts, [[c.target_id, joined]])
  } else if (committed.op === 'replace') {
    oldTexts = withOldKidTexts(oldTexts, blockTexts([committed.block]))
  }
  return [[committed], [{ ...repl, block: after.doc.blocks[0]!, old_texts: oldTexts }]]
}

const transformMoveOutOfReplace = (mv: MoveOp, repl: ReplaceOp): [BlockOp[], BlockOp[]] => {
  const root = cloneBlock(repl.block)
  const { parentId, index } = findSlot(root.kids!, repl.block_id, mv.block_id)!
  const moved = removeBlock(root.kids!, mv.block_id)!
  const oldText = oldKidText(repl.old_texts ?? {}, moved)
  return [
    [{ ...mv, from_parent_id: parentId, from_index: index }],
    [
      { ...repl, block: root },
      { ...repl, block_id: moved.id, block: moved, old_text: oldText },
    ],
  ]
}

const movesIntoReplace = (mv: MoveOp, repl: ReplaceOp): boolean => {
  const inside = (id: string): boolean =>
    idInDeleted(id, repl.block_id, repl.deleted_ids) || holdsParent(repl, id)
  return inside(mv.parent_id) && !inside(mv.block_id)
}

const moveTo = (blockId: string, parentId: string, index: number): BlockOp => ({
  op: 'move',
  block_id: blockId,
  parent_id: parentId,
  index,
})

const moveFrom = (mv: MoveOp, earlier: MoveOp): BlockOp => ({
  ...mv,
  from_parent_id: earlier.parent_id,
  from_index: earlier.index,
})

const evacuateMove = (mv: MoveOp, parentId: string, index: number): [BlockOp[], BlockOp] => {
  if (mv.from_index !== undefined) {
    return [[], moveTo(mv.block_id, mv.from_parent_id ?? '', mv.from_index)]
  }
  const evacuate = moveTo(mv.block_id, parentId, index)
  return [[evacuate], evacuate]
}

const transformMoveIntoReplace = (mv: MoveOp, repl: ReplaceOp): [BlockOp[], BlockOp[]] => {
  const parent = findBlock([{ ...repl.block, id: repl.block_id }], mv.parent_id)
  if (!parent || !holdsParagraphs(parent.t)) {
    const [mvAfter, moveBack] = evacuateMove(mv, '', DOCUMENT_END)
    return [mvAfter, [moveBack, repl]]
  }
  const stepAside = moveTo(mv.block_id, '', DOCUMENT_END)
  const putBack = moveTo(mv.block_id, mv.parent_id, mv.index)
  return [[mv], [stepAside, repl, putBack]]
}

const holdsParagraphs = (parentType: string): boolean => {
  try {
    validateChildPlacement(parentType, 'p')
    return true
  } catch {
    return false
  }
}

const splitAfterMove = (split: SplitOp, mv: MoveOp): BlockOp => ({
  ...split,
  parent_id: mv.parent_id,
  index: mv.index + 1,
})

const moveBothHalves = (mv: MoveOp, split: SplitOp): BlockOp[] => [
  adjustSiblingIndex(mv, split, false),
  {
    op: 'move',
    block_id: split.new_id,
    parent_id: mv.parent_id,
    index: mv.index + 1,
    from_parent_id: split.parent_id ?? '',
    from_index: split.index ?? 0,
  },
]

const transformInlineInsideReplace = (
  c: InlineOp,
  repl: ReplaceOp,
  cFirst: boolean,
): [BlockOp[], BlockOp[]] => {
  const root = cloneBlock(repl.block)
  const { parentId, index } = findSlot(root.kids!, '', c.block_id)!
  const siblings = parentId === '' ? root.kids! : findBlock(root.kids!, parentId)!.kids!
  const kid = siblings[index]!
  const deletedIds = repl.deleted_ids ?? []
  const [cAfter, kidAfter] = transformInlineVsReplace(
    c,
    {
      op: 'replace',
      block_id: kid.id,
      block: kid,
      deleted_ids: deletedIds,
      old_text: oldKidText(repl.old_texts ?? {}, kid),
    },
    cFirst,
  )
  let deletedAfter = deletedIds
  const oldTexts: Array<readonly [string, string]> = []
  for (const op of kidAfter) {
    if (op.op !== 'replace') continue
    if (op.block_id === kid.id) {
      siblings[index] = cloneBlock(op.block)
      deletedAfter = op.deleted_ids ?? []
    } else {
      siblings.splice(index + 1, 0, cloneBlock(op.block))
    }
    oldTexts.push([op.block_id, op.old_text ?? ''])
  }
  const next: ReplaceOp = {
    ...repl,
    block: root,
    deleted_ids: deletedAfter,
    old_texts: withOldKidTexts(repl.old_texts ?? {}, oldTexts),
  }
  return [cAfter, [next]]
}

const transformInlineVsReplace = (
  inlineOp: Extract<BlockOp, { op: 'splice' | 'format' | 'split' }>,
  repl: Extract<BlockOp, { op: 'replace' }>,
  inlineFirst: boolean,
): [BlockOp[], BlockOp[]] => {
  if (repl.old_text === undefined) {
    return dropInlineAgainstReplace(inlineOp, repl)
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
          return dropInlineAgainstReplace(inlineOp, repl)
        }
        splitAtU16 = utf8ToUtf16Offset(oldText, inlineOp.at)
        break
    }
  } catch {
    return dropInlineAgainstReplace(inlineOp, repl)
  }

  const newText = runsPlainText(repl.block.c)
  const diffOps = diffReplaceTextSplices(repl.block_id, oldText, newText)
  let [rebasedInline] = transformOpSeq([inlineOp], diffOps, inlineFirst)
  if (!supportsInlineTextBlockType(repl.block.t)) {
    rebasedInline = inlineOp.op === 'split' ? [{ ...inlineOp, at: utf8ByteLength(newText) }] : []
  }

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
        return dropInlineAgainstReplace(inlineOp, repl)
      }
      const sp = rebasedInline[0]!
      let leftRuns: Run[]
      let rightRuns: Run[]
      try {
        ;[leftRuns, rightRuns] = splitRunsAt(repl.block.c ?? [], sp.at)
      } catch {
        return dropInlineAgainstReplace(inlineOp, repl)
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
      return [rebasedInline, [rightRepl, leftRepl]]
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

const distinctMarkTags = (runs: ReadonlyArray<Run> | undefined): string[] => {
  const seen = new Set<string>()
  for (const r of runs ?? []) {
    for (const m of r.marks) {
      if (m.tag) seen.add(m.tag)
    }
  }
  return [...seen].sort()
}

const unionDistinctStrings = (
  a: ReadonlyArray<string> | undefined,
  b: ReadonlyArray<string> | undefined,
): string[] => {
  const seen = new Set<string>()
  for (const s of a ?? []) {
    if (s) seen.add(s)
  }
  for (const s of b ?? []) {
    if (s) seen.add(s)
  }
  return [...seen].sort()
}

const runsEqual = (a: ReadonlyArray<Run> | undefined, b: ReadonlyArray<Run> | undefined): boolean => {
  const ra = a ?? []
  const rb = b ?? []
  if (ra.length !== rb.length) return false
  for (let i = 0; i < ra.length; i++) {
    if (ra[i]!.text !== rb[i]!.text || !marksEqual(ra[i]!.marks, rb[i]!.marks)) return false
  }
  return true
}

const blocksSliceEqual = (
  a: ReadonlyArray<Block> | undefined,
  b: ReadonlyArray<Block> | undefined,
): boolean => {
  const ba = a ?? []
  const bb = b ?? []
  if (ba.length !== bb.length) return false
  if (ba.length === 0) return true
  return (
    marshalAttnDocCanonical({ v: ATTN_DOC_SCHEMA_VERSION, blocks: ba }) ===
    marshalAttnDocCanonical({ v: ATTN_DOC_SCHEMA_VERSION, blocks: bb })
  )
}

const removes = (op: BlockOp, id: string): boolean => {
  if (op.op === 'delete') {
    return idInDeleted(id, op.block_id, op.deleted_ids) || (op.split_off ?? []).includes(id)
  }
  return op.op === 'replace' && (op.deleted_ids ?? []).includes(id)
}

const removesOneSideOfJoin = (removal: BlockOp, j: JoinOp): boolean => {
  const target = removes(removal, j.target_id)
  const source = removes(removal, j.source_id)
  return source !== target && (source || removal.op === 'delete')
}

const deleteAfterDropping = (del: DeleteOp, dropped: BlockOp): BlockOp =>
  dropped.op === 'split' ? { ...del, split_off: [...(del.split_off ?? []), dropped.new_id] } : del

const removalAfterJoin = (removal: BlockOp, join: JoinOp): BlockOp[] => {
  if (join.source === undefined) return [removal]
  const j = committedJoin(join)
  if (!removes(removal, j.source_id)) return [...separateJoinSource(j), removal]
  const out = [...spliceJoinedText(j, ''), ...deleteJoinedKids(j)]
  return removal.op === 'delete' && removal.block_id === j.source_id ? out : [...out, removal]
}

const separateJoinSource = (j: CommittedJoin): BlockOp[] => {
  const { attrs, extra } = j.source
  const holdsMore = Object.keys(attrs ?? {}).length > 0 || Object.keys(extra ?? {}).length > 0
  const restore: BlockOp = {
    op: 'replace',
    block_id: j.source_id,
    block: j.source,
    deleted_ids: [],
    old_text: runsPlainText(j.source.c),
  }
  return [
    { op: 'split', block_id: j.target_id, at: j.target_len, new_id: j.source_id, new_type: j.source.t },
    ...movesUnder(j.source.kids ?? [], j.source_id),
    ...(holdsMore ? [restore] : []),
    { op: 'move', block_id: j.source_id, parent_id: j.parent_id, index: j.index },
  ]
}

const movesUnder = (kids: ReadonlyArray<Block>, parentId: string): BlockOp[] =>
  kids.map((kid, index) => ({ op: 'move', block_id: kid.id, parent_id: parentId, index }))

const holdsNothing = (b: Block): boolean =>
  supportsInlineTextBlockType(b.t) && runsPlainText(b.c) === '' && (b.kids ?? []).length === 0

const joinHolds = (targetType: string, source: Block): boolean => {
  if (!supportsInlineTextBlockType(targetType) || !supportsInlineTextBlockType(source.t)) return false
  try {
    for (const kid of source.kids ?? []) validateChildPlacement(targetType, kid.t)
    return true
  } catch {
    return false
  }
}

const mergeJoinSource = (target: Block, source: Block): Block => {
  const merged = cloneBlock(target)
  const src = cloneBlock(source)
  const runs = coalesceRuns([...(merged.c ?? []), ...(src.c ?? [])])
  const kids = [...(merged.kids ?? []), ...(src.kids ?? [])]
  if (runs.length > 0) merged.c = runs
  if (kids.length > 0) merged.kids = kids
  return merged
}

const joinAfterJoin = (c: CommittedJoin, j: CommittedJoin): BlockOp[] => {
  if (c.source_id === j.source_id) return []
  let next = c
  if (c.target_id === j.source_id) {
    next = {
      ...next,
      target_id: j.target_id,
      target_type: j.target_type,
      target_len: c.target_len + j.target_len,
      target_kids_len: c.target_kids_len + j.target_kids_len,
      target_mark_tags: unionDistinctStrings(c.target_mark_tags, j.target_mark_tags),
    }
  }
  const source =
    c.source_id === j.target_id ? mergeJoinSource(c.source, j.source) : sourceAfterOp(c.source, j)
  return [{ ...next, source, ...slotAgainstJoin(c.parent_id, c.index, j) }]
}

const insertJoinSource = (j: CommittedJoin, source: Block): BlockOp => ({
  op: 'insert',
  parent_id: j.parent_id,
  index: j.index,
  block: cloneBlock(source),
})

const spliceJoinedText = (j: CommittedJoin, newText: string): BlockOp[] =>
  diffReplaceTextSplices(j.target_id, runsPlainText(j.source.c), newText).map((sp) =>
    sp.op === 'splice' ? { ...sp, at: sp.at + j.target_len } : sp,
  )

const deleteJoinedKids = (j: CommittedJoin): BlockOp[] =>
  (j.source.kids ?? []).map((kid) => ({
    op: 'delete',
    block_id: kid.id,
    parent_id: j.target_id,
    index: j.target_kids_len,
    deleted_ids: collectOrderedIds([cloneBlock(kid)]),
  }))

const rewriteJoinedRuns = (j: CommittedJoin, runs: ReadonlyArray<Run>): BlockOp[] => {
  if (runsEqual(j.source.c, runs)) return []
  const newText = runsPlainText(runs)
  const out = spliceJoinedText(j, newText)
  if (newText === '') return out
  for (const tag of unionDistinctStrings(distinctMarkTags(j.source.c), j.target_mark_tags)) {
    out.push({
      op: 'format',
      block_id: j.target_id,
      start: j.target_len,
      end: j.target_len + utf8ByteLength(newText),
      mark: { tag, args: [] },
      mode: 'remove',
    })
  }
  let at = j.target_len
  for (const run of runs) {
    const end = at + utf8ByteLength(run.text)
    for (const mark of run.marks) {
      out.push({ op: 'format', block_id: j.target_id, start: at, end, mark, mode: 'add' })
    }
    at = end
  }
  return out
}

const transformReplaceVsJoinTarget = (
  c: Extract<BlockOp, { op: 'replace' }>,
  j: CommittedJoin,
): [BlockOp[], BlockOp[]] => {
  const repl = c.old_text === undefined ? c : { ...c, old_text: c.old_text + runsPlainText(j.source.c) }
  if (!joinHolds(c.block.t, j.source)) {
    if (holdsNothing(j.source)) {
      const del: BlockOp = {
        op: 'delete',
        block_id: j.source_id,
        parent_id: j.parent_id,
        index: j.index,
        deleted_ids: [j.source_id],
      }
      return [[repl], [del]]
    }
    const deletedIds = [...(c.deleted_ids ?? []), ...collectOrderedIds(cloneBlock(j.source).kids ?? [])]
    return [[{ ...repl, deleted_ids: deletedIds }, insertJoinSource(j, j.source)], []]
  }
  const join: CommittedJoin = {
    ...j,
    target_type: c.block.t,
    target_len: utf8ByteLength(runsPlainText(c.block.c)),
    target_mark_tags: distinctMarkTags(c.block.c),
    target_kids_len: c.block.kids?.length ?? 0,
  }
  return [[{ ...repl, block: mergeJoinSource(c.block, j.source) }], [join]]
}

const transformReplaceVsJoinSource = (block: Block, j: CommittedJoin): [BlockOp[], BlockOp[]] => {
  const source: Block = { ...cloneBlock(block), id: j.source_id }
  if (!joinHolds(j.target_type, source)) {
    return [[...spliceJoinedText(j, ''), ...deleteJoinedKids(j), insertJoinSource(j, source)], []]
  }
  const out = rewriteJoinedRuns(j, source.c ?? [])
  if (!blocksSliceEqual(j.source.kids, source.kids)) {
    out.push(...deleteJoinedKids(j))
    for (const [i, kid] of (source.kids ?? []).entries()) {
      out.push({ op: 'insert', parent_id: j.target_id, index: j.target_kids_len + i, block: kid })
    }
  }
  return [out, [{ ...j, source }]]
}

const transformSplitVsJoinTarget = (
  c: Extract<BlockOp, { op: 'split' }>,
  j: CommittedJoin,
): [BlockOp[], BlockOp[]] => {
  const moves = movesUnder(j.source.kids ?? [], c.new_id)
  const join: CommittedJoin = {
    ...j,
    index: shiftedIndex(j.parent_id, j.index, c, false),
    target_id: c.new_id,
    target_type: c.new_type ?? '',
    target_len: Math.max(0, j.target_len - c.at),
    target_kids_len: 0,
  }
  return [[c, ...moves], [join]]
}

const joinAfterOp = (join: CommittedJoin, c: BlockOp): CommittedJoin => {
  const j = { ...join, index: shiftedIndex(join.parent_id, join.index, c, false) }
  if (c.op === 'splice' && c.block_id === j.target_id) {
    j.target_len = Math.max(0, j.target_len - c.del + utf8ByteLength(c.ins))
  } else if (c.op === 'format' && c.block_id === j.target_id && c.mode === 'add') {
    j.target_mark_tags = unionDistinctStrings(j.target_mark_tags, [c.mark.tag])
  } else if (c.op === 'insert' && c.parent_id === j.target_id) {
    j.target_kids_len += 1
  } else if (c.op === 'delete' && c.parent_id === j.target_id) {
    j.target_kids_len = Math.max(0, j.target_kids_len - 1)
  } else if (c.op === 'move') {
    if (c.from_parent_id === j.target_id) j.target_kids_len = Math.max(0, j.target_kids_len - 1)
    if (c.parent_id === j.target_id) j.target_kids_len += 1
    if (c.block_id === j.source_id) return { ...j, parent_id: c.parent_id, index: c.index }
  }
  return { ...j, source: sourceAfterOp(j.source, c) }
}

const sourceAfterOp = (source: Block, c: BlockOp): Block => {
  const blocks = [cloneBlock(source)]
  const touches = (id: string): boolean => id !== '' && findBlock(blocks, id) !== undefined
  const blockId = c.op === 'join' ? c.target_id : c.op === 'insert' ? '' : c.block_id
  const parentId = c.op === 'insert' || c.op === 'move' ? c.parent_id : ''
  if (!touches(blockId) && !touches(parentId)) return source
  if (c.op === 'move' && !touches(parentId)) {
    removeBlock(blocks, blockId)
    return findBlock(blocks, source.id) ?? source
  }
  try {
    const next = applyBlockOps({ v: ATTN_DOC_SCHEMA_VERSION, blocks }, [c]).doc
    return next.blocks.find((b) => b.id === source.id) ?? source
  } catch {
    return source
  }
}

const transformOpVsJoin = (c: BlockOp, join: Extract<BlockOp, { op: 'join' }>): [BlockOp[], BlockOp[]] => {
  const j = committedJoin(join)
  if (c.op === 'join') {
    const cj = committedJoin(c)
    return [joinAfterJoin(cj, j), joinAfterJoin(j, cj)]
  }
  if (c.op === 'replace' && c.block_id === j.target_id) return transformReplaceVsJoinTarget(c, j)
  if (c.op === 'replace' && c.block_id === j.source_id) return transformReplaceVsJoinSource(c.block, j)
  if (c.op === 'split' && c.block_id === j.target_id) return transformSplitVsJoinTarget(c, j)
  return [transformOpAgainstJoin(c, j), [joinAfterOp(j, c)]]
}

const committedJoin = (join: Extract<BlockOp, { op: 'join' }>): CommittedJoin => ({
  parent_id: '',
  index: 0,
  target_type: '',
  target_len: 0,
  target_mark_tags: [],
  target_kids_len: 0,
  source: { id: join.source_id, t: 'p' },
  ...join,
})

const transformOpAgainstJoin = (c: BlockOp, j: CommittedJoin): BlockOp[] => {
  switch (c.op) {
    case 'splice':
    case 'split':
      if (c.block_id !== j.source_id) return [c]
      return [{ ...c, block_id: j.target_id, at: c.at + j.target_len }]
    case 'format':
      if (c.block_id !== j.source_id) return [c]
      return [{ ...c, block_id: j.target_id, start: c.start + j.target_len, end: c.end + j.target_len }]
    case 'delete':
    case 'set_attr':
      return c.block_id === j.source_id ? [] : [c]
    case 'insert':
    case 'move':
      if (c.op === 'move' && c.block_id === j.source_id) return []
      return [{ ...c, ...slotAgainstJoin(c.parent_id, c.index, j) }]
    default:
      return [c]
  }
}

const slotAgainstJoin = (
  parentId: string,
  index: number,
  j: CommittedJoin,
): { readonly parent_id: string; readonly index: number } =>
  parentId === j.source_id
    ? { parent_id: j.target_id, index: index + j.target_kids_len }
    : { parent_id: parentId, index: shiftedIndex(parentId, index, j, false) }

const adjustSiblingIndex = (c: BlockOp, s: BlockOp, cFirst: boolean): BlockOp =>
  c.op === 'insert' || c.op === 'move' ? { ...c, index: shiftedIndex(c.parent_id, c.index, s, cFirst) } : c

const shiftedIndex = (parentId: string, index: number, s: BlockOp, cFirst: boolean): number => {
  if (s.op !== 'insert' && s.op !== 'split' && s.op !== 'delete' && s.op !== 'join') return index
  if ((s.parent_id ?? '') !== parentId) return index
  const at = s.index ?? 0
  if (s.op === 'insert') return at < index || (at === index && !cFirst) ? index + 1 : index
  if (s.op === 'split') return at <= index ? index + 1 : index
  return at < index ? index - 1 : index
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
    const [aAfter, evacuate] = evacuateMove(a, b.parent_id ?? '', b.index ?? 0)
    return [aAfter, [evacuate, b]]
  }
  if (
    a.op === 'delete' &&
    b.op === 'move' &&
    !idInDeleted(b.block_id, a.block_id, a.deleted_ids) &&
    idInDeleted(b.parent_id, a.block_id, a.deleted_ids)
  ) {
    const [bAfter, evacuate] = evacuateMove(b, a.parent_id ?? '', a.index ?? 0)
    return [[evacuate, a], bAfter]
  }
  if (a.op === 'move' && b.op === 'replace' && movesIntoReplace(a, b)) return transformMoveIntoReplace(a, b)
  if (a.op === 'replace' && b.op === 'move' && movesIntoReplace(b, a)) {
    const [bAfter, aAfter] = transformMoveIntoReplace(b, a)
    return [aAfter, bAfter]
  }
  if (a.op === 'join' && removesOneSideOfJoin(b, a)) return [[], removalAfterJoin(b, a)]
  if (b.op === 'join' && removesOneSideOfJoin(a, b)) return [removalAfterJoin(a, b), []]
  if (b.op === 'delete' && opTargetsAny(a, b.block_id, b.deleted_ids))
    return [[], [deleteAfterDropping(b, a)]]
  if (a.op === 'delete' && opTargetsAny(b, a.block_id, a.deleted_ids))
    return [[deleteAfterDropping(a, b)], []]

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
  if (b.op === 'replace') {
    const inside = transformOpInsideReplace(a, b, aFirst)
    if (inside) return inside
  }
  if (a.op === 'replace') {
    const inside = transformOpInsideReplace(b, a, !aFirst)
    if (inside) return [inside[1], inside[0]]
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
  if (b.op === 'join') return transformOpVsJoin(a, b)
  if (a.op === 'join') {
    const [bAfter, aAfter] = transformOpVsJoin(b, a)
    return [aAfter, bAfter]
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
    return aFirst ? [[moveFrom(a, b)], []] : [[], [moveFrom(b, a)]]
  }
  if (a.op === 'move' && b.op === 'split' && a.block_id === b.block_id)
    return [moveBothHalves(a, b), [splitAfterMove(b, a)]]
  if (a.op === 'split' && b.op === 'move' && a.block_id === b.block_id)
    return [[splitAfterMove(a, b)], moveBothHalves(b, a)]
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
