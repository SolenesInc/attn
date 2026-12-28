import { VirtualList } from '@effect/ui-native/kit'
import type { Home } from 'attn-phone-core/queue'
import type { AppMessage } from './model'
import { Alert, QuietButton, where, type Content, type H, type Palette, type Scroll } from './ui'

export type WordsItem = {
  readonly kind: 'heading' | 'said' | 'failed'
  readonly key: string
  readonly text: string
}

export const absenceOf = (home: Home, api: number, does: string, after: string): string | null => {
  const name = where(home.pairing)
  if (home.api > 0 && home.api < api)
    return `attn on ${name} is too old to ${does}. Update it to the latest attn.`
  if (home.status === 'online') return null
  const status = {
    connecting: `Connecting to ${name}…`,
    home_offline: `${name} is offline.`,
    unreachable: `Can’t reach ${name}.`,
    closed: [`${name} closed the connection.`, home.reason].filter(Boolean).join(' '),
  }[home.status]
  return `${status} ${after}`
}

export const Words = (h: H, palette: Palette, { kind, key, text }: WordsItem, retry: AppMessage) => {
  switch (kind) {
    case 'heading':
      return h.view
        .key(key)
        .style({ paddingTop: 18, paddingBottom: 6 })
        .children(
          h.text
            .prop('accessibilityRole', 'header')
            .style({
              marginHorizontal: 4,
              fontSize: 13,
              fontWeight: '600',
              letterSpacing: 0.5,
              color: palette.muted,
            })
            .children(text.toUpperCase()),
        )
    case 'said':
      return h.view
        .key(key)
        .style({ marginHorizontal: 4, paddingVertical: 12 })
        .children(h.text.style({ fontSize: 14, lineHeight: 20, color: palette.muted }).children(text))
    case 'failed':
      return h.view
        .key(key)
        .style({ marginHorizontal: 4, paddingVertical: 12, gap: 12 })
        .children(Alert(h, palette, text), QuietButton(h, palette, 'Try again', retry))
  }
}

export const Grouped = (h: H, palette: Palette, key: string, first: boolean, last: boolean) =>
  h.view.key(key).style({
    backgroundColor: palette.surface,
    overflow: 'hidden',
    borderTopLeftRadius: first ? 12 : 0,
    borderTopRightRadius: first ? 12 : 0,
    borderBottomLeftRadius: last ? 12 : 0,
    borderBottomRightRadius: last ? 12 : 0,
  })

// A row of two lines, the most common one.
const rowSize = 62

export const ItemList = <A extends { readonly key: string }>(
  h: H,
  items: ReadonlyArray<A>,
  view: (item: A) => ReturnType<typeof Grouped>,
  scroll: Scroll,
  header: Content,
) =>
  VirtualList(h, {
    key: 'items',
    props: { keys: items.map(({ key }) => key), itemSize: rowSize, initialCount: 24 },
    view: (list) =>
      list
        .list(scroll)
        .children(header, ...list.items.map((index) => list.item({ element: view(items[index]!), index }))),
  })
