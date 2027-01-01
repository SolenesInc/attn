import {
  AccessibilityInfo,
  Animation,
  BackHandler,
  Css,
  Dimensions,
  Image,
  Keyboard,
  Pressable,
} from '@effect/ui-native/kit'
import * as Mount from '@effect/ui/Mount'
import * as UiSchema from '@effect/ui/UiSchema'
import * as Native from '@effect/ui-native/Native'
import type { NativeNode } from '@effect/ui-native/NativeHost'
import { shortId } from 'attn-phone-core/mentions'
import { Schema, Stream } from 'effect'
import { Icon } from './chat/Marks'
import { chatIcons } from './chatIcons.generated'
import { MarkPicture, mentionsShown, pressTarget } from './mentions'
import { AppMessage, isOwnerMessage, type Anchor, type OwnerModel, type ReferenceShown } from './model'
import { monospace } from './monospace'
import { Owner, copyFeedbackText, referenceFeedbackMs } from './Owner'
import { navigationOf } from './routes'
import { chatDark, chatLight, type H } from './ui'

const Room = Schema.Struct({
  width: Schema.Finite,
  height: Schema.Finite,
  keyboard: Schema.Finite,
  fontScale: Schema.Finite,
  still: Schema.Boolean,
})
type Room = typeof Room.Type

const lift = {
  dark: {
    copied: { ground: '#12372c', ink: '#98ebc4', line: '#479673' },
    failed: { ground: '#4f2329', ink: '#ffaca6', line: 'rgba(255, 172, 166, 0.5)' },
    shadow: '0 3px 12px rgba(0, 0, 0, 0.47)',
  },
  light: {
    copied: { ground: '#d5f4e3', ink: '#146343', line: '#68b592' },
    failed: { ground: '#ffe2e2', ink: '#972333', line: 'rgba(151, 35, 51, 0.4)' },
    shadow: '0 3px 12px rgba(16, 16, 43, 0.15)',
  },
}

const liftHeight = 26
const liftReach = 200
const gap = 6

/** The curve of `cubic-bezier(x1, y1, x2, y2)` in a style sheet. */
const bezier = (x1: number, y1: number, x2: number, y2: number) => (t: number) => {
  const along = (a: number, b: number, u: number) =>
    3 * a * u * (1 - u) ** 2 + 3 * b * u ** 2 * (1 - u) + u ** 3
  let low = 0
  let high = 1
  for (let step = 0; step < 20; step++) {
    const middle = (low + high) / 2
    if (along(x1, x2, middle) < t) low = middle
    else high = middle
  }
  return along(y1, y2, (low + high) / 2)
}

const eases = bezier(0.16, 0.76, 0.25, 1)

const turnsAt = 0.63
const risesFrom = 12
const overshoot = 2

const settles = (t: number) => eases(Math.min(1, t / turnsAt))

const rises = (t: number) => {
  const top = (risesFrom + overshoot) / risesFrom
  return t < turnsAt ? settles(t) * top : top + (1 - top) * eases((t - turnsAt) / (1 - turnsAt))
}

const riseMs = 345
const fadeMs = 120
const checkSize = 15

const Check = (h: H, color: string, still: boolean) => {
  const draws = Animation.timing({ duration: 205, delay: 70, easing: eases })
  const slides = <B extends Native.Element<any, any, any, any, any>>(element: B, from: number): B =>
    still
      ? element
      : Animation.style(element, { transform: [{ translateX: 0 }] }, draws, {
          transform: [{ translateX: from }],
        })
  return slides(
    h.view.style({ width: checkSize, height: checkSize, overflow: 'hidden' }),
    -checkSize,
  ).children(
    slides(h.view.style({ width: checkSize, height: checkSize }), checkSize).children(
      Image(h, { source: { uri: chatIcons.check.uri } }).style({
        width: checkSize,
        height: checkSize,
        tintColor: color,
      }),
    ),
  )
}

/** Centers a box of up to `reach` over `x`, and keeps it `margin` from the sides. */
const across = (x: number, reach: number, width: number, margin: number) => {
  const shown = Math.min(reach, width - 2 * margin)
  const wanted = x - shown / 2
  const left = Math.max(margin, Math.min(width - margin - shown, wanted))
  return {
    left,
    width: shown,
    alignItems: left > wanted ? 'flex-start' : left < wanted ? 'flex-end' : 'center',
  } as const
}

const placeOf = (at: Anchor | null, { width, height }: Room): Anchor =>
  at ?? { x: width / 2, top: height / 2, bottom: height / 2 }

const Lift = (
  h: H,
  owner: OwnerModel,
  room: Room,
  { shown, target, at, attempt }: Extract<ReferenceShown, { shown: 'copied' | 'failed' }>,
) => {
  const look = owner.dark ? lift.dark : lift.light
  const { ground, ink, line } = look[shown]
  const place = placeOf(at, room)
  const above = place.top > liftHeight + 10
  const badge = h.view
    .prop('testID', 'copy-feedback')
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      gap: 5,
      minHeight: liftHeight,
      borderRadius: 8,
      borderWidth: 1,
      borderColor: line,
      backgroundColor: ground,
      paddingHorizontal: 9,
      paddingVertical: 4,
      boxShadow: Css.boxShadow(look.shadow),
    })
    .children(
      shown === 'copied' ? Check(h, ink, room.still) : Icon(h, 'failed', checkSize, ink),
      h.text
        .prop('numberOfLines', 1)
        .style({ fontSize: 12, lineHeight: 16, fontWeight: '600', color: ink, flexShrink: 1 })
        .children(copyFeedbackText(shown, target)),
    )
  const risen =
    room.still || shown === 'failed'
      ? badge
      : badge.pipe(
          Animation.style(
            { transform: [{ translateY: 0 }, { scale: 1 }] },
            Animation.timing({ duration: riseMs, easing: rises }),
            { transform: [{ translateY: risesFrom }, { scale: 0.93 }] },
          ),
          Animation.style({ opacity: 1 }, Animation.timing({ duration: riseMs, easing: settles }), {
            opacity: 0,
          }),
        )
  const frame = h.view
    .key(`feedback/${attempt}`)
    .prop('pointerEvents', 'none')
    .prop('importantForAccessibility', 'no-hide-descendants')
    .style({
      position: 'absolute',
      ...across(place.x, liftReach * room.fontScale, room.width, gap),
      ...(above ? { bottom: room.height - place.top + gap } : { top: place.bottom + gap }),
    })
  return (
    room.still
      ? frame
      : Animation.style(
          frame,
          { opacity: 0 },
          Animation.timing({ duration: fadeMs, delay: referenceFeedbackMs - fadeMs }),
          { opacity: 1 },
        )
  ).children(risen)
}

const TakesReaderFocus = Mount.makeStream('TakesReaderFocus', {}, (node: NativeNode) =>
  Stream.fromEffectDrain(Native.Host.useSync((host) => host.accessibilityEvent(node, 'focus'))),
)

const menuWidth = 186
const menuMargin = 8
const itemHeight = 40

const Menu = (
  h: H,
  owner: OwnerModel,
  room: Room,
  { pairingId, target, at }: Extract<ReferenceShown, { shown: 'menu' }>,
) => {
  const palette = owner.dark ? chatDark : chatLight
  const known = mentionsShown(owner, pairingId)(target)
  const opens = pressTarget(owner, { pairingId, target })
  const place = placeOf(at, room)
  const wide = Math.min(menuWidth * room.fontScale, room.width - 2 * menuMargin)
  const tall = (2 * itemHeight + 40) * room.fontScale
  const bottom = room.height - room.keyboard
  const below = place.bottom + gap + tall + menuMargin <= bottom
  const item = (key: string, label: string, icon: Native.NoTextInput<AppMessage, never>, press: AppMessage) =>
    Pressable(h, { onPress: press, props: { pressedStyle: { backgroundColor: palette.sunken } } })
      .key(key)
      .prop('accessible', true)
      .prop('accessibilityRole', 'menuitem')
      .prop('accessibilityLabel', label)
      .style({
        flexDirection: 'row',
        alignItems: 'center',
        gap: 8,
        minHeight: itemHeight,
        paddingHorizontal: 10,
        paddingVertical: 6,
        borderRadius: 6,
      })
      .children(
        h.view.style({ width: 18, alignItems: 'center' }).children(icon),
        h.text.style({ fontSize: 14, color: palette.text, flexShrink: 1 }).children(label),
      )
  return h.view
    .key('menu')
    .style({ position: 'absolute', left: 0, right: 0, top: 0, bottom: 0 })
    .children(
      Pressable(h, { onPress: AppMessage.ClosedReferenceMenu() })
        .key('backdrop')
        .prop('testID', 'reference-menu-backdrop')
        .prop('importantForAccessibility', 'no')
        .style({ position: 'absolute', left: 0, right: 0, top: 0, bottom: 0 }),
      h.view
        .key('items')
        .prop('testID', 'reference-menu')
        .prop('accessibilityViewIsModal', true)
        .on('accessibilityEscape', () => AppMessage.ClosedReferenceMenu())
        .style({
          position: 'absolute',
          left: Math.max(menuMargin, Math.min(room.width - wide - menuMargin, place.x - wide / 2)),
          width: wide,
          ...(below
            ? { top: place.bottom + gap }
            : { bottom: Math.max(room.keyboard, room.height - place.top + gap) }),
          padding: 5,
          borderRadius: 11,
          borderWidth: 1,
          borderColor: palette.line,
          backgroundColor: palette.surface,
          boxShadow: Css.boxShadow(
            `0 10px 28px ${owner.dark ? 'rgba(0, 0, 0, 0.47)' : 'rgba(16, 16, 43, 0.15)'}`,
          ),
        })
        .children(
          h.text
            .style({
              ...monospace,
              fontSize: 12,
              color: palette.muted,
              marginTop: 6,
              marginBottom: 3,
              marginHorizontal: 10,
            })
            .children(shortId(target) ?? ''),
          item(
            'copy',
            'Copy ID',
            Icon(h, 'copy', 16, palette.muted),
            AppMessage.PressedCopyReference({ target, at }),
          ).onMount(TakesReaderFocus()),
          item(
            'open',
            opens._tag === 'PressedSeed' ? 'Open seed' : 'Open agent',
            known.status === 'known' ? MarkPicture(h, known.mark, 16, {}) : null,
            opens,
          ),
        ),
    )
}

const Events = UiSchema.TaggedEnum({ Opened: {} })

/** The menu of a held seed or session, and the word that its id was copied, over every screen. A `Modal` draws over the one of the app, so it holds its own. */
export const ReferenceOverlay = Native.component({
  name: 'ReferenceOverlay',
  props: Schema.Struct({ menuOpen: Schema.Boolean }),
  model: Room,
  message: AppMessage,
  events: Events,
  reads: { owner: Owner },
}).make({
  init: () => ({ width: 0, height: 0, keyboard: 0, fontScale: 1, still: false }),
  update: ($, message) => {
    switch (message._tag) {
      case 'MeasuredOverlay':
        return $.evolve({ width: message.width, height: message.height })
      case 'ChangedKeyboard':
        return $.evolve({ keyboard: message.height })
      case 'MeasuredWindow':
        return $.evolve({ fontScale: message.fontScale })
      case 'LearnedReduceMotion':
        return $.evolve({ still: message.reduced })
      default: {
        const go = navigationOf(message)
        return go
          ? $.send(Owner, AppMessage.ClosedReferenceMenu()).emit(Events.Opened()).run(go)
          : isOwnerMessage(message)
            ? $.send(Owner, message)
            : $.model
      }
    }
  },
  subscriptions: ({ props: { menuOpen } }) => [
    menuOpen && BackHandler.onPress(AppMessage.ClosedReferenceMenu()),
    Keyboard.onChange((keyboard) => AppMessage.ChangedKeyboard({ height: keyboard?.height ?? 0 })),
    Dimensions.onChange(({ window: { width, fontScale } }) =>
      AppMessage.MeasuredWindow({ width, fontScale }),
    ),
    AccessibilityInfo.onChange('reduceMotion', (reduced) => AppMessage.LearnedReduceMotion({ reduced })),
  ],
  view: (h, room) => {
    const { owner } = h.reads
    const { reference } = owner
    return h.view
      .prop('pointerEvents', 'box-none')
      .prop('collapsable', false)
      .style({ position: 'absolute', left: 0, right: 0, top: 0, bottom: 0 })
      .on('layout', ({ layout }) =>
        AppMessage.MeasuredOverlay({ width: layout.width, height: layout.height }),
      )
      .children(
        reference === null
          ? null
          : reference.shown === 'menu'
            ? Menu(h, owner, room, reference)
            : Lift(h, owner, room, reference),
      )
  },
})
