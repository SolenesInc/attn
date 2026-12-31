import * as Mount from '@effect/ui/Mount'
import * as Native from '@effect/ui-native/Native'
import type { NativeNode } from '@effect/ui-native/NativeHost'
import { Effect, Schema, Stream } from 'effect'

type Box = Pick<Native.Rect, 'y' | 'height'>
type Block<N> = { readonly first?: N | undefined; readonly next?: N | undefined }
type Measure<N> = (node: N) => Box | undefined

export type ReadingPlace<N> = { readonly block: N; readonly share: number; readonly above: number }

const blockAt = <N extends Block<N>>(first: N | undefined, y: number, measure: Measure<N>): N | undefined => {
  for (let block = first; block !== undefined; block = block.next) {
    const box = measure(block)
    if (box !== undefined && box.height > 0 && box.y + box.height > y)
      return blockAt(block.first, y, measure) ?? block
  }
  return undefined
}

export const readingPlaceAt = <N extends Block<N>>(
  scroll: N,
  offset: number,
  measure: Measure<N>,
): ReadingPlace<N> | undefined => {
  const top = measure(scroll)?.y
  if (top === undefined || offset <= 0) return undefined
  const block = blockAt(scroll.first, top + offset, measure)
  const box = block && measure(block)
  if (block === undefined || box === undefined) return undefined
  const into = top + offset - box.y
  return { block, share: Math.max(0, into) / box.height, above: Math.max(0, -into) }
}

export const offsetOf = <N>(
  scroll: N,
  { block, share, above }: ReadingPlace<N>,
  measure: Measure<N>,
): number | undefined => {
  const top = measure(scroll)?.y
  const box = measure(block)
  return top === undefined || box === undefined
    ? undefined
    : Math.max(0, box.y + share * box.height - above - top)
}

type Reader = { place: ReadingPlace<NativeNode> | undefined; width: number | undefined }
type Readers = Map<NativeNode, { readonly host: Native.Host['Service']; readonly reader: Reader }>

const pages = new Map<string, Readers>()

const KeepsPlace = Mount.makeStream(
  'KeepsPlace',
  { args: { page: Schema.String } },
  (node: NativeNode, { page }) =>
    Stream.callback<never, never, Native.Host>(() =>
      Effect.gen(function* () {
        const host = yield* Native.Host
        yield* Effect.acquireRelease(
          Effect.sync(() => {
            const readers: Readers = pages.get(page) ?? new Map()
            pages.set(page, readers.set(node, { host, reader: { place: undefined, width: undefined } }))
          }),
          () =>
            Effect.sync(() => {
              const readers = pages.get(page)
              readers?.delete(node)
              if (readers?.size === 0) pages.delete(page)
            }),
        )
        return yield* Effect.never
      }),
    ),
)

const placed = new Map<string, NativeNode>()

const placeKey = (page: string, name: string) => JSON.stringify([page, name])

/** Names a view of a page, so that `showPlaced` can scroll to it. */
export const Placed = Mount.makeStream(
  'Placed',
  { args: { page: Schema.String, name: Schema.String } },
  (node: NativeNode, { page, name }) =>
    Stream.callback<never, never>(() =>
      Effect.gen(function* () {
        const key = placeKey(page, name)
        yield* Effect.acquireRelease(
          Effect.sync(() => placed.set(key, node)),
          () => Effect.sync(() => void (placed.get(key) === node && placed.delete(key))),
        )
        return yield* Effect.never
      }),
    ),
)

const shownAbove = 96

export const showPlaced = (page: string, name: string) => {
  const block = placed.get(placeKey(page, name))
  if (block === undefined) return
  for (const [scroll, { host }] of pages.get(page) ?? []) {
    const offset = offsetOf(scroll, { block, share: 0, above: shownAbove }, host.measure)
    if (offset !== undefined) host.scrollTo(scroll, 0, offset, true)
  }
}

const reached = (page: string, offset: number) => {
  for (const [node, { host, reader }] of pages.get(page) ?? [])
    reader.place = readingPlaceAt(node, offset, host.measure)
}

const laidOut = (page: string, width: number) => {
  for (const [node, { host, reader }] of pages.get(page) ?? []) {
    const turned = reader.width !== undefined && reader.width !== width
    reader.width = width
    const offset = turned && reader.place && offsetOf(node, reader.place, host.measure)
    if (typeof offset === 'number') host.scrollTo(node, 0, offset, false)
  }
}

export const keepsPlace = <Msg, R>(
  scroll: Native.ScrollElement<Msg, R, Native.ScrollEvents, 'scroll'>,
  page: string,
) =>
  scroll
    .on('scroll', ({ y }) => void (y <= 0 && reached(page, 0)))
    .on('scrollEndDrag', ({ y }) => void reached(page, y))
    .on('momentumScrollEnd', ({ y }) => void reached(page, y))
    .on('contentSizeChange', ({ width }) => void laidOut(page, width))
    .onMount(KeepsPlace({ page }))
