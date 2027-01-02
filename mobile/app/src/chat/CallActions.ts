import { Pressable } from '@effect/ui-native/kit'
import type { ChatCallAct } from 'attn-phone-core/chat/rows.generated'
import { AppMessage } from '../model'
import type { ChatPalette, H } from '../ui'
import { Icon } from './Marks'

export const actKey = (call: string, act: ChatCallAct): string => `${act}/${call}`

const acts = [
  { act: 'background', label: 'Move to background' },
  { act: 'stop', label: 'Stop' },
] as const

const size = 14

const ActIcon = (h: H, palette: ChatPalette, act: ChatCallAct) =>
  act === 'background'
    ? Icon(h, 'background', size, palette.muted)
    : h.view.style({ width: 10, height: 10, borderRadius: 2, backgroundColor: palette.muted })

export type Acting = {
  /** The acts that were sent and not refused, by `actKey`. */
  readonly sent: ReadonlySet<string>
  readonly canAct: boolean
}

/** What the user can do with one call alone, or nothing while the home offers nothing. */
export const CallActions = (
  h: H,
  palette: ChatPalette,
  { sent, canAct }: Acting,
  call: { readonly id: string; readonly said: string; readonly can?: ReadonlyArray<ChatCallAct> },
) => {
  const offered = acts.filter(({ act }) => call.can?.includes(act))
  if (offered.length === 0) return null
  return h.view
    .key('actions')
    .prop('testID', 'chat-call-actions')
    .style({ flexDirection: 'row', flexWrap: 'wrap', gap: 8 })
    .children(
      ...offered.map(({ act, label }) => {
        const busy = sent.has(actKey(call.id, act))
        const disabled = busy || !canAct
        return Pressable(h, {
          onPress: () => AppMessage.PressedCallAct({ call: call.id, act, requestId: crypto.randomUUID() }),
          props: { disabled, hitSlop: 5, pressedStyle: { opacity: 0.6 } },
        })
          .key(act)
          .prop('accessible', true)
          .prop('accessibilityRole', 'button')
          .prop('accessibilityLabel', `${label}: ${call.said}`)
          .prop('accessibilityState', { disabled, busy })
          .style({
            flexDirection: 'row',
            alignItems: 'center',
            gap: 6,
            minHeight: 34,
            maxWidth: '100%',
            paddingHorizontal: 11,
            borderRadius: 10,
            borderWidth: 1,
            borderColor: palette.line,
            opacity: disabled ? 0.45 : 1,
          })
          .children(
            ActIcon(h, palette, act),
            h.text
              .style({ flexShrink: 1, fontSize: 13, fontWeight: '600', color: palette.text })
              .children(label),
          )
      }),
    )
}
