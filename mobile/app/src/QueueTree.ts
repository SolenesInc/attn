import { Dimensions } from '@effect/ui-native/kit'
import type * as Native from '@effect/ui-native/Native'
import type { QueueRow } from 'attn-phone-core/agentTree'
import type { AppMessage } from './model'
import { Row, type ChatPalette, type H } from './ui'

type Piece = Native.NoTextInput<AppMessage, never>

const rowStart = 14
const rowPadding = 11
const markGap = 11
const widestStep = 20
const columnsWidth = 64
const widestLine = 1.5
const thinMark = 7
const thinHeight = 44
const openedHeight = 34
const thinPadding = 6

export const placeMark = 20
export const nameLine = 21

/** Half of a mark, and the space between it and a line. */
const placeReach = placeMark / 2 + 1
const thinReach = 5

/** Where a row of the queue stands in its tree. */
export type QueueStand = Pick<QueueRow, 'depth' | 'through' | 'hasBelow'> & {
  readonly startsBranch: boolean
  readonly columns: Columns
}

/** Lengths in whole pixels, so that the lines of two rows meet. */
type Columns = {
  readonly start: number
  readonly step: number
  readonly line: number
  /** From the left side of a mark to the line under it. */
  readonly inset: number
}

export const queueStands = (rows: ReadonlyArray<QueueRow>, scale: number): ReadonlyArray<QueueStand> => {
  const deepest = rows.reduce((most, { depth }) => Math.max(most, depth), 1)
  const whole = (points: number) => Dimensions.roundToPixel(points, scale)
  const line = Math.floor(widestLine * scale) / scale
  const columns = {
    start: whole(rowStart),
    step: whole(Math.min(widestStep, columnsWidth / deepest)),
    line,
    inset: whole((placeMark - line) / 2),
  }
  return rows.map(({ depth, through, hasBelow }, index) => ({
    depth,
    through,
    hasBelow,
    startsBranch: depth === 0 && index > 0,
    columns,
  }))
}

const branchStyle = (palette: ChatPalette, stand: QueueStand, startsBranch: boolean) => ({
  gap: markGap,
  paddingLeft: stand.columns.start + stand.depth * stand.columns.step,
  borderBottomWidth: 0,
  ...(startsBranch ? { borderTopWidth: 1, borderTopColor: palette.line } : {}),
})

export const placeStyle = (palette: ChatPalette, stand: QueueStand) => ({
  ...branchStyle(palette, stand, stand.startsBranch),
  paddingVertical: rowPadding,
  alignItems: 'flex-start' as const,
})

/** The left side of the line under the mark `depth` levels deep, from the left side of the row. */
const columnAt = ({ columns: { start, step, inset } }: QueueStand, depth: number) =>
  start + depth * step + inset

/** Begins a little above its row, which closes the gap that rounding can leave between two rows. */
const Straight = (h: H, palette: ChatPalette, { columns: { line } }: QueueStand, key: string, left: number) =>
  h.view.key(key).style({
    position: 'absolute',
    left,
    top: -line,
    bottom: 0,
    width: line,
    backgroundColor: palette.branch,
  })

/** The lines of the agents above that go on past this row. */
export const ThroughLines = (h: H, palette: ChatPalette, stand: QueueStand) =>
  stand.through.map((level) => Straight(h, palette, stand, `through/${level}`, columnAt(stand, level)))

const Turn = (
  h: H,
  palette: ChatPalette,
  { columns: { step, line } }: QueueStand,
  left: number,
  above: number,
  reach: number,
) =>
  h.view.key('turn').style({
    position: 'absolute',
    left,
    top: -above - line,
    bottom: '50%',
    marginBottom: -line / 2,
    width: Math.max(2 * line, step - reach + line / 2),
    borderColor: palette.branch,
    borderLeftWidth: line,
    borderBottomWidth: line,
    borderBottomLeftRadius: 5,
  })

/** Holds its children in the middle of a name's first line, which the phone's text size makes taller. */
export const FirstLine = (h: H, ...children: ReadonlyArray<Piece>) =>
  h.view
    .style({ flexDirection: 'row', alignItems: 'center', flexShrink: 0 })
    .children(
      h.text
        .key('line')
        .prop('accessibilityElementsHidden', true)
        .prop('importantForAccessibility', 'no')
        .style({ width: 0, fontSize: 16, lineHeight: nameLine })
        .children('\u200b'),
      ...children,
    )

/** The mark of an agent that waits, with the lines that reach it and leave it. */
export const PlaceMark = (h: H, palette: ChatPalette, stand: QueueStand, sign: Piece) => {
  const { inset, step } = stand.columns
  return h.view
    .key('mark')
    .style({ alignSelf: 'stretch', width: placeMark })
    .children(
      FirstLine(
        h,
        sign,
        stand.depth === 0 ? null : Turn(h, palette, stand, inset - step, rowPadding, placeReach),
        stand.hasBelow
          ? Straight(h, palette, stand, 'below', inset).style({
              top: '50%',
              marginTop: placeReach,
              bottom: -rowPadding,
            })
          : null,
      ).key('first'),
      stand.hasBelow
        ? h.view
            .key('rest')
            .style({ flex: 1 })
            .children(
              Straight(h, palette, stand, 'below', inset).style({ top: rowPadding / 2, bottom: -rowPadding }),
            )
        : null,
    )
}

type Thin = {
  readonly key: string
  readonly name: string
  readonly end: string
  /** Null where a press opens the agent instead of its run. */
  readonly expanded: boolean | null
  readonly isOpen: boolean
  readonly press: AppMessage
}

/** One line for agents that do not wait: a run, or one agent of an opened run. */
export const ThinRow = (
  h: H,
  palette: ChatPalette,
  { key, name, end, expanded, isOpen, press }: Thin,
  stand: QueueStand,
  place: { readonly isFirst: boolean; readonly isLast: boolean } | null = null,
) => {
  const isFirst = place?.isFirst ?? true
  const isLast = place?.isLast ?? true
  const own = columnAt(stand, stand.depth)
  const row = Row(h, palette, key, press, 'tree-agent', isOpen)
    .style({
      ...branchStyle(palette, stand, stand.startsBranch && isFirst),
      minHeight: place === null ? thinHeight : openedHeight,
      paddingVertical: 0,
    })
    .prop('accessible', true)
    .children(
      ...ThroughLines(h, palette, stand),
      isFirst && stand.depth > 0
        ? Turn(h, palette, stand, columnAt(stand, stand.depth - 1), 0, thinReach)
        : null,
      isFirst
        ? null
        : Straight(h, palette, stand, 'above', own).style({ bottom: '50%', marginBottom: thinReach }),
      !isLast || stand.hasBelow
        ? Straight(h, palette, stand, 'below', own).style({ top: '50%', marginTop: thinReach })
        : null,
      h.view
        .key('mark')
        .style({ width: placeMark, alignItems: 'center', flexShrink: 0 })
        .children(
          h.view.style({
            width: thinMark,
            height: thinMark,
            borderRadius: thinMark / 2,
            borderWidth: widestLine,
            borderColor: palette.muted,
          }),
        ),
      h.text
        .key('name')
        .prop('numberOfLines', 1)
        .style({ flex: 1, minWidth: 0, paddingVertical: thinPadding, fontSize: 13, color: palette.muted })
        .children(name),
      h.text.key('end').style({ flexShrink: 0, fontSize: 13, color: palette.muted }).children(end),
    )
  return expanded === null ? row : row.prop('accessibilityState', { expanded, selected: isOpen })
}
