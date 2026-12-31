import { Image } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import type { ChatCallRow } from 'attn-phone-core/chat/rows.generated'
import type { Pairing } from 'attn-phone-core/pairing'
import type { QueueSession } from 'attn-phone-core/queue'
import { chatIcons } from '../chatIcons.generated'
import type { OwnerModel } from '../model'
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

export const callIcon = ({ kind, server }: ChatCallRow): ChatIcon => (server ? 'other' : kind)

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

export const logoUriOf = (logos: OwnerModel['logos'], hash: string | null): string | null =>
  hash === null ? null : (logos[hash] ?? null)

export const sessionStateLabel = (state: QueueSession['state'], live: boolean, failed = false): string => {
  if (!live) return 'Offline'
  if (failed) return 'Failed'
  if (state === 'needs_approval') return 'Needs approval'
  return state === 'working' || state === 'waiting' ? markLabel[state] : 'Idle'
}

export type SessionMarkProps = {
  readonly state: QueueSession['state']
  readonly live: boolean
  readonly failed?: boolean
  readonly logoUri: string | null
  readonly size: number
  readonly ground: string
  readonly accessible?: boolean
}

export const SessionMark = (
  h: H,
  palette: ChatPalette,
  { state, live, failed = false, logoUri, size, ground, accessible = true }: SessionMarkProps,
) => {
  const uri = logoUri ?? chatIcons.agent.uri
  const cut = Math.max(8, Math.round(size * 0.625))
  const bare = Math.max(10, Math.round(size * 0.84))
  const corner = Math.max(3, Math.round(size * 0.28))

  const box = (extraStyle: Record<string, unknown>, iconSize: number, tintColor: string, id?: string) => {
    const view = h.view
      .style({
        width: size,
        height: size,
        alignItems: 'center',
        justifyContent: 'center',
        flexShrink: 0,
        ...extraStyle,
      })
      .children(
        Image(h, { source: { uri } }).style({
          width: iconSize,
          height: iconSize,
          tintColor,
          flexShrink: 0,
        }),
      )
    const identified = id === undefined ? view : view.prop('testID', id)
    return accessible
      ? identified.prop('accessible', true).prop('accessibilityLabel', sessionStateLabel(state, live, failed))
      : identified
  }

  if (!live)
    return box(
      { borderRadius: size / 2, borderWidth: 1.5, borderColor: palette.offline },
      cut,
      palette.offline,
    )
  if (failed)
    return box({ borderRadius: size / 2, backgroundColor: palette.error }, cut, ground, 'state-mark-failed')
  if (state === 'needs_approval')
    return box({ borderRadius: corner, backgroundColor: palette.approvalFill }, cut, ground)
  if (state === 'waiting')
    return box({ borderRadius: size / 2, backgroundColor: palette.waiting }, cut, ground)
  if (state === 'working')
    return box({ borderRadius: size / 2, backgroundColor: palette.workingWash }, cut, palette.working)
  return box({}, bare, palette.idle)
}

export const BotStateMark = (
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
  if (live && state === 'needs_approval') return ToolApprovalMark(h, palette, key)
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

export const ToolApprovalMark = (h: H, palette: ChatPalette, key: string) =>
  h.view
    .prop('accessible', true)
    .prop('accessibilityLabel', 'Needs approval')
    .children(ApprovalMark(h, { key, props: { color: palette.approvalFill } }))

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
