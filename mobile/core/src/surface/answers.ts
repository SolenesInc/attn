import { readValue, wantedBy } from '../values'
import { actionOf, ancestorsOf, nodesUnder, same, textProp, type SurfaceNode, type SurfaceTree } from './tree'

export type Verdict = 'kept' | 'skipped'
export type Step = {
  readonly index: number
  /** The item at `index`, which stays shown when others come or go before it, or null on the summary. */
  readonly shown: string | null
  readonly verdicts: Readonly<Record<string, Verdict>>
}

/** What the person did to one surface's nodes, by node id, until the program has taken it. */
export type Draft = {
  readonly typed: Readonly<Record<string, string>>
  readonly picked: Readonly<Record<string, ReadonlyArray<string>>>
  readonly checked: Readonly<Record<string, boolean>>
  readonly steps: Readonly<Record<string, Step>>
}

export const emptyDraft: Draft = { typed: {}, picked: {}, checked: {}, steps: {} }

export type Value = string | number | boolean | ReadonlyArray<string>
type Values = Readonly<Record<string, Value>>

export const typedIn = (draft: Draft, field: SurfaceNode): string =>
  draft.typed[field.id] ?? textProp(field, 'value') ?? ''

export const pickedIn = (draft: Draft, choice: SurfaceNode): ReadonlyArray<string> => {
  const first = textProp(choice, 'value')
  return draft.picked[choice.id] ?? (first === undefined ? [] : [first])
}

export const checkedIn = (draft: Draft, check: SurfaceNode): boolean =>
  draft.checked[check.id] ?? check.props['checked'] === true

const stepAt = (steps: SurfaceNode, at: number, verdicts: Step['verdicts']): Step => {
  const index = Math.min(at, steps.children.length)
  return { index, shown: steps.children[index]?.id ?? null, verdicts }
}

export const stepIn = (draft: Draft, steps: SurfaceNode): Step => {
  const step = draft.steps[steps.id] ?? { index: 0, shown: null, verdicts: {} }
  const held = steps.children.findIndex(({ id }) => id === step.shown)
  return stepAt(steps, held < 0 ? step.index : held, step.verdicts)
}

/** What keeps the first item in front of a person who has not moved yet, when `after` puts others before it. */
export const holding = (draft: Draft, before: SurfaceTree, after: SurfaceTree): Draft => {
  const steps = [...before.at.values()].flatMap(({ node }) => {
    const first = node.children[0]?.id
    const now = after.at.get(node.id)?.node
    return node.kind === 'steps' &&
      draft.steps[node.id] === undefined &&
      now?.children.some(({ id }, at) => at > 0 && id === first)
      ? [[node.id, stepAt(node, 0, {})] as const]
      : []
  })
  return { ...emptyDraft, steps: Object.fromEntries(steps) }
}

/** The draft with `change`, which is what one of the functions below returns. */
export const drafted = (draft: Draft, change: Draft): Draft => ({
  typed: { ...draft.typed, ...change.typed },
  picked: { ...draft.picked, ...change.picked },
  checked: { ...draft.checked, ...change.checked },
  steps: { ...draft.steps, ...change.steps },
})

export const typing = (id: string, text: string): Draft => ({ ...emptyDraft, typed: { [id]: text } })

export const checking = (id: string, checked: boolean): Draft => ({
  ...emptyDraft,
  checked: { [id]: checked },
})

export const picking = (draft: Draft, choice: SurfaceNode, option: string): Draft => {
  const picked = pickedIn(draft, choice)
  const next =
    choice.props['multiple'] !== true
      ? [option]
      : picked.includes(option)
        ? picked.filter((one) => one !== option)
        : [...picked, option]
  return { ...emptyDraft, picked: { [choice.id]: next } }
}

export type StepMove =
  | { readonly to: 'back' }
  | { readonly to: 'next'; readonly verdict: Verdict }
  | { readonly to: 'item'; readonly index: number }

export const stepping = (draft: Draft, steps: SurfaceNode, move: StepMove): Draft => {
  const { index, verdicts } = stepIn(draft, steps)
  const item = steps.children[index]
  const next =
    move.to === 'back'
      ? stepAt(steps, Math.max(0, index - 1), verdicts)
      : move.to === 'item'
        ? stepAt(steps, move.index, verdicts)
        : stepAt(steps, index + 1, item ? { ...verdicts, [item.id]: move.verdict } : verdicts)
  return { ...emptyDraft, steps: { [steps.id]: next } }
}

const readIn = (draft: Draft, field: SurfaceNode) => readValue(wantedBy(field.props), typedIn(draft, field))

const readValueIn = (draft: Draft, field: SurfaceNode): string | number => {
  const read = readIn(draft, field)
  return 'refused' in read ? '' : read.value
}

const valuesUnder = (draft: Draft, node: SurfaceNode): Values =>
  Object.fromEntries(
    nodesUnder(node).flatMap((input): ReadonlyArray<readonly [string, Value]> => {
      switch (input.kind) {
        case 'field':
          return [[input.id, readValueIn(draft, input)]]
        case 'check':
          return [[input.id, checkedIn(draft, input)]]
        case 'choice': {
          const picked = pickedIn(draft, input)
          if (input.props['multiple'] === true) return [[input.id, picked]]
          return picked[0] === undefined ? [] : [[input.id, picked[0]]]
        }
        default:
          return []
      }
    }),
  )

export type SurfaceEvent =
  | { readonly on: 'press' }
  | { readonly on: 'submit' }
  | { readonly on: 'check'; readonly checked: boolean }
  | { readonly on: 'pick'; readonly option: string }
  | { readonly on: 'drop'; readonly dragged: string; readonly before: string | null }
export type SurfaceSend = {
  readonly nodeId: string
  readonly action: string
  readonly args: Readonly<Record<string, unknown>>
  /** What the program's own tree answers for once this action is ok. The rest stays as the person left it. */
  readonly takes: Draft
  /** What the person had set in the node before this change, for when the program does not take the change.
   * Null when they keep what they set either way. */
  readonly undo: Draft | null
  /** The form or steps whose answers this action carries. */
  readonly gives: string | null
}

const entriesOf = <A>(record: Readonly<Record<string, A>>, keep: (id: string, value: A) => boolean) =>
  Object.fromEntries(Object.entries(record).filter(([id, value]) => keep(id, value)))

const draftWhere = (
  draft: Draft,
  keep: (part: keyof Draft, id: string, value: unknown) => boolean,
): Draft => ({
  typed: entriesOf(draft.typed, (id, value) => keep('typed', id, value)),
  picked: entriesOf(draft.picked, (id, value) => keep('picked', id, value)),
  checked: entriesOf(draft.checked, (id, value) => keep('checked', id, value)),
  steps: entriesOf(draft.steps, (id, value) => keep('steps', id, value)),
})

/** The draft without what an action took, except what the person changed after they sent it. */
export const draftAfter = (draft: Draft, taken: Draft): Draft =>
  draftWhere(draft, (part, id, value) => !same(taken[part][id], value))

/** The draft with `undo` in place of what it holds for the node `id`. */
export const draftUndone = (draft: Draft, id: string, undo: Draft): Draft =>
  drafted(draftWithout(draft, new Set([id])), undo)

/** The ids of the nodes that the draft holds something for. */
export const draftedIds = (draft: Draft): ReadonlyArray<string> => Object.values(draft).flatMap(Object.keys)

export const draftWithout = (draft: Draft, ids: ReadonlySet<string>): Draft =>
  draftWhere(draft, (_, id) => !ids.has(id))

export const formAround = (tree: SurfaceTree, id: string): SurfaceNode | undefined =>
  ancestorsOf(tree, id).find(({ kind }) => kind === 'form')

/** The outermost form or steps whose answers hold what the person sets in this node. */
export const answersAround = (tree: SurfaceTree, id: string): SurfaceNode | undefined => {
  const node = tree.at.get(id)?.node
  return [...(node ? [node] : []), ...ancestorsOf(tree, id)]
    .filter(({ kind }) => kind === 'form' || kind === 'steps')
    .at(-1)
}

/** What an event on a node sends to the program, or null when the program gave it no action. */
export const sendOf = (
  tree: SurfaceTree,
  draft: Draft,
  id: string,
  event: SurfaceEvent,
): SurfaceSend | null => {
  const node = tree.at.get(id)?.node
  if (!node) return null
  const send = (
    action: string | undefined,
    args: Readonly<Record<string, unknown>>,
    {
      takes = emptyDraft,
      undo = null,
      gives = null,
    }: Partial<Pick<SurfaceSend, 'takes' | 'undo' | 'gives'>> = {},
  ): SurfaceSend | null => (action === undefined ? null : { nodeId: id, action, args, takes, undo, gives })
  switch (event.on) {
    case 'press': {
      const form = node.kind === 'button' ? formAround(tree, id) : undefined
      return form
        ? send(actionOf(node, 'press'), { values: valuesUnder(draft, form) }, { gives: form.id })
        : send(actionOf(node, 'press'), {})
    }
    case 'submit':
      switch (node.kind) {
        case 'form':
          return send(
            actionOf(node, 'submit') ?? 'submit',
            { values: valuesUnder(draft, node) },
            { gives: id },
          )
        case 'steps': {
          const { verdicts } = stepIn(draft, node)
          const items = node.children.map(
            (item) =>
              [
                item.id,
                { verdict: verdicts[item.id] ?? 'unseen', values: valuesUnder(draft, item) },
              ] as const,
          )
          return send(
            actionOf(node, 'submit') ?? 'submit',
            {
              items: Object.fromEntries(items),
              values: Object.assign({}, ...items.map(([, { values }]) => values)),
            },
            { gives: id },
          )
        }
        default: {
          const text = typedIn(draft, node)
          const gives = node.props['clears'] === true || node.props['value'] !== undefined
          const read = node.props['type'] === undefined ? {} : { value: readValueIn(draft, node) }
          return send(actionOf(node, 'submit'), { text, ...read }, gives ? { takes: typing(id, text) } : {})
        }
      }
    case 'check':
      return send(
        actionOf(node, 'change'),
        { checked: event.checked },
        { takes: checking(id, event.checked), undo: emptyDraft },
      )
    case 'pick': {
      const picked = pickedIn(picking(draft, node, event.option), node)
      return send(
        actionOf(node, 'change'),
        node.props['multiple'] === true ? { values: picked } : { value: picked[0] },
        { undo: { ...emptyDraft, picked: entriesOf(draft.picked, (choice) => choice === id) } },
      )
    }
    case 'drop':
      return send(textProp(node, 'drop'), {
        dragged: event.dragged,
        ...(event.before === null ? {} : { before: event.before }),
      })
  }
}

/** The fields whose text keeps an event from being sent. */
export type Refusal = {
  /** Why, by the id of the field. */
  readonly reasons: Readonly<Record<string, string>>
  readonly first: string
  /** What brings the first of them into view. */
  readonly change: Draft
}

const refusalUnder = (draft: Draft, node: SurfaceNode): Refusal | null => {
  const wrong = nodesUnder(node).flatMap((input) => {
    const read = input.kind === 'field' ? readIn(draft, input) : null
    return read !== null && 'refused' in read ? [[input.id, read.refused] as const] : []
  })
  return wrong[0] === undefined
    ? null
    : { reasons: Object.fromEntries(wrong), first: wrong[0][0], change: emptyDraft }
}

/** Why an event on a node sends nothing yet, or null when each field it sends fits. */
export const refusalOf = (
  tree: SurfaceTree,
  draft: Draft,
  id: string,
  event: SurfaceEvent,
): Refusal | null => {
  const node = tree.at.get(id)?.node
  if (!node) return null
  if (event.on === 'press') {
    const form = node.kind === 'button' ? formAround(tree, id) : undefined
    return form === undefined || actionOf(node, 'press') === undefined ? null : refusalUnder(draft, form)
  }
  if (event.on !== 'submit') return null
  if (node.kind !== 'steps') return refusalUnder(draft, node)
  const { verdicts } = stepIn(draft, node)
  for (const [index, item] of node.children.entries()) {
    const refusal = verdicts[item.id] === 'skipped' ? null : refusalUnder(draft, item)
    if (refusal !== null) return { ...refusal, change: stepping(draft, node, { to: 'item', index }) }
  }
  return null
}

/** Whether the node `target` takes a drop of `dragged`: not onto itself or a node under it. */
export const takesDrop = (tree: SurfaceTree, target: string, dragged: string): boolean =>
  target !== dragged &&
  textProp(tree.at.get(target)!.node, 'drop') !== undefined &&
  !ancestorsOf(tree, target).some(({ id }) => id === dragged)

/** The tree as it is once `dragged` stands under `target`, which the phone draws until the program answers. */
export const moved = (
  tree: SurfaceTree,
  target: string,
  dragged: string,
  before: string | null,
): SurfaceTree => {
  const node = tree.at.get(dragged)?.node
  if (!node || !tree.at.has(target)) return tree
  const rebuilt = (one: SurfaceNode): SurfaceNode => {
    const rest = one.children.filter(({ id }) => id !== dragged)
    const at = before === null ? -1 : rest.findIndex(({ id }) => id === before)
    const placed =
      one.id !== target ? rest : at < 0 ? [...rest, node] : [...rest.slice(0, at), node, ...rest.slice(at)]
    const children = placed.map((child) => (child.id === dragged ? child : rebuilt(child)))
    return children.length === one.children.length &&
      children.every((child, index) => child === one.children[index])
      ? one
      : { ...one, children }
  }
  return { ...tree, roots: tree.roots.filter(({ id }) => id !== dragged).map(rebuilt) }
}

/** What a step is called in the summary: its heading, label or text, else its id. */
export const labelOf = (item: SurfaceNode): string =>
  textProp(item, 'head') || textProp(item, 'label') || textProp(item, 'text') || item.id
