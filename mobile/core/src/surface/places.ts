import { ancestorsOf, type SurfaceTree } from './tree'
import { takesDrop } from './answers'

export type Box = { readonly x: number; readonly y: number; readonly width: number; readonly height: number }

/** Where a surface's nodes stand on the screen, while the person drags one of them. */
export type Places = {
  readonly surface: Box
  readonly nodes: ReadonlyMap<string, Box>
  readonly page: Box | null
}

export type Drop = { readonly target: string; readonly before: string | null }

const holds = (box: Box, x: number, y: number) =>
  x >= box.x && x <= box.x + box.width && y >= box.y && y <= box.y + box.height

/** What a drop at a point does, or null when it would leave the dragged node where it is. */
export const dropAt = (
  tree: SurfaceTree,
  { nodes }: Places,
  dragged: string,
  x: number,
  y: number,
): Drop | null => {
  const depth = (id: string) => ancestorsOf(tree, id).length
  const target = [...nodes.keys()]
    .filter((id) => tree.at.has(id) && holds(nodes.get(id)!, x, y) && takesDrop(tree, id, dragged))
    .reduce<string | null>(
      (deepest, id) => (deepest === null || depth(id) > depth(deepest) ? id : deepest),
      null,
    )
  if (target === null) return null
  const { node } = tree.at.get(target)!
  const others = node.children.filter(({ id }) => id !== dragged)
  const before =
    others.find(({ id }) => {
      const box = nodes.get(id)
      if (box === undefined) return true
      return node.kind === 'row'
        ? y < box.y + box.height && x < box.x + box.width / 2
        : y < box.y + box.height / 2
    })?.id ?? null
  const now = node.children.findIndex(({ id }) => id === dragged)
  return now >= 0 && (node.children[now + 1]?.id ?? null) === before ? null : { target, before }
}

/** How a page scrolls under a finger at `y`, so that a node can be carried past the end of the screen. */
export const edgeAt = ({ page }: Places, y: number): -1 | 0 | 1 =>
  page === null ? 0 : y < page.y + nearEdge ? -1 : y > page.y + page.height - nearEdge ? 1 : 0

const nearEdge = 72
