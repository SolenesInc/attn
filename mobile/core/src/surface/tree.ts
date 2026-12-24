export type SurfaceNode = {
  readonly id: string
  readonly kind: string
  readonly props: Readonly<Record<string, unknown>>
  readonly children: ReadonlyArray<SurfaceNode>
}

type Placed = { readonly node: SurfaceNode; readonly parent: SurfaceNode | null }

export type SurfaceTree = {
  readonly roots: ReadonlyArray<SurfaceNode>
  readonly at: ReadonlyMap<string, Placed>
}

type SentNode = {
  readonly k: string
  readonly p?: Readonly<Record<string, unknown>>
  readonly parent: string
  readonly at: string
}

// surface.MaxDepth on the home, which refuses a deeper node.
const maxDepth = 64

export const same = (left: unknown, right: unknown): boolean => {
  if (left === right) return true
  if (typeof left !== 'object' || typeof right !== 'object' || left === null || right === null) return false
  const names = Object.keys(left)
  return (
    Array.isArray(left) === Array.isArray(right) &&
    names.length === Object.keys(right).length &&
    names.every(
      (name) =>
        name in right &&
        same((left as Record<string, unknown>)[name], (right as Record<string, unknown>)[name]),
    )
  )
}

const inOrder = ([leftId, left]: [string, SentNode], [rightId, right]: [string, SentNode]) => {
  const [a, b] = left.at === right.at ? [leftId, rightId] : [left.at, right.at]
  return a < b ? -1 : a > b ? 1 : 0
}

/** The nodes the home sent as one tree. A node that did not change since `before` is the same object. */
export const treeOf = (nodes: Readonly<Record<string, unknown>>, before?: SurfaceTree): SurfaceTree => {
  const under = new Map<string, Array<[string, SentNode]>>()
  for (const [id, node] of Object.entries(nodes) as Array<[string, SentNode]>) {
    const siblings = under.get(node.parent)
    if (siblings) siblings.push([id, node])
    else under.set(node.parent, [[id, node]])
  }
  const at = new Map<string, Placed>()
  const childrenOf = (parent: string, depth: number): ReadonlyArray<SurfaceNode> =>
    depth > maxDepth
      ? []
      : (under.get(parent) ?? []).sort(inOrder).map(([id, { k: kind, p: props = {} }]) => {
          const children = childrenOf(id, depth + 1)
          const known = before?.at.get(id)?.node
          return known?.kind === kind &&
            known.children.length === children.length &&
            known.children.every((child, index) => child === children[index]) &&
            same(known.props, props)
            ? known
            : { id, kind, props, children }
        })
  const roots = childrenOf('', 1)
  const place = (parent: SurfaceNode | null) => (node: SurfaceNode) => {
    at.set(node.id, { node, parent })
    node.children.forEach(place(node))
  }
  roots.forEach(place(null))
  return { roots, at }
}

export const nodesUnder = (node: SurfaceNode): ReadonlyArray<SurfaceNode> => [
  node,
  ...node.children.flatMap(nodesUnder),
]

export const ancestorsOf = (tree: SurfaceTree, id: string): ReadonlyArray<SurfaceNode> => {
  const parent = tree.at.get(id)?.parent
  return parent ? [parent, ...ancestorsOf(tree, parent.id)] : []
}

export const textProp = (node: SurfaceNode, name: string): string | undefined => {
  const value = node.props[name]
  return typeof value === 'string' ? value : undefined
}

export const textsProp = (node: SurfaceNode, name: string): ReadonlyArray<string> => {
  const value = node.props[name]
  return Array.isArray(value) ? value.filter((text): text is string => typeof text === 'string') : []
}

export const actionOf = (node: SurfaceNode, event: string): string | undefined => {
  const actions = node.props['actions'] as Readonly<Record<string, unknown>> | undefined
  const action = actions?.[event]
  return typeof action === 'string' ? action : undefined
}
