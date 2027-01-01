import { Pressable } from '@effect/ui-native/kit'
import * as Subscription from '@effect/ui/Subscription'
import {
  columnHigh,
  lineHigh,
  lineTop,
  limitSaid,
  limitsChangeAt,
  limitsSaid,
  planLimits,
  type PlanLimit,
} from 'attn-phone-core/chat/limits'
import type { ChatState } from 'attn-phone-core/chat/rows.generated'
import { Clock, Effect, Stream } from 'effect'
import { AppMessage } from '../model'
import type { ChatPalette, H } from '../ui'

const runsLow = 70
const nearlyUsed = 90

const columnWide = 6
const lineWide = 9
const lineEdge = 0.5
const onCard = 4
/** "Runs out Mon 14:24 at this pace" in one line at the usual text size, so that two limits stack on a phone. */
const blockWide = 200

const inkOf = (palette: ChatPalette, { percent }: PlanLimit): string =>
  percent >= nearlyUsed ? palette.error : percent >= runsLow ? palette.approval : palette.muted

const Column = (h: H, palette: ChatPalette, limit: PlanLimit, now: number, zoom: number, ground: string) => {
  const high = columnHigh * zoom
  const left = Math.max(((100 - limit.percent) / 100) * high, zoom)
  const inColumn = {
    position: 'absolute',
    left: ((lineWide - columnWide) / 2) * zoom,
    bottom: 0,
    width: columnWide * zoom,
    borderRadius: zoom,
  } as const
  return h.view
    .prop('testID', 'chat-limit-column')
    .style({ width: lineWide * zoom, height: high })
    .children(
      h.view.style({ ...inColumn, height: high, backgroundColor: palette.line }),
      h.view.style({ ...inColumn, height: left, backgroundColor: inkOf(palette, limit) }),
      h.view
        .style({
          position: 'absolute',
          left: 0,
          right: 0,
          top: (lineTop(limit, now) - lineEdge) * zoom,
          height: (lineHigh + 2 * lineEdge) * zoom,
          paddingVertical: lineEdge * zoom,
          backgroundColor: ground,
        })
        .children(h.view.style({ flex: 1, backgroundColor: palette.text })),
    )
}

/** A column for each usage limit of the chat's plan. */
export const Limits = (
  h: H,
  palette: ChatPalette,
  limits: ReadonlyArray<PlanLimit>,
  now: number,
  open: boolean,
) =>
  Pressable(h, {
    onPress: AppMessage.PressedLimits(),
    props: { hitSlop: 12, pressedStyle: { opacity: 0.6 } },
  })
    .prop('testID', 'chat-limits')
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', limitsSaid(limits, now))
    .prop('accessibilityState', { expanded: open })
    .style({ flexDirection: 'row', alignItems: 'center', gap: 3, marginLeft: 5 })
    .children(...limits.map((limit) => Column(h, palette, limit, now, 1, palette.page)))

const Block = (h: H, palette: ChatPalette, limit: PlanLimit, now: number) => {
  const said = limitSaid(limit, now)
  const words = { fontSize: 13, lineHeight: 17, fontVariant: ['tabular-nums' as const] }
  const Mark = (high: number, wide: number, radius: number, color: string, text: string) =>
    h.view
      .style({ flexDirection: 'row', alignItems: 'center', gap: 6 })
      .children(
        h.view
          .style({ width: columnWide, alignItems: 'center' })
          .children(
            h.view.style({ width: wide, height: high, borderRadius: radius, backgroundColor: color }),
          ),
        h.text.style({ ...words, color: palette.text }).children(text),
      )
  return h.view
    .key(limit.name)
    .style({ minWidth: blockWide, gap: 8 })
    .children(
      h.text
        .style({ fontSize: 14, lineHeight: 18, fontWeight: '600', color: palette.text })
        .children(said.name),
      h.view
        .style({ flexDirection: 'row', alignItems: 'center', gap: 14 })
        .children(
          Column(h, palette, limit, now, onCard, palette.surface),
          h.view
            .style({ gap: 4 })
            .children(
              Mark(9, 5, 1, inkOf(palette, limit), said.left),
              Mark(2, 6, 0, palette.text, said.untilReset),
            ),
        ),
      h.view.children(
        h.text.style({ ...words, color: palette.muted }).children(said.resets),
        said.pace === undefined ? null : h.text.style({ ...words, color: palette.muted }).children(said.pace),
      ),
    )
}

/** What the columns say, in words, over the top of the chat. */
export const LimitsCard = (h: H, palette: ChatPalette, limits: ReadonlyArray<PlanLimit>, now: number) =>
  h.view
    .key('limits-card')
    .prop('testID', 'chat-limits-card')
    .style({
      position: 'absolute',
      top: 8,
      left: 8,
      right: 8,
      flexDirection: 'row',
      flexWrap: 'wrap',
      gap: 24,
      padding: 14,
      borderRadius: 12,
      borderWidth: 1,
      borderColor: palette.line,
      backgroundColor: palette.surface,
    })
    .children(...limits.map((limit) => Block(h, palette, limit, now)))

/** The time now, and again each time the limits look or read another way. */
export const limitsClock = (
  state: ChatState | undefined,
  shown: { readonly open: boolean; readonly readAloud: boolean },
) =>
  state?.bot !== true &&
  (state?.limits ?? state?.weeklyLimit) !== undefined &&
  Subscription.make(
    'limits',
    [JSON.stringify([state?.limits, state?.weeklyLimit]), shown.open, shown.readAloud],
    () =>
      Stream.unfold(0, (wait) =>
        Effect.gen(function* () {
          yield* Effect.sleep(wait)
          const now = yield* Clock.currentTimeMillis
          const limits = planLimits(state, now)
          return [now, limits.length === 0 ? Infinity : limitsChangeAt(limits, now, shown) - now] as const
        }),
      ).pipe(Stream.map((now) => AppMessage.ReachedLimits({ now }))),
  )
