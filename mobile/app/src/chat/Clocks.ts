import { AccessibilityInfo } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Subscription from '@effect/ui/Subscription'
import * as UiSchema from '@effect/ui/UiSchema'
import { elapsed } from 'attn-phone-core/chat/words'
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
