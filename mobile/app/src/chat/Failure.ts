import { Pressable } from '@effect/ui-native/kit'
import type { ChatFailureView, PressFailure } from 'attn-phone-core/chat/failure'
import { AppMessage } from '../model'
import { monospace } from '../monospace'
import { readable, type ChatPalette, type H } from '../ui'
import { Icon, turning } from './Marks'

const pressedStyle = { opacity: 0.6 }

const DetailsBox = (h: H, palette: ChatPalette, text: string, testID: string) =>
  h.text
    .key('details-box')
    .prop('testID', testID)
    .prop('selectable', true)
    .style({
      ...monospace,
      fontSize: 13,
      lineHeight: 19,
      color: palette.error,
      backgroundColor: palette.errorFill,
      borderWidth: 1,
      borderColor: palette.errorBorder,
      borderRadius: 10,
      overflow: 'hidden',
      paddingHorizontal: 12,
      paddingVertical: 9,
    })
    .children(text)

const CloseButton = (
  h: H,
  palette: ChatPalette,
  onPress: AppMessage | (() => AppMessage),
  testID: string,
  disabled = false,
) =>
  Pressable(h, { onPress, props: { disabled, hitSlop: 8, pressedStyle } })
    .key('dismiss')
    .prop('testID', testID)
    .prop('accessible', true)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', 'Dismiss')
    .prop('accessibilityState', { disabled })
    .style({
      width: 32,
      height: 32,
      alignItems: 'center',
      justifyContent: 'center',
      flexShrink: 0,
      opacity: disabled ? 0.35 : 1,
    })
    .children(Icon(h, 'close', 16, palette.muted))

const DetailsToggle = (
  h: H,
  palette: ChatPalette,
  open: boolean,
  onPress: AppMessage,
  testID: string,
  flushLeft = false,
) =>
  Pressable(h, { onPress, props: { hitSlop: 6, pressedStyle } })
    .key('details-toggle')
    .prop('testID', testID)
    .prop('accessible', true)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', open ? 'Hide details' : 'Details')
    .prop('accessibilityState', { expanded: open })
    .style({
      minHeight: 34,
      paddingLeft: flushLeft ? 0 : 8,
      paddingRight: 8,
      justifyContent: 'center',
      borderRadius: 8,
    })
    .children(
      h.text
        .style({ fontSize: 13, fontWeight: '600', color: palette.muted })
        .children(open ? 'Hide details' : 'Details'),
    )

const CompactButton = (h: H, palette: ChatPalette, disabled: boolean, testID: string) =>
  Pressable(h, {
    onPress: () => AppMessage.PressedCompactChat({ requestId: crypto.randomUUID() }),
    props: { disabled, hitSlop: 4, pressedStyle: { opacity: 0.7 } },
  })
    .key('compact')
    .prop('testID', testID)
    .prop('accessible', true)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', 'Compact')
    .prop('accessibilityState', { disabled })
    .style({
      minHeight: 34,
      paddingHorizontal: 14,
      borderRadius: 9,
      backgroundColor: palette.accent,
      alignItems: 'center',
      justifyContent: 'center',
      opacity: disabled ? 0.45 : 1,
    })
    .children(h.text.style({ fontSize: 13, fontWeight: '600', color: palette.onAccent }).children('Compact'))

const FailedCircle = (h: H, palette: ChatPalette) =>
  h.view
    .prop('accessibilityElementsHidden', true)
    .prop('importantForAccessibility', 'no-hide-descendants')
    .style({
      width: 18,
      height: 18,
      borderRadius: 9,
      borderWidth: 1.5,
      borderColor: palette.error,
      alignItems: 'center',
      justifyContent: 'center',
      flexShrink: 0,
    })
    .children(Icon(h, 'close', 10, palette.error))

export const FailureCard = (
  h: H,
  palette: ChatPalette,
  failure: ChatFailureView,
  options: {
    readonly key: string
    readonly open: boolean
    readonly canAct: boolean
    readonly dismissing: boolean
    readonly compacting: boolean
  },
) => {
  const { key, open, canAct, dismissing, compacting } = options
  const hasDetails = failure.details !== undefined
  const hasFooter = failure.compacts || hasDetails
  return h.view
    .prop('testID', 'chat-failure-card')
    .style({
      marginTop: 10,
      borderRadius: 16,
      borderWidth: 1,
      borderColor: palette.errorBorder,
      backgroundColor: palette.errorFill,
      padding: 14,
      gap: 10,
    })
    .children(
      h.view.style({ flexDirection: 'row', alignItems: 'flex-start', gap: 8 }).children(
        h.text
          .prop('testID', 'chat-end')
          .style({ flex: 1, fontSize: 15, lineHeight: 21, fontWeight: '600', color: palette.error })
          .children(failure.sentence),
        CloseButton(
          h,
          palette,
          () => AppMessage.PressedDismissFailure({ requestId: crypto.randomUUID() }),
          'chat-failure-dismiss',
          dismissing,
        ),
      ),
      open && hasDetails ? DetailsBox(h, palette, failure.details!, 'chat-failure-details') : null,
      hasFooter
        ? h.view
            .style({ flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: 8 })
            .children(
              failure.compacts
                ? CompactButton(h, palette, !canAct || compacting, 'chat-failure-compact')
                : null,
              hasDetails
                ? DetailsToggle(
                    h,
                    palette,
                    open,
                    AppMessage.PressedChatFold({ key }),
                    'chat-failure-details-toggle',
                    !failure.compacts,
                  )
                : null,
            )
        : null,
    )
}

export const FailureLine = (
  h: H,
  palette: ChatPalette,
  failure: ChatFailureView,
  options: { readonly key: string; readonly open: boolean; readonly dismissing: boolean },
) => {
  const { key, open, dismissing } = options
  const hasDetails = failure.details !== undefined
  const inside = [
    Icon(h, 'close', 14, palette.error),
    h.text
      .prop('testID', 'chat-end')
      .style({ flex: 1, fontSize: 14, lineHeight: 20, color: palette.error })
      .children(failure.sentence),
    hasDetails ? turning.prop('angle', open ? 90 : 0).children(Icon(h, 'chevron', 14, palette.muted)) : null,
  ]
  const rowContent = hasDetails
    ? Pressable(h, { onPress: AppMessage.PressedChatFold({ key }), props: { pressedStyle } })
        .prop('accessibilityRole', 'button')
        .prop('accessibilityState', { expanded: open })
        .style({ flex: 1, flexDirection: 'row', alignItems: 'center', gap: 8, minHeight: 36 })
        .children(...inside)
    : h.view
        .style({ flex: 1, flexDirection: 'row', alignItems: 'center', gap: 8, minHeight: 36 })
        .children(...inside)
  return h.view
    .prop('testID', 'chat-failure-line')
    .style({ paddingTop: 10, gap: 6 })
    .children(
      h.view
        .style({ flexDirection: 'row', alignItems: 'center', gap: 4 })
        .children(
          rowContent,
          failure.marksChat
            ? CloseButton(
                h,
                palette,
                () => AppMessage.PressedDismissFailure({ requestId: crypto.randomUUID() }),
                'chat-failure-dismiss',
                dismissing,
              )
            : null,
        ),
      open && hasDetails ? DetailsBox(h, palette, failure.details!, 'chat-failure-details') : null,
    )
}

const BarFrame = (
  h: H,
  palette: ChatPalette,
  options: {
    readonly key: string
    readonly testID: string
    readonly sentence: string
    readonly details?: string
    readonly open: boolean
    readonly onToggleDetails: AppMessage
    readonly onDismiss: AppMessage | (() => AppMessage)
    readonly dismissDisabled?: boolean
    readonly compacts?: { readonly disabled: boolean }
  },
) => {
  const hasDetails = options.details !== undefined
  const hasExtraRow = options.compacts !== undefined
  const detailsToggle = hasDetails
    ? DetailsToggle(h, palette, options.open, options.onToggleDetails, `${options.testID}-details-toggle`)
    : null
  return h.view
    .key(options.key)
    .style({ paddingHorizontal: 12, paddingBottom: 6 })
    .children(
      h.view
        .prop('testID', options.testID)
        .prop('accessibilityRole', 'alert')
        .prop('accessibilityLiveRegion', 'polite')
        .style({
          ...readable,
          borderRadius: 14,
          borderWidth: 1,
          borderColor: palette.errorBorder,
          backgroundColor: palette.errorFill,
          paddingHorizontal: 12,
          paddingVertical: 8,
          gap: 8,
        })
        .children(
          h.view
            .style({ flexDirection: 'row', alignItems: 'center', gap: 8 })
            .children(
              FailedCircle(h, palette),
              h.text
                .prop('testID', `${options.testID}-sentence`)
                .style({ flex: 1, fontSize: 14, lineHeight: 19, fontWeight: '500', color: palette.error })
                .children(options.sentence),
              !hasExtraRow ? detailsToggle : null,
              CloseButton(
                h,
                palette,
                options.onDismiss,
                `${options.testID}-dismiss`,
                options.dismissDisabled,
              ),
            ),
          hasExtraRow
            ? h.view
                .style({
                  flexDirection: 'row',
                  flexWrap: 'wrap',
                  alignItems: 'center',
                  gap: 8,
                  paddingLeft: 26,
                })
                .children(
                  CompactButton(h, palette, options.compacts!.disabled, `${options.testID}-compact`),
                  detailsToggle,
                )
            : null,
          options.open && hasDetails
            ? DetailsBox(h, palette, options.details!, `${options.testID}-details`)
            : null,
        ),
    )
}

export const StandingFailureBar = (
  h: H,
  palette: ChatPalette,
  failure: ChatFailureView,
  options: {
    readonly key: string
    readonly open: boolean
    readonly canAct: boolean
    readonly dismissing: boolean
    readonly compacting: boolean
  },
) =>
  BarFrame(h, palette, {
    key: 'standing-failure-bar',
    testID: 'chat-failure-bar',
    sentence: failure.sentence,
    ...(failure.details === undefined ? {} : { details: failure.details }),
    open: options.open,
    onToggleDetails: AppMessage.PressedChatFold({ key: options.key }),
    onDismiss: () => AppMessage.PressedDismissFailure({ requestId: crypto.randomUUID() }),
    dismissDisabled: options.dismissing,
    ...(failure.compacts ? { compacts: { disabled: !options.canAct || options.compacting } } : {}),
  })

export const PickFailureBar = (
  h: H,
  palette: ChatPalette,
  failure: ChatFailureView,
  options: { readonly key: string; readonly open: boolean; readonly dismissing: boolean },
) =>
  BarFrame(h, palette, {
    key: 'pick-failure-bar',
    testID: 'chat-pick-failure-bar',
    sentence: failure.sentence,
    ...(failure.details === undefined ? {} : { details: failure.details }),
    open: options.open,
    onToggleDetails: AppMessage.PressedChatFold({ key: options.key }),
    onDismiss: () => AppMessage.PressedDismissFailure({ requestId: crypto.randomUUID(), target: 'pick' }),
    dismissDisabled: options.dismissing,
  })

export const PressFailureBar = (
  h: H,
  palette: ChatPalette,
  failure: PressFailure,
  options: { readonly open: boolean },
) =>
  BarFrame(h, palette, {
    key: 'press-failure-bar',
    testID: 'chat-press-bar',
    sentence: failure.sentence,
    ...(failure.details === undefined ? {} : { details: failure.details }),
    open: options.open,
    onToggleDetails: AppMessage.PressedTogglePressDetails(),
    onDismiss: AppMessage.PressedDismissPressFailure(),
  })
