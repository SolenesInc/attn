import { BackHandler, Pressable } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import { Schema } from 'effect'
import { Icon, type ChatIcon } from './chat/Marks'
import { AppMessage, isOwnerMessage, type AttachmentSource } from './model'
import { Owner } from './Owner'
import { chatDark, chatLight, readable, type ChatPalette, type H } from './ui'

const choices: ReadonlyArray<{
  readonly source: AttachmentSource
  readonly label: string
  readonly icon: ChatIcon
}> = [
  { source: 'photos', label: 'Photo Library', icon: 'photo' },
  { source: 'camera', label: 'Take photo', icon: 'camera' },
  { source: 'files', label: 'Choose file', icon: 'file' },
  { source: 'paste', label: 'Paste photo', icon: 'paste' },
]

const pressedStyle = { opacity: 0.65 }

const Row = (
  h: H,
  palette: ChatPalette,
  source: AttachmentSource,
  label: string,
  icon: ChatIcon,
  first: boolean,
) =>
  Pressable(h, {
    onPress: AppMessage.ChosenAttachSource({ source }),
    props: { pressedStyle },
  })
    .key(source)
    .prop('accessible', true)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      gap: 14,
      minHeight: 52,
      paddingHorizontal: 18,
      ...(first ? {} : { borderTopWidth: 1, borderTopColor: palette.line }),
    })
    .children(
      Icon(h, icon, 20, palette.accent),
      h.text.style({ fontSize: 16, fontWeight: '500', color: palette.text }).children(label),
    )

export const AttachSheet = Native.component({
  name: 'AttachSheet',
  props: Schema.Struct({ dark: Schema.Boolean }),
  model: Schema.Null,
  message: AppMessage,
  reads: { owner: Owner },
}).make({
  init: () => null,
  update: ($, message) => (isOwnerMessage(message) ? $.send(Owner, message) : $.model),
  subscriptions: () => [BackHandler.onPress(AppMessage.ClosedAttachSheet())],
  view: (h) => {
    const palette = h.props.dark ? chatDark : chatLight
    return h.view
      .key('attach-overlay')
      .style({
        position: 'absolute',
        left: 0,
        right: 0,
        top: 0,
        bottom: 0,
        justifyContent: 'flex-end',
      })
      .children(
        Pressable(h, { onPress: AppMessage.ClosedAttachSheet() })
          .key('backdrop')
          .prop('testID', 'attach-sheet-backdrop')
          .prop('accessibilityElementsHidden', true)
          .prop('importantForAccessibility', 'no')
          .style({
            position: 'absolute',
            left: 0,
            right: 0,
            top: 0,
            bottom: 0,
            backgroundColor: palette.shade,
          }),
        h.view
          .key('sheet')
          .prop('testID', 'attach-sheet')
          .prop('accessibilityViewIsModal', true)
          .style({
            ...readable,
            backgroundColor: palette.surface,
            borderTopLeftRadius: 20,
            borderTopRightRadius: 20,
            paddingTop: 14,
            paddingBottom: 16,
          })
          .children(
            h.text
              .prop('accessibilityRole', 'header')
              .style({
                fontSize: 15,
                fontWeight: '600',
                color: palette.muted,
                paddingHorizontal: 18,
                paddingBottom: 8,
              })
              .children('Attach'),
            ...choices.map(({ source, label, icon }, index) =>
              Row(h, palette, source, label, icon, index === 0),
            ),
            Pressable(h, {
              onPress: AppMessage.ClosedAttachSheet(),
              props: { pressedStyle },
            })
              .key('cancel')
              .prop('accessible', true)
              .prop('accessibilityRole', 'button')
              .prop('accessibilityLabel', 'Cancel')
              .style({
                marginTop: 8,
                marginHorizontal: 14,
                minHeight: 48,
                borderRadius: 12,
                backgroundColor: palette.sunken,
                alignItems: 'center',
                justifyContent: 'center',
              })
              .children(
                h.text.style({ fontSize: 16, fontWeight: '600', color: palette.text }).children('Cancel'),
              ),
          ),
      )
  },
})
