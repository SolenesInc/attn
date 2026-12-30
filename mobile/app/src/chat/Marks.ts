import { Image } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import type { Pairing } from 'attn-phone-core/pairing'
import type { QueueSession } from 'attn-phone-core/queue'
import { chatIcons } from '../chatIcons.generated'
import { viewName } from '../native'
import type { ChatPalette, H, Palette } from '../ui'
import { ApprovalMark } from './Clocks'

export type ChatIcon = keyof typeof chatIcons

export const Icon = (h: H, icon: ChatIcon, size: number, color: string) =>
  Image(h, { source: { uri: chatIcons[icon].uri } }).style({
    width: size,
    height: size,
    tintColor: color,
    flexShrink: 0,
  })

export const turning = Native.defineView(
  () => new Native.ViewElement<any, never, Native.ViewEvents, 'attn-turn'>('attn-turn'),
  { viewName: () => viewName('AttnTurn') },
)

export const Spinner = (h: H, palette: Pick<Palette, 'line' | 'working'>, size: number) =>
  turning
    .prop('spins', true)
    .prop('testID', 'chat-spinner')
    .style({ width: size, height: size })
    .children(
      h.view.style({
        flex: 1,
        borderRadius: size / 2,
        borderWidth: 1.5,
        borderColor: palette.line,
        borderTopColor: palette.working,
      }),
    )

const markLabel = { working: 'Working', waiting: 'Waiting', idle: 'Idle' } as const

export const StateMark = (
  h: H,
  palette: ChatPalette,
  key: string,
  state: QueueSession['state'],
  live: boolean,
  failed = false,
) => {
  if (live && failed)
    return h.view
      .prop('testID', 'state-mark-failed')
      .prop('accessible', true)
      .prop('accessibilityLabel', 'Failed')
      .style({
        width: 9,
        height: 9,
        borderRadius: 4.5,
        backgroundColor: palette.error,
      })
  if (live && state === 'needs_approval')
    return h.view
      .prop('accessible', true)
      .prop('accessibilityLabel', 'Needs approval')
      .children(ApprovalMark(h, { key, props: { color: palette.approvalFill } }))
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
    session.agentName ?? session.agent,
    ...(homes > 1 ? [pairing.homeName, pairing.profileName] : []),
    ...(session.host ? [session.host] : []),
  ].join(' · ')

const fadeHeight = 28
const fadeStrips = 14

/** Each layer reaches the bottom, so rounding opens no gap, and together they grow opaque in even steps. */
export const Fade = (h: H, color: string) =>
  h.view
    .prop('pointerEvents', 'none')
    .style({ position: 'absolute', left: 0, right: 0, bottom: 0, height: fadeHeight })
    .children(
      ...Array.from({ length: fadeStrips }, (_, strip) =>
        h.view.key(String(strip)).style({
          position: 'absolute',
          left: 0,
          right: 0,
          top: (strip * fadeHeight) / fadeStrips,
          bottom: 0,
          backgroundColor: color,
          opacity: 1 / (fadeStrips - strip),
        }),
      ),
    )
