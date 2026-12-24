import { Pressable } from '@effect/ui-native/kit'
import {
  KnownPushBellScope,
  type Home,
  type KnownPushBellScope as Scope,
  type KnownPushLevel,
  type PushLevel,
  type SessionPushBell,
} from 'attn-phone-core/queue'
import { Schema } from 'effect'
import { AppMessage, type OpenSession, type OwnerModel } from './model'
import { composerKey } from './chatDrafts'
import { Line, QuietButton, type H, type Palette } from './ui'

export const BellLocal = Schema.Struct({
  bellOpen: Schema.Boolean,
  bellScope: KnownPushBellScope,
  bellDurationMs: Schema.NullOr(Schema.Finite),
})
export type BellLocal = typeof BellLocal.Type

export const closedBell: BellLocal = { bellOpen: false, bellScope: 'phone', bellDurationMs: null }

export const bellAfter = (local: BellLocal, message: AppMessage): Partial<BellLocal> | undefined => {
  switch (message._tag) {
    case 'PressedToggleBellMenu':
      return { bellOpen: !local.bellOpen }
    case 'PressedBellScope':
      return { bellScope: message.scope }
    case 'PressedBellDuration':
      return { bellDurationMs: message.durationMs }
    default:
      return undefined
  }
}

const bellLevelLabels: Record<PushLevel, string> = {
  all: 'All',
  attention: 'Attention',
  none: 'Muted',
  unknown: 'Custom',
}

export const bellButtonText = (bell: SessionPushBell | null): string =>
  bell ? (bell.level === 'attention' ? 'Attn' : bellLevelLabels[bell.level]) : 'Bell'

export const bellSaid = (bell: SessionPushBell | null): string =>
  bell ? `Notifications: ${bellLevelLabels[bell.level]}` : 'Notifications: Default'

const bellRemaining = (until: number, now: number): string => {
  if (now <= 0) return ''
  const minutes = Math.max(1, Math.ceil((until - now) / 60_000))
  if (minutes < 60) return `${minutes}m left`
  const hours = Math.floor(minutes / 60)
  const rem = minutes % 60
  return rem === 0 ? `${hours}h left` : `${hours}h ${rem}m left`
}

const bellDurations: ReadonlyArray<{ readonly label: string; readonly ms: number | null }> = [
  { label: '15m', ms: 15 * 60_000 },
  { label: '1h', ms: 60 * 60_000 },
  { label: '4h', ms: 4 * 60 * 60_000 },
  { label: 'Forever', ms: null },
]

const bellLevels: ReadonlyArray<{ readonly value: KnownPushLevel; readonly label: string }> = [
  { value: 'all', label: 'All' },
  { value: 'attention', label: 'Attention' },
  { value: 'none', label: 'Muted' },
]

const bellScopes: ReadonlyArray<{ readonly value: Scope; readonly label: string }> = [
  { value: 'phone', label: 'This phone' },
  { value: 'session', label: 'All phones' },
]

const ChoiceChip = (
  h: H,
  palette: Palette,
  label: string,
  selected: boolean,
  onPress: AppMessage,
  disabled = false,
) =>
  Pressable(h, { onPress, props: { disabled, pressedStyle: { opacity: 0.7 } } })
    .key(label)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .prop('accessibilityState', { selected, disabled })
    .style({
      paddingHorizontal: 10,
      paddingVertical: 6,
      borderRadius: 8,
      borderWidth: 1,
      borderColor: selected ? palette.accent : palette.line,
      backgroundColor: selected ? palette.accent : palette.page,
      opacity: disabled ? 0.5 : 1,
    })
    .children(
      h.text
        .style({ fontSize: 13, fontWeight: '600', color: selected ? 'white' : palette.text })
        .children(label),
    )

export const BellPanel = (
  h: H,
  palette: Palette,
  open: OpenSession,
  home: Home,
  bell: SessionPushBell | null,
  local: BellLocal,
  owner: OwnerModel,
) => {
  const key = composerKey(open)
  const request = owner.pushBellRequests[key]
  const busy = request?.status === 'sending' || home.status !== 'online'
  const status = bell
    ? [
        bellLevelLabels[bell.level],
        bell.scope === 'phone' ? 'This phone' : bell.scope === 'session' ? 'All phones' : '',
        bell.until !== null ? bellRemaining(bell.until, owner.now) : '',
      ]
        .filter(Boolean)
        .join(' · ')
    : `Default (${bellLevelLabels[home.pushPrefs.defaultLevel]})`
  const clearScope: Scope =
    bell?.scope === 'session' ? 'session' : bell?.scope === 'phone' ? 'phone' : local.bellScope
  return h.view
    .prop('testID', 'session-bell-panel')
    .style({
      gap: 8,
      paddingHorizontal: 12,
      paddingVertical: 10,
      backgroundColor: palette.surface,
      borderBottomWidth: 1,
      borderBottomColor: palette.line,
    })
    .children(
      h.view
        .style({ flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: 8 })
        .children(
          Line(h, palette.muted, `Notifications: ${status}`),
          bell
            ? QuietButton(
                h,
                palette,
                'Reset to default',
                AppMessage.PressedClearPushBell({ ...open, scope: clearScope }),
                busy,
              )
            : null,
        ),
      h.view
        .style({ flexDirection: 'row', gap: 6, flexWrap: 'wrap' })
        .children(
          ...bellScopes.map((option) =>
            ChoiceChip(
              h,
              palette,
              option.label,
              local.bellScope === option.value,
              AppMessage.PressedBellScope({ scope: option.value }),
              busy,
            ),
          ),
        ),
      h.view
        .style({ flexDirection: 'row', gap: 6, flexWrap: 'wrap' })
        .children(
          ...bellDurations.map((option) =>
            ChoiceChip(
              h,
              palette,
              option.label,
              local.bellDurationMs === option.ms,
              AppMessage.PressedBellDuration({ durationMs: option.ms }),
              busy,
            ),
          ),
        ),
      h.view.style({ flexDirection: 'row', gap: 6, flexWrap: 'wrap' }).children(
        ...bellLevels.map((option) =>
          ChoiceChip(
            h,
            palette,
            option.label,
            bell !== null && bell.level === option.value && bell.scope === local.bellScope,
            AppMessage.PressedSetPushBell({
              ...open,
              level: option.value,
              scope: local.bellScope,
              durationMs: local.bellDurationMs,
            }),
            busy,
          ),
        ),
      ),
      request?.status === 'failed'
        ? h.text
            .prop('accessibilityRole', 'alert')
            .style({ fontSize: 13, color: palette.error })
            .children(request.message)
        : null,
    )
}
