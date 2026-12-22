import { ActivityIndicator, Image } from '@effect/ui-native/kit'
import { harnessName } from 'attn-phone-core/chat/words'
import type { Pairing } from 'attn-phone-core/pairing'
import type { QueueSession } from 'attn-phone-core/queue'
import { chatIcons } from '../chatIcons.generated'
import type { ChatPalette, H } from '../ui'
import { ApprovalMark } from './Clocks'

export type ChatIcon = keyof typeof chatIcons

export const Icon = (h: H, icon: ChatIcon, size: number, color: string) =>
  Image(h, { source: { uri: chatIcons[icon].uri } }).style({
    width: size,
    height: size,
    tintColor: color,
    flexShrink: 0,
  })

export const Spinner = (h: H, palette: ChatPalette, size: number) =>
  h.view
    .style({ width: size, height: size, alignItems: 'center', justifyContent: 'center' })
    .children(
      h.view
        .style({ width: 20, height: 20, transform: [{ scale: size / 20 }] })
        .children(ActivityIndicator(h, { props: { size: 'small', color: palette.working } })),
    )

const markLabel = { working: 'Working', waiting: 'Waiting', idle: 'Idle' } as const

export const StateMark = (h: H, palette: ChatPalette, state: QueueSession['state'], live: boolean) => {
  if (live && state === 'needs_approval')
    return h.view
      .prop('accessible', true)
      .prop('accessibilityLabel', 'Needs approval')
      .children(ApprovalMark(h, { props: { color: palette.approvalFill } }))
  const shown = state === 'working' || state === 'waiting' ? state : 'idle'
  const mark = h.view.prop('accessible', true).prop('accessibilityLabel', live ? markLabel[shown] : 'Offline')
  if (!live)
    return mark.style({
      width: 9,
      height: 9,
      borderRadius: 4.5,
      borderWidth: 1.5,
      borderColor: palette.muted,
    })
  return mark.style({
    width: 9,
    height: 9,
    borderRadius: 4.5,
    backgroundColor: palette[shown],
  })
}

export const chatWhere = (pairing: Pairing, session: QueueSession, homes: number): string =>
  [
    harnessName(session.agent),
    ...(homes > 1 ? [pairing.homeName, pairing.profileName] : []),
    ...(session.host ? [session.host] : []),
  ].join(' · ')
