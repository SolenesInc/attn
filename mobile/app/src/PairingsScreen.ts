import * as Native from '@effect/ui-native/Native'
import type { Home } from 'attn-phone-core/queue'
import { Schema } from 'effect'
import { AppMessage, isOwnerMessage, type Forget, type OwnerModel } from './model'
import { Owner } from './Owner'
import { navigationOf } from './routes'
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

const homeStatusText = (home: Home): string =>
  home.status === 'online' ? 'online' : home.status === 'connecting' ? 'connecting…' : home.reason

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
                flexDirection: 'row',
                alignItems: 'center',
                gap: 12,
                paddingVertical: 12,
                paddingHorizontal: 14,
                borderBottomWidth: 1,
                borderBottomColor: palette.line,
              })
              .children(
                Main(h).children(
                  Title(h, palette, palette.text, where(home.pairing), false),
                  Line(h, palette.muted, homeStatusText(home)),
                  ForgetWarning(h, palette, owner.forgets[home.pairing.id]),
                ),
                ForgetButtons(h, palette, home.pairing.id, owner.forgets[home.pairing.id]),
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
  model: Schema.Null,
  message: AppMessage,
  reads: { owner: Owner },
}).make({
  init: () => null,
  update: ($, message) => {
    const go = navigationOf(message)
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
