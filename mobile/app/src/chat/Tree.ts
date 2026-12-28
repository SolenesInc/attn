import { Animation, Pressable, VirtualList } from '@effect/ui-native/kit'
import { ScrollTarget } from '@effect/ui/Virtualizer'
import type { ChatView } from 'attn-phone-core/chat/chat'
import { lineOf } from 'attn-phone-core/chat/look'
import { linesAt, wayBack, type ChatTree, type TreeLine } from 'attn-phone-core/chat/tree'
import { grouped } from 'attn-phone-core/chat/words'
import { AppMessage } from '../model'
import type { ChatPalette, H } from '../ui'
import { Icon, Spinner } from './Marks'
import { Retry } from './Rows'

// The sizes of the tree in play.html on s-t0xqm1, at 390 px.
const rowHeight = 46
const middle = rowHeight / 2
const firstColumn = 22
const widestStep = 20
const columnsWidth = 130
const lineWidth = 2
const pressedStyle = { opacity: 0.6 }

const fades = Animation.timing({ duration: 160 })
const at = (shown: boolean) => ({ opacity: shown ? 1 : 0, transform: [{ translateY: shown ? 0 : 10 }] })

export const TreeButton = (h: H, palette: ChatPalette, branches: number, open: boolean) =>
  Pressable(h, { onPress: AppMessage.PressedTree(), props: { pressedStyle } })
    .key('tree')
    .prop('testID', 'chat-tree-button')
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', open ? 'Close the tree' : `Show the tree, ${grouped(branches)} branches`)
    .prop('accessibilityState', { expanded: open })
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      gap: 7,
      height: 44,
      paddingHorizontal: 8,
      borderRadius: 10,
      backgroundColor: open ? palette.sunken : 'transparent',
    })
    .children(
      Icon(h, open ? 'close' : 'tree', open ? 19 : 18, open ? palette.text : palette.muted),
      h.text
        .style({ fontSize: 15, color: open ? palette.text : palette.muted, fontVariant: ['tabular-nums'] })
        .children(open ? 'Close' : `${grouped(branches)} branches`),
    )

const Line = (h: H, palette: ChatPalette, step: number, { depth, part, onWay }: TreeLine) => {
  const left = firstColumn + depth * step - lineWidth / 2
  const color = onWay ? palette.way : palette.branch
  const line = h.view.key(`${depth}/${part}`)
  if (part === 'turns')
    return line.style({
      position: 'absolute',
      left,
      top: 0,
      width: step + lineWidth / 2,
      height: middle + lineWidth / 2,
      borderColor: color,
      borderLeftWidth: lineWidth,
      borderBottomWidth: lineWidth,
      borderBottomLeftRadius: Math.min(10, step / 2),
    })
  return line.style({
    position: 'absolute',
    left,
    top: part === 'below' ? middle : 0,
    width: lineWidth,
    height: part === 'through' ? rowHeight : middle,
    backgroundColor: color,
  })
}

const Mark = (
  h: H,
  palette: ChatPalette,
  x: number,
  look: { readonly here: boolean; readonly onWay: boolean },
) => {
  const size = look.here ? 17 : 11
  return h.view.key('mark').style({
    position: 'absolute',
    left: x - size / 2,
    top: middle - size / 2,
    width: size,
    height: size,
    borderRadius: size / 2,
    borderWidth: look.here ? 3 : 2,
    borderColor: look.here ? palette.placeFill : look.onWay ? palette.way : palette.branch,
    backgroundColor: look.onWay ? palette.way : palette.page,
  })
}

export const Lines = (h: H, palette: ChatPalette, added: number, removed: number, size: number) =>
  added + removed === 0
    ? null
    : h.text
        .key('lines')
        .style({ flexShrink: 0, fontSize: size, color: palette.muted, fontVariant: ['tabular-nums'] })
        .children(
          added > 0
            ? h.text
                .key('added')
                .style({ color: palette.added })
                .children(`+${grouped(added)}`)
            : null,
          added > 0 && removed > 0 ? ' ' : null,
          removed > 0
            ? h.text
                .key('removed')
                .style({ color: palette.removed })
                .children(`−${grouped(removed)}`)
            : null,
        )

export const linesSaid = (added: number, removed: number): ReadonlyArray<string> =>
  added + removed === 0 ? [] : [`${grouped(added)} lines added, ${grouped(removed)} removed`]

type Places = { readonly here: number; readonly latest: number }

const Branches = (h: H, palette: ChatPalette, tree: ChatTree, { here, latest }: Places) => {
  const { rows } = tree
  const way = wayBack(tree, here)
  const deepest = rows.reduce((most, { depth }) => Math.max(most, depth), 1)
  const step = Math.min(widestStep, columnsWidth / deepest)
  return VirtualList(h, {
    key: 'tree',
    props: {
      keys: rows.map(({ place }) => String(place.entry)),
      itemSize: rowHeight,
      measure: false,
      ...(tree.places.has(here)
        ? { scrollTo: { target: ScrollTarget.Key({ key: String(here) }), align: 'center' as const, id: 1 } }
        : {}),
    },
    view: (list) =>
      list
        .list(
          h.scroll
            .prop('testID', 'chat-tree-rows')
            .prop('contentContainerStyle', { paddingVertical: 8 })
            .style({ flex: 1 }),
        )
        .children(
          ...list.items.map((index) => {
            const { place, depth } = rows[index]!
            const { entry, added, removed } = place
            const said = lineOf({ text: place.said, pictures: { length: place.pictures } })
            const x = firstColumn + depth * step
            const isHere = entry === here
            const isLatest = entry === latest && here !== latest
            return list.item({
              index,
              element: Pressable(h, { onPress: AppMessage.PressedPlace({ entry }), props: { pressedStyle } })
                .key(String(entry))
                .prop('testID', 'chat-place')
                .prop('accessibilityRole', 'button')
                .prop(
                  'accessibilityLabel',
                  [said, ...linesSaid(added, removed), ...(isLatest ? ['latest'] : [])].join(', '),
                )
                .prop('accessibilityState', { selected: isHere })
                .style({ height: rowHeight })
                .children(
                  ...linesAt(tree, way, index).map((line) => Line(h, palette, step, line)),
                  h.view
                    .key('said')
                    .style({
                      flexDirection: 'row',
                      alignItems: 'center',
                      gap: 8,
                      height: 44,
                      marginTop: 1,
                      marginLeft: x + 10,
                      marginRight: 8,
                      paddingHorizontal: 8,
                      borderRadius: 8,
                      ...(isHere ? { backgroundColor: palette.placeFill } : {}),
                    })
                    .children(
                      h.text
                        .key('words')
                        .prop('numberOfLines', 1)
                        .style({
                          flex: 1,
                          fontSize: 16,
                          lineHeight: 22,
                          color: way.has(entry) ? palette.text : palette.muted,
                          fontWeight: isHere ? '500' : '400',
                        })
                        .children(said),
                      Lines(h, palette, added, removed, 13),
                      isLatest
                        ? h.text
                            .key('latest')
                            .style({ fontSize: 13, color: palette.working })
                            .children('latest')
                        : null,
                    ),
                  Mark(h, palette, x, { here: isHere, onWay: way.has(entry) }),
                ),
            })
          }),
        ),
  })
}

const Absent = (h: H, palette: ChatPalette, failed: string | undefined) =>
  h.view
    .style({ flex: 1, alignItems: 'center', justifyContent: 'center', padding: 24, gap: 12 })
    .children(
      failed === undefined ? Spinner(h, palette, 20) : null,
      failed === undefined
        ? null
        : h.text
            .prop('accessibilityRole', 'alert')
            .style({ fontSize: 15, color: palette.muted, textAlign: 'center' })
            .children(`Couldn’t read the tree: ${failed}`),
      failed === undefined ? null : Retry(h, palette, AppMessage.PressedReadTree()),
    )

/** Covers the chat, and fades out over the place that was chosen. */
export const TreeOver = (
  h: H,
  palette: ChatPalette,
  { tree, treeFailed }: Pick<ChatView, 'tree' | 'treeFailed'>,
  places: Places,
  look: { readonly open: boolean; readonly still: boolean },
) =>
  Animation.style(
    h.view
      .key('tree')
      .prop('testID', 'chat-tree')
      .prop('accessibilityLabel', 'The tree of this chat')
      .prop('pointerEvents', look.open ? 'auto' : 'none')
      .style({ position: 'absolute', left: 0, right: 0, top: 0, bottom: 0, backgroundColor: palette.page })
      .on('animationEnd', () => (look.open ? undefined : AppMessage.FadedTree())),
    at(look.open),
    look.still ? Animation.immediate : fades,
    at(false),
  ).children(tree ? Branches(h, palette, tree, places) : Absent(h, palette, treeFailed))
