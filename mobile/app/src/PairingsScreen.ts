import { Pressable } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import { homeChatApi, homePushBellApi, homePushRulesApi } from 'attn-phone-core/link'
import { isPushPaused, type Home, type KnownPushLevel } from 'attn-phone-core/queue'
import { Schema } from 'effect'
import { AppMessage, isOwnerMessage, type AfterSettling, type Forget, type OwnerModel } from './model'
import { Owner } from './Owner'
import { ListPlace, listNavigationOf } from './routes'
import { Page, PushNotes, Unreadable, pageScroll, paletteOf } from './Page'
import { Line, Main, PrimaryButton, QuietButton, Title, where, type H, type Palette } from './ui'

export const ForgetWarning = (h: H, palette: Palette, forget: Forget | undefined) =>
  forget?.status === 'unrevoked'
    ? Line(h, palette.error, forget.message).prop('accessibilityRole', 'alert')
    : null

export const ForgetButtons = (h: H, palette: Palette, pairingId: string, forget: Forget | undefined) =>
  forget?.status === 'unrevoked'
    ? h.view
        .style({ flexDirection: 'row', gap: 16 })
        .children(
          QuietButton(h, palette, 'Keep', AppMessage.PressedKeepPairing({ pairingId })),
          QuietButton(h, palette, 'Forget anyway', AppMessage.PressedForgetAnyway({ pairingId })),
        )
    : QuietButton(
        h,
        palette,
        forget?.status === 'revoking' ? 'Forgetting…' : 'Forget',
        AppMessage.PressedForget({ pairingId }),
        forget?.status === 'revoking',
      )

const homeStatusText = (home: Home, now: number): string => {
  const base =
    home.status === 'online' ? 'online' : home.status === 'connecting' ? 'connecting…' : home.reason
  if (home.api >= homePushBellApi && isPushPaused(home.pushPrefs, now))
    return `${base} · notifications paused`
  return base
}

const defaultLevels: ReadonlyArray<{ readonly value: KnownPushLevel; readonly label: string }> = [
  { value: 'all', label: 'All' },
  { value: 'attention', label: 'Attention' },
  { value: 'none', label: 'Muted' },
]

const PrefChip = (
  h: H,
  palette: Palette,
  label: string,
  selected: boolean,
  disabled: boolean,
  onPress: AppMessage,
) =>
  Pressable(h, { onPress, props: { disabled, pressedStyle: { opacity: 0.7 } } })
    .key(label)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .prop('accessibilityState', { selected, disabled })
    .style({
      paddingHorizontal: 9,
      paddingVertical: 5,
      borderRadius: 8,
      borderWidth: 1,
      borderColor: selected ? palette.accent : palette.line,
      backgroundColor: selected ? palette.accent : palette.page,
      opacity: disabled ? 0.5 : 1,
    })
    .children(
      h.text
        .style({ fontSize: 12, fontWeight: '600', color: selected ? 'white' : palette.text })
        .children(label),
    )

const PairingPushControls = (h: H, owner: OwnerModel, home: Home, palette: Palette) => {
  if (home.api < homePushBellApi) return null
  const request = owner.pushPrefsRequests[home.pairing.id]
  const disabled = home.status !== 'online' || request?.status === 'sending'
  const paused = isPushPaused(home.pushPrefs, owner.now)
  const approvals = home.api >= homeChatApi
  const levels = h.view
    .style({ flexDirection: 'row', gap: 6, flexWrap: 'wrap' })
    .children(
      ...defaultLevels.map((option) =>
        PrefChip(
          h,
          palette,
          option.label,
          home.pushPrefs.defaultLevel === option.value,
          disabled,
          AppMessage.PressedSetPushPrefs({ pairingId: home.pairing.id, defaultLevel: option.value }),
        ),
      ),
    )
  const links = [
    home.api >= homePushRulesApi
      ? QuietButton(
          h,
          palette,
          'Notifications',
          AppMessage.PressedNotifications({ pairingId: home.pairing.id }),
        )
      : null,
    approvals
      ? QuietButton(h, palette, 'Approvals', AppMessage.PressedApprovals({ pairingId: home.pairing.id }))
      : null,
    QuietButton(
      h,
      palette,
      paused ? 'Resume' : 'Pause',
      AppMessage.PressedSetPushPrefs({ pairingId: home.pairing.id, paused: !paused }),
      disabled,
    ),
  ]
  const line = { flexDirection: 'row', alignItems: 'center', flexWrap: 'wrap' } as const
  return h.view
    .style({ gap: 6, marginTop: 8 })
    .children(
      approvals
        ? levels
        : h.view.style({ ...line, justifyContent: 'space-between', gap: 8 }).children(levels, ...links),
      approvals ? h.view.style({ ...line, gap: 20 }).children(...links) : null,
      request?.status === 'failed'
        ? Line(h, palette.error, request.message).prop('accessibilityRole', 'alert')
        : null,
    )
}

const afterSettlingChoices: ReadonlyArray<{ readonly value: AfterSettling; readonly label: string }> = [
  { value: 'next', label: 'Open the next agent' },
  { value: 'queue', label: 'Go back to the queue' },
]

const RadioMark = (h: H, palette: Palette, checked: boolean) =>
  h.view
    .style({
      width: 22,
      height: 22,
      borderRadius: 11,
      borderWidth: 2,
      borderColor: checked ? palette.accent : palette.muted,
      alignItems: 'center',
      justifyContent: 'center',
    })
    .children(
      checked
        ? h.view.style({ width: 12, height: 12, borderRadius: 6, backgroundColor: palette.accent })
        : null,
    )

const AfterSettlingChoice = (h: H, owner: OwnerModel, palette: Palette) =>
  h.view
    .key('after-settling')
    .style({ gap: 8 })
    .children(
      h.text
        .prop('accessibilityRole', 'header')
        .style({ fontSize: 17, fontWeight: '600', color: palette.text, marginHorizontal: 4 })
        .children('After you settle an agent'),
      h.view
        .prop('accessibilityRole', 'radiogroup')
        .prop('accessibilityLabel', 'After you settle an agent')
        .style({ backgroundColor: palette.surface, borderRadius: 12, overflow: 'hidden' })
        .children(
          ...afterSettlingChoices.map(({ value, label }, index) =>
            Pressable(h, {
              onPress: AppMessage.PressedAfterSettling({ choice: value }),
              props: { pressedStyle: { opacity: 0.6 } },
            })
              .key(value)
              .prop('accessible', true)
              .prop('accessibilityRole', 'radio')
              .prop('accessibilityLabel', label)
              .prop('accessibilityState', { checked: owner.afterSettling === value })
              .style({
                flexDirection: 'row',
                alignItems: 'center',
                gap: 12,
                minHeight: 48,
                paddingHorizontal: 14,
                paddingVertical: 10,
                borderTopWidth: index === 0 ? 0 : 1,
                borderTopColor: palette.line,
              })
              .children(
                h.text.style({ flex: 1, fontSize: 16, color: palette.text }).children(label),
                RadioMark(h, palette, owner.afterSettling === value),
              ),
          ),
        ),
      h.text
        .style({ fontSize: 13, color: palette.muted, marginHorizontal: 4 })
        .children(
          'Also when your last answer finishes an agent. When no other agent waits, you go back to the queue.',
        ),
    )

const PairingsBody = (h: H, owner: OwnerModel, palette: Palette) => {
  const pairing = owner.pairingFlow === 'pairing'
  return h.view.style({ gap: 16, paddingTop: 12 }).children(
    Unreadable(h, owner, palette),
    owner.homes.length === 0
      ? null
      : h.view.style({ backgroundColor: palette.surface, borderRadius: 12, overflow: 'hidden' }).children(
          ...owner.homes.map((home) =>
            h.view
              .key(home.pairing.id)
              .prop('testID', 'pairing-row')
              .style({
                paddingVertical: 12,
                paddingHorizontal: 14,
                borderBottomWidth: 1,
                borderBottomColor: palette.line,
              })
              .children(
                h.view
                  .style({ flexDirection: 'row', alignItems: 'center', gap: 12 })
                  .children(
                    Main(h).children(
                      Title(h, palette, palette.text, where(home.pairing), false),
                      Line(h, palette.muted, homeStatusText(home, owner.now)),
                      ForgetWarning(h, palette, owner.forgets[home.pairing.id]),
                    ),
                    ForgetButtons(h, palette, home.pairing.id, owner.forgets[home.pairing.id]),
                  ),
                PairingPushControls(h, owner, home, palette),
              ),
          ),
        ),
    owner.homes.length === 0
      ? null
      : h.text
          .style({ fontSize: 13, color: palette.muted, marginHorizontal: 4 })
          .children(
            'Forget revokes this phone on its home, which stops the home’s notifications, then removes the pairing from this phone.',
          ),
    owner.homes.length === 0 ? null : AfterSettlingChoice(h, owner, palette),
    PrimaryButton(
      h,
      palette,
      pairing ? 'Pairing…' : 'Scan a pairing code',
      AppMessage.PressedScan(),
      pairing,
    ),
    h.view.style({ gap: 8 }).children(
      h.text
        .style({ fontSize: 13, color: palette.muted, marginHorizontal: 4 })
        .children('Or paste the code’s text'),
      h.input
        .value(owner.typedCode)
        .placeholder('Pairing code')
        .prop('multiline', true)
        .prop('autoCorrect', false)
        .prop('autoCapitalize', 'none')
        .prop('accessibilityLabel', 'Pairing code')
        .prop('placeholderTextColor', palette.muted)
        .style({
          minHeight: 72,
          borderWidth: 1,
          borderColor: palette.line,
          borderRadius: 12,
          padding: 12,
          fontSize: 14,
          color: palette.text,
          backgroundColor: palette.surface,
        })
        .on('input', ({ value }) => AppMessage.UpdatedTypedCode({ value })),
      PrimaryButton(
        h,
        palette,
        pairing ? 'Pairing…' : 'Pair',
        AppMessage.SubmittedTypedCode(),
        pairing || owner.typedCode.trim() === '',
      ),
    ),
    owner.pairingMessage
      ? h.text
          .prop('accessibilityRole', owner.pairingFlow === 'failed' ? 'alert' : 'text')
          .style({
            fontSize: 14,
            color: owner.pairingFlow === 'failed' ? palette.error : palette.muted,
            marginHorizontal: 4,
          })
          .children(owner.pairingMessage)
      : null,
  )
}

export const Pairings = Native.component({
  name: 'Pairings',
  props: Schema.Struct({ place: ListPlace }),
  model: Schema.Null,
  message: AppMessage,
  reads: { owner: Owner },
}).make({
  init: () => null,
  update: ($, message) => {
    const go = listNavigationOf(message, $.props.place)
    return go ? $.run(go) : isOwnerMessage(message) ? $.send(Owner, message) : $.model
  },
  view: (h) => {
    const owner = h.reads.owner
    const palette = paletteOf(owner)
    return Page(
      h,
      owner,
      { title: 'Pairings' },
      pageScroll(h).children(PushNotes(h, owner, palette), PairingsBody(h, owner, palette)),
    )
  },
})
