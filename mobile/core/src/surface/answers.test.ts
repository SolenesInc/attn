import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import {
  checkedIn,
  checking,
  drafted,
  emptyDraft,
  picking,
  refusalOf,
  sendOf,
  stepping,
  takesDrop,
  typing,
  type Draft,
} from './answers'
import { treeOf } from './tree'

type Does =
  | { readonly type: readonly [string, string] }
  | { readonly retype: readonly [string, string] }
  | { readonly refuses: Readonly<Record<string, string>> }
  | { readonly pick: readonly [string, string] }
  | { readonly check: string }
  | { readonly press: string }
  | { readonly submit: string }
  | { readonly keep: string }
  | { readonly skip: string }
  | { readonly jump: readonly [string, number] }

type Example = {
  readonly name: string
  readonly nodes: Readonly<Record<string, unknown>>
  readonly does: ReadonlyArray<Does>
  readonly sends: { readonly node_id: string; readonly action: string; readonly args: unknown }
}

const examples = JSON.parse(
  readFileSync(new URL('../../../../internal/surface/testdata/answers.json', import.meta.url), 'utf8'),
) as ReadonlyArray<Example>

describe('the answers a surface sends, which the desktop sends too', () => {
  it.each(examples)('$name', ({ nodes, does, sends }) => {
    const tree = treeOf(nodes)
    const node = (id: string) => tree.at.get(id)!.node
    let draft: Draft = emptyDraft
    let sent: ReturnType<typeof sendOf> = null
    const last = { refused: null as ReturnType<typeof refusalOf> }
    const send = (id: string, on: 'press' | 'submit') => {
      const refused = refusalOf(tree, draft, id, { on })
      last.refused = refused
      if (refused !== null) draft = drafted(draft, refused.change)
      sent = refused === null ? sendOf(tree, draft, id, { on }) : null
    }
    const change = (made: Draft) => (draft = drafted(draft, made))
    for (const act of does) {
      if ('type' in act) change(typing(...act.type))
      else if ('retype' in act) change(typing(...act.retype))
      else if ('refuses' in act) expect(last.refused?.reasons).toEqual(act.refuses)
      else if ('pick' in act) change(picking(draft, node(act.pick[0]), act.pick[1]))
      else if ('check' in act) change(checking(act.check, !checkedIn(draft, node(act.check))))
      else if ('keep' in act) change(stepping(draft, node(act.keep), { to: 'next', verdict: 'kept' }))
      else if ('skip' in act) change(stepping(draft, node(act.skip), { to: 'next', verdict: 'skipped' }))
      else if ('jump' in act) change(stepping(draft, node(act.jump[0]), { to: 'item', index: act.jump[1] }))
      else if ('press' in act) send(act.press, 'press')
      else send(act.submit, 'submit')
    }
    expect({ node_id: sent!.nodeId, action: sent!.action, args: sent!.args }).toEqual(sends)
  })
})

const board = treeOf({
  todo: { k: 'col', p: { drop: 'move' }, parent: '', at: 'a' },
  done: { k: 'col', p: { drop: 'move' }, parent: '', at: 'b' },
  one: { k: 'card', p: { drag: true }, parent: 'todo', at: 'a' },
  two: { k: 'card', p: { drag: true }, parent: 'todo', at: 'b' },
  inside: { k: 'col', p: { drop: 'move' }, parent: 'one', at: 'a' },
  three: { k: 'card', p: { drag: true }, parent: 'done', at: 'a' },
})
describe('a node the person drags', () => {
  it('drops on a node that takes a drop, and never into itself', () => {
    expect(takesDrop(board, 'done', 'one')).toBe(true)
    expect(takesDrop(board, 'three', 'one')).toBe(false)
    expect(takesDrop(board, 'inside', 'one')).toBe(false)
  })
})
