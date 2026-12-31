import type { Nodes, PhrasingContent, Root, RootContent, Text } from 'mdast'
import { parsedMarkdown, textOf, type Parsed } from './asks/markdown'

/** What a revision did to a part of a plan. */
export type Change = 'old' | 'new'

/** A part of a plan that takes a mark, by its place in the text before the revision and after it. */
export type PlanPart = {
  readonly index: number
  readonly before: number | null
  readonly now: number | null
  readonly isChanged: boolean
}

declare module 'mdast' {
  interface Data {
    change?: Change
    part?: PlanPart
  }
}

/** A part as one text holds it: its source, and the line that it starts on. */
export type PartText = { readonly quote: string; readonly line: number; readonly from: number }

export type RevisedPlan = {
  readonly shown: Parsed
  readonly parts: ReadonlyArray<PlanPart>
  readonly before: ReadonlyArray<PartText>
  readonly now: ReadonlyArray<PartText>
}

/** The YAML above a note's text, and the text. */
export const splitFrontmatter = (text: string): { readonly above: string; readonly body: string } => {
  const found = /^---[ \t]*\r?\n([\s\S]*?)\r?\n---[ \t]*(?:\r?\n|$)/.exec(text)
  return found === null ? { above: '', body: text } : { above: found[1]!, body: text.slice(found[0].length) }
}

const mostCompared = 250_000

type Step<T> =
  | { readonly change: null; readonly old: T; readonly now: T }
  | { readonly change: 'old'; readonly old: T }
  | { readonly change: 'new'; readonly now: T }

const steps = <T>(
  old: ReadonlyArray<T>,
  now: ReadonlyArray<T>,
  same: (a: T, b: T) => boolean,
): ReadonlyArray<Step<T>> => {
  let head = 0
  while (head < old.length && head < now.length && same(old[head]!, now[head]!)) head++
  let tail = 0
  while (
    tail < old.length - head &&
    tail < now.length - head &&
    same(old[old.length - 1 - tail]!, now[now.length - 1 - tail]!)
  )
    tail++
  const kept = (from: number, count: number, shift: number): ReadonlyArray<Step<T>> =>
    Array.from({ length: count }, (_, index) => ({
      change: null,
      old: old[from + index]!,
      now: now[from + index + shift]!,
    }))
  const [a, b] = [old.slice(head, old.length - tail), now.slice(head, now.length - tail)]
  const out: Array<Step<T>> = [...kept(0, head, 0)]
  let [i, j] = [0, 0]
  if (a.length * b.length <= mostCompared) {
    const width = b.length + 1
    const longest = new Uint32Array((a.length + 1) * width)
    for (let row = a.length - 1; row >= 0; row--)
      for (let column = b.length - 1; column >= 0; column--)
        longest[row * width + column] = same(a[row]!, b[column]!)
          ? longest[(row + 1) * width + column + 1]! + 1
          : Math.max(longest[(row + 1) * width + column]!, longest[row * width + column + 1]!)
    while (i < a.length && j < b.length) {
      if (same(a[i]!, b[j]!)) out.push({ change: null, old: a[i++]!, now: b[j++]! })
      else if (longest[(i + 1) * width + j]! >= longest[i * width + j + 1]!)
        out.push({ change: 'old', old: a[i++]! })
      else out.push({ change: 'new', now: b[j++]! })
    }
  }
  while (i < a.length) out.push({ change: 'old', old: a[i++]! })
  while (j < b.length) out.push({ change: 'new', now: b[j++]! })
  return [...out, ...kept(old.length - tail, tail, now.length - old.length)]
}

type Wrapper = Extract<PhrasingContent, { readonly children: ReadonlyArray<PhrasingContent> }>

/** A word, or something inline that changes as a whole, inside the nodes that style it. */
type Piece = {
  readonly inside: ReadonlyArray<Wrapper>
  readonly leaf: PhrasingContent
  readonly key: string
  /** Whether the next piece follows without a space, as a full stop follows a link. */
  readonly isGlued: boolean
}

const withoutPlaces = (node: unknown): string =>
  JSON.stringify(node, (name, value) => (name === 'position' ? undefined : value))

const looseSpace = /\s$/

const nodePieces = (
  nodes: ReadonlyArray<PhrasingContent>,
  inside: ReadonlyArray<Wrapper>,
): ReadonlyArray<Omit<Piece, 'isGlued'>> => {
  const styled = inside.map((wrapper) => withoutPlaces({ ...wrapper, children: undefined })).join()
  return nodes.flatMap((node): ReadonlyArray<Omit<Piece, 'isGlued'>> => {
    if ('children' in node) return nodePieces(node.children, [...inside, node as Wrapper])
    if (node.type !== 'text') return [{ inside, leaf: node, key: styled + withoutPlaces(node) }]
    return (node.value.match(/\S+\s*|\s+/g) ?? []).map((value) => ({
      inside,
      leaf: { type: 'text', value },
      key: `${styled}${value.trim()}`,
    }))
  })
}

const piecesOf = (nodes: ReadonlyArray<PhrasingContent>): ReadonlyArray<Piece> =>
  nodePieces(nodes, []).map((piece, index, all) => {
    const next = all[index + 1]?.leaf
    const isApart =
      next === undefined ||
      (piece.leaf.type === 'text' && looseSpace.test(piece.leaf.value)) ||
      (next.type === 'text' && /^\s/.test(next.value))
    return { ...piece, isGlued: !isApart }
  })

const isWord = ({ leaf }: Piece) => leaf.type === 'text'

const sameInside = (a: Piece, b: Piece) =>
  a.inside.length === b.inside.length && a.inside.every((wrapper, index) => wrapper === b.inside[index])

const joined = (pieces: ReadonlyArray<Piece>): ReadonlyArray<PhrasingContent> => {
  const out: Array<PhrasingContent> = []
  let last: Piece | null = null
  let text: Text | null = null
  for (const piece of pieces) {
    if (last !== null && text !== null && isWord(piece) && sameInside(last, piece)) {
      text.value += (piece.leaf as Text).value
      continue
    }
    const leaf: PhrasingContent = { ...piece.leaf }
    text = leaf.type === 'text' ? leaf : null
    out.push(
      piece.inside.reduceRight<PhrasingContent>(
        (child, wrapper) => ({ ...wrapper, children: [child] }) as PhrasingContent,
        leaf,
      ),
    )
    last = piece
  }
  return out
}

const spaced = (pieces: ReadonlyArray<Piece>, isBeforeNew = false): ReadonlyArray<Piece> => {
  const last = pieces.at(-1)
  if (last === undefined || (last.isGlued && !isBeforeNew)) return pieces
  if (last.leaf.type !== 'text' || looseSpace.test(last.leaf.value)) return pieces
  return [...pieces.slice(0, -1), { ...last, leaf: { ...last.leaf, value: `${last.leaf.value} ` } }]
}

const changedRun = (change: Change, pieces: ReadonlyArray<Piece>): ReadonlyArray<PhrasingContent> =>
  pieces.length === 0 ? [] : [{ type: 'emphasis', data: { change }, children: [...joined(pieces)] }]

const shortestKept = 3

/** The words of both texts in reading order. A word or two that stayed between two changes reads as changed too. */
const changedWords = (
  old: ReadonlyArray<PhrasingContent>,
  now: ReadonlyArray<PhrasingContent>,
): Array<PhrasingContent> => {
  const all = steps(piecesOf(old), piecesOf(now), (a, b) => a.key === b.key)
  const runs: Array<{ readonly isKept: boolean; readonly steps: Array<Step<Piece>> }> = []
  for (const step of all) {
    const isKept = step.change === null
    const run = runs.at(-1)
    if (run?.isKept === isKept) run.steps.push(step)
    else runs.push({ isKept, steps: [step] })
  }
  const out: Array<PhrasingContent> = []
  let [gone, come]: [Array<Piece>, Array<Piece>] = [[], []]
  const flush = (isLast: boolean) => {
    out.push(...changedRun('old', come.length === 0 && isLast ? gone : spaced(gone, come.length > 0)))
    out.push(...changedRun('new', isLast ? come : spaced(come)))
    ;[gone, come] = [[], []]
  }
  runs.forEach((run, index) => {
    const isBetween = index > 0 && index < runs.length - 1
    if (run.isKept && !(isBetween && run.steps.length < shortestKept)) {
      flush(false)
      const kept = run.steps.flatMap((step) => (step.change === 'old' ? [] : [step.now]))
      out.push(...joined(index === runs.length - 1 ? kept : spaced(kept)))
      return
    }
    for (const step of run.steps) {
      if (step.change !== 'new') gone.push(step.old)
      if (step.change !== 'old') come.push(step.now)
    }
  })
  flush(true)
  return out
}

const isPart = (node: Nodes) =>
  node.type === 'paragraph' || node.type === 'heading' || node.type === 'table' || node.type === 'code'

const partsIn = (node: Nodes): ReadonlyArray<Nodes> =>
  isPart(node) ? [node] : 'children' in node ? node.children.flatMap(partsIn) : []

type Block = RootContent & { children?: Array<RootContent> }

const wordsOf = (node: Nodes) =>
  new Set(
    (node.type === 'tableRow' ? node.children.map(textOf).join(' ') : textOf(node))
      .toLowerCase()
      .match(/[\p{L}\p{N}]+/gu) ?? [],
  )

const leastAlike = 0.3

const areAlike = (old: Nodes, now: Nodes): boolean => {
  if (old.type !== now.type) return false
  if (old.type === 'code' && now.type === 'code') return old.lang === now.lang
  if (old.type === 'tableRow' && now.type === 'tableRow' && old.children.length !== now.children.length)
    return false
  if (old.type === 'table' || old.type === 'list') return true
  const [a, b] = [wordsOf(old), wordsOf(now)]
  if (a.size === 0 || b.size === 0) return a.size === b.size
  return [...a].filter((word) => b.has(word)).length / Math.min(a.size, b.size) >= leastAlike
}

const whole = <N extends Nodes>(node: N, change: Change): N => {
  if (node.type === 'paragraph' || node.type === 'heading' || node.type === 'tableCell')
    return {
      ...node,
      children: node.children.length === 0 ? [] : changedRun(change, piecesOf(node.children)),
    }
  const marked = { ...node, data: { ...node.data, change } }
  return 'children' in node
    ? ({ ...marked, children: node.children.map((child) => whole(child, change)) } as N)
    : marked
}

const revised = (before: Root, now: Root) => {
  const parts: Array<PlanPart> = []
  const oldAt = new Map(partsIn(before).map((node, index) => [node, index]))
  const nowAt = new Map(partsIn(now).map((node, index) => [node, index]))

  const placed = <N extends Nodes>(
    shown: N,
    old: Nodes | null,
    next: Nodes | null,
    isChanged: boolean,
  ): N => {
    if (!isPart(shown)) return shown
    const part: PlanPart = {
      index: parts.length,
      before: (old && oldAt.get(old)) ?? null,
      now: (next && nowAt.get(next)) ?? null,
      isChanged,
    }
    parts.push(part)
    return { ...shown, data: { ...shown.data, part } }
  }

  const alone = (node: Block, change: Change): Block => {
    const [old, next] = change === 'old' ? [node, null] : [null, node]
    if (isPart(node)) return placed(whole(node, change), old, next, true)
    return 'children' in node && node.children !== undefined
      ? ({
          ...node,
          data: { ...node.data, change },
          children: node.children.map((child) => alone(child, change)),
        } as Block)
      : whole(node, change)
  }

  const kept = (old: Block, next: Block): Block => {
    if (isPart(next)) return placed(next, old, next, false)
    if (old.children === undefined || next.children === undefined) return next
    return {
      ...next,
      children: next.children.map((child, index) => kept(old.children![index]!, child)),
    } as Block
  }

  const inside = (old: Block, next: Block): ReadonlyArray<Block> => {
    if (next.type === 'code' || old.children === undefined || next.children === undefined)
      return [whole(old, 'old'), placed(whole(next, 'new'), old, next, true)]
    if (next.type === 'paragraph' || next.type === 'heading') {
      const children = changedWords(
        old.children as Array<PhrasingContent>,
        next.children as Array<PhrasingContent>,
      )
      return [placed({ ...next, children } as Block, old, next, true)]
    }
    if (next.type === 'tableRow')
      return [
        {
          ...next,
          children: next.children.map((cell, index) => ({
            ...cell,
            children: changedWords(
              (old.children![index] as Block).children as Array<PhrasingContent>,
              (cell as Block).children as Array<PhrasingContent>,
            ),
          })),
        } as Block,
      ]
    if (next.type === 'table') {
      const rows = blocks(old.children, next.children, (row, change) => whole(row, change))
      return [placed({ ...next, children: rows } as Block, old, next, true)]
    }
    return [{ ...next, children: blocks(old.children, next.children, alone) } as Block]
  }

  const blocks = (
    old: ReadonlyArray<Block>,
    next: ReadonlyArray<Block>,
    lone: (node: Block, change: Change) => Block,
  ): Array<RootContent> => {
    const keys = new Map<Block, string>()
    const keyOf = (node: Block) => {
      const known = keys.get(node) ?? withoutPlaces(node)
      keys.set(node, known)
      return known
    }
    const out: Array<Block> = []
    let [gone, come]: [Array<Block>, Array<Block>] = [[], []]
    const flush = () => {
      let from = 0
      for (const node of come) {
        const match = gone.findIndex((candidate, index) => index >= from && areAlike(candidate, node))
        if (match < 0) {
          out.push(lone(node, 'new'))
          continue
        }
        for (; from < match; from++) out.push(lone(gone[from]!, 'old'))
        out.push(...inside(gone[from++]!, node))
      }
      for (; from < gone.length; from++) out.push(lone(gone[from]!, 'old'))
      ;[gone, come] = [[], []]
    }
    for (const step of steps(old, next, (a, b) => keyOf(a) === keyOf(b))) {
      if (step.change === 'old') gone.push(step.old)
      else if (step.change === 'new') come.push(step.now)
      else {
        flush()
        out.push(kept(step.old, step.now))
      }
    }
    flush()
    return out
  }

  return { root: { ...now, children: blocks(before.children, now.children, alone) }, parts }
}

const textsOf = (body: string, { root }: Parsed): ReadonlyArray<PartText> =>
  partsIn(root).map(({ position }) => {
    const [from, to] = [position?.start.offset ?? 0, position?.end.offset ?? 0]
    return { quote: body.slice(from, to), line: position?.start.line ?? 1, from }
  })

let last: { readonly before: string; readonly now: string; readonly plan: RevisedPlan } | null = null

/** The plan as it is now, with what changed since `before` written into its words and blocks. */
export const revisedPlan = (before: string, now: string): RevisedPlan => {
  if (last?.before === before && last.now === now) return last.plan
  const plan = compared(before, now)
  last = { before, now, plan }
  return plan
}

const compared = (before: string, now: string): RevisedPlan => {
  const [was, is] = [parsedMarkdown(before), parsedMarkdown(now)]
  const { root, parts } = revised(was.root, is.root)
  return {
    shown: { ...is, root, definitions: new Map([...was.definitions, ...is.definitions]) },
    parts,
    before: textsOf(before, was),
    now: textsOf(now, is),
  }
}

type Quoted = { readonly quote: string; readonly line: number }

const placeIn = (texts: ReadonlyArray<PartText>, { quote, line }: Quoted): number | null => {
  let best: number | null = null
  texts.forEach((text, index) => {
    if (text.quote !== quote) return
    if (best === null || Math.abs(text.line - line) < Math.abs(texts[best]!.line - line)) best = index
  })
  return best
}

/** The part that a mark is on, or null when neither text holds its paragraph. */
export const partOfMark = (plan: RevisedPlan, mark: Quoted, first: 'before' | 'now'): PlanPart | null => {
  const second = first === 'before' ? 'now' : 'before'
  for (const side of [first, second] as const) {
    const at = placeIn(plan[side], mark)
    const part = at === null ? undefined : plan.parts.find((candidate) => candidate[side] === at)
    if (part !== undefined) return part
  }
  return null
}

const plainWords = (nodes: ReadonlyArray<PhrasingContent>): Array<PhrasingContent> =>
  nodes.flatMap((node): Array<PhrasingContent> => {
    if (node.data?.change === 'old') return []
    if (node.data?.change === 'new') return plainWords((node as Wrapper).children)
    return 'children' in node ? [{ ...node, children: plainWords(node.children) } as PhrasingContent] : [node]
  })

/** The plan without its changes. A part that is gone keeps its place when `holds` names it, for the marks on it. */
export const withoutChanges = ({ shown }: RevisedPlan, holds: ReadonlySet<number>): Parsed => {
  const plain = (node: Block): ReadonlyArray<Block> => {
    const { part, change } = node.data ?? {}
    const data = part === undefined ? {} : { part }
    if (part !== undefined && part.now === null)
      return holds.has(part.index)
        ? [
            {
              type: 'paragraph',
              data,
              children: [{ type: 'emphasis', children: [{ type: 'text', value: 'Removed' }] }],
            },
          ]
        : []
    if (node.type === 'paragraph' || node.type === 'heading' || (node.type as string) === 'tableCell')
      return [{ ...node, data, children: plainWords(node.children as Array<PhrasingContent>) } as Block]
    if (node.type === 'tableRow' && change === 'old') return []
    if (!('children' in node) || node.children === undefined)
      return change === 'old' ? [] : [{ ...node, data } as Block]
    const children = node.children.flatMap(plain)
    return children.length === 0 && change === 'old'
      ? []
      : [{ ...node, data: { ...data, ...(change === 'old' ? { change } : {}) }, children } as Block]
  }
  return { ...shown, root: { ...shown.root, children: shown.root.children.flatMap(plain) } }
}
