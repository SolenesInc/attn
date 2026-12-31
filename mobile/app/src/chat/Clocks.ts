import { AccessibilityInfo } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Subscription from '@effect/ui/Subscription'
import * as UiSchema from '@effect/ui/UiSchema'
import { elapsed, timeLeft, timeLeftHolds } from 'attn-phone-core/chat/words'
import { Clock, Effect, Schema, Stream } from 'effect'

const ElapsedMessage = UiSchema.TaggedEnum({ Ticked: { now: Schema.Finite } })

export const Elapsed = Native.component({
  name: 'Elapsed',
  props: Schema.Struct({
    said: Schema.String,
    since: Schema.NullOr(Schema.Finite),
    color: Schema.String,
  }),
  model: Schema.Struct({ started: Schema.NullOr(Schema.Finite), now: Schema.NullOr(Schema.Finite) }),
  message: ElapsedMessage,
}).make({
  init: () => ({ started: null, now: null }),
  update: { Ticked: ($, { now }) => ({ started: $.model.started ?? now, now }) },
  subscriptions: () => [
    Subscription.make(
      'elapsed',
      Stream.tick('1 second').pipe(
        Stream.mapEffect(() => Clock.currentTimeMillis),
        Stream.map((now) => ElapsedMessage.Ticked({ now })),
      ),
    ),
  ],
  view: (h, { started, now }) => {
    const since = h.props.since ?? started
    return h.text
      .style({ fontSize: 14, color: h.props.color, fontVariant: ['tabular-nums'] })
      .children(now === null || since === null ? h.props.said : `${h.props.said} for ${elapsed(now - since)}`)
  },
})

const WeekMessage = UiSchema.TaggedEnum({ Reached: { now: Schema.Finite } })

const weekRunsLow = 70
const weekNearlyUsed = 90

const countdown = (resetsAt: number): Stream.Stream<number> =>
  Stream.unfold(false, (waits) =>
    Effect.gen(function* () {
      if (waits) yield* Effect.sleep(timeLeftHolds(resetsAt - (yield* Clock.currentTimeMillis)))
      const now = yield* Clock.currentTimeMillis
      return [now, true] as const
    }),
  ).pipe(Stream.takeUntil((now) => now >= resetsAt))

/** How much of the week's limit is used and when it resets, and nothing once that week is over. */
export const Week = Native.component({
  name: 'Week',
  props: Schema.Struct({
    besideContext: Schema.Boolean,
    percent: Schema.Finite,
    resetsAt: Schema.Finite,
    muted: Schema.String,
    low: Schema.String,
    nearlyUsed: Schema.String,
  }),
  model: Schema.Struct({ now: Schema.NullOr(Schema.Finite) }),
  message: WeekMessage,
}).make({
  init: () => ({ now: null }),
  update: { Reached: (_, { now }) => ({ now }) },
  subscriptions: ({ props: { resetsAt } }) => [
    Subscription.make('week', [resetsAt], () =>
      countdown(resetsAt).pipe(Stream.map((now) => WeekMessage.Reached({ now }))),
    ),
  ],
  view: (h, { now }) => {
    const { besideContext, percent, resetsAt, muted, low, nearlyUsed } = h.props
    if (now === null || now >= resetsAt) return h.view
    const left = timeLeft(resetsAt - now)
    const ink = percent >= weekNearlyUsed ? nearlyUsed : percent >= weekRunsLow ? low : muted
    const small = { fontSize: 12, lineHeight: 17, fontVariant: ['tabular-nums' as const] }
    return h.text
      .prop('testID', 'chat-week')
      .prop('accessibilityLabel', `Weekly limit ${percent}% used, resets in ${left}`)
      .prop('numberOfLines', 1)
      .style({ ...small, flexShrink: 1, color: muted })
      .children(
        besideContext ? '· ' : '',
        h.text.style({ ...small, color: ink }).children(`7d ${percent}%`),
        ` · ${left}`,
      )
  },
})

const FlashMessage = UiSchema.TaggedEnum({ Flashed: {}, ChangedReduceMotion: { reduced: Schema.Boolean } })

export const ApprovalMark = Native.component({
  name: 'ApprovalMark',
  props: Schema.Struct({ color: Schema.String }),
  model: Schema.Struct({ dim: Schema.Boolean, flashes: Schema.Boolean }),
  message: FlashMessage,
}).make({
  init: () => ({ dim: false, flashes: false }),
  update: {
    Flashed: ($) => $.evolve({ dim: (dim) => !dim }),
    ChangedReduceMotion: (_, { reduced }) => ({ dim: false, flashes: !reduced }),
  },
  subscriptions: ({ model }) => [
    Subscription.make(
      'reduce-motion',
      Stream.concat(
        Stream.fromEffect(AccessibilityInfo.isEnabled('reduceMotion')),
        AccessibilityInfo.changes('reduceMotion'),
      ).pipe(Stream.map((reduced) => FlashMessage.ChangedReduceMotion({ reduced }))),
    ),
    model.flashes &&
      Subscription.make(
        'flash',
        Stream.tick('600 millis').pipe(
          Stream.drop(1),
          Stream.map(() => FlashMessage.Flashed()),
        ),
      ),
  ],
  view: (h, { dim }) =>
    h.view.style({
      width: 9,
      height: 9,
      borderRadius: 2.5,
      backgroundColor: h.props.color,
      opacity: dim ? 0.3 : 1,
    }),
})

const untilNextDay = (now: number): number => {
  const next = new Date(now)
  next.setHours(24, 0, 0, 0)
  return next.getTime() - now
}

export const days: Stream.Stream<number> = Stream.concat(
  Stream.fromEffect(Clock.currentTimeMillis),
  Stream.fromEffectRepeat(
    Effect.gen(function* () {
      yield* Effect.sleep(untilNextDay(yield* Clock.currentTimeMillis))
      return yield* Clock.currentTimeMillis
    }),
  ),
)
