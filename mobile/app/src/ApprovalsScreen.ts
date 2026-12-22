import * as Native from '@effect/ui-native/Native'
import * as Subscription from '@effect/ui/Subscription'
import { clockTime, dayName } from 'attn-phone-core/chat/words'
import type { Home } from 'attn-phone-core/queue'
import { Schema, Stream } from 'effect'
import { ReadRules, RevokeRule, RevokeState } from './chat/ChatScreen'
import { days } from './chat/Clocks'
import { AppMessage, HeldRule, isOwnerMessage } from './model'
import { monospace } from './monospace'
import { Owner } from './Owner'
import { Page, pageScroll, paletteOf } from './Page'
import { mounted, navigationOf } from './routes'
import { Line, Main, QuietButton, where, type H, type Palette } from './ui'

const ApprovalsLocal = Schema.Struct({
  now: Schema.Finite,
  online: Schema.Boolean,
  rules: Schema.NullOr(Schema.Array(HeldRule)),
  failed: Schema.String,
  revokes: Schema.Record(Schema.String, RevokeState),
})
type ApprovalsLocal = typeof ApprovalsLocal.Type

const madeWhere = (home: Home, { madeIn }: HeldRule): string => {
  const session = home.sessions.find(({ id }) => id === madeIn)
  return session ? (session.crewMemberName ?? (session.title || session.id)) : 'a closed chat'
}

const Rule = (h: H, home: Home, local: ApprovalsLocal, rule: HeldRule, palette: Palette) => {
  const revoke = local.revokes[rule.id]
  return h.view
    .key(rule.id)
    .prop('testID', 'approval-rule')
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
      Main(h)
        .style({ gap: 2 })
        .children(
          h.text.style({ ...monospace, fontSize: 14, color: palette.text }).children(rule.pattern),
          Line(
            h,
            palette.muted,
            [
              rule.tool,
              rule.scope === 'always' ? 'Always, in every chat' : 'This session',
              `made in ${madeWhere(home, rule)}`,
              `${dayName(rule.madeAt, local.now)}, ${clockTime(rule.madeAt)}`,
            ].join(' · '),
          ),
          revoke?.status === 'failed'
            ? Line(h, palette.error, revoke.message).prop('accessibilityRole', 'alert')
            : null,
        ),
      QuietButton(
        h,
        palette,
        revoke?.status === 'sending' ? 'Revoking…' : 'Revoke',
        AppMessage.PressedRevokeRule({ answer: rule.id, ruleIds: [rule.id] }),
        !local.online || revoke?.status === 'sending',
      ),
    )
}

const Body = (h: H, home: Home, local: ApprovalsLocal, palette: Palette) => {
  const caption = (text: string) =>
    h.text.style({ fontSize: 13, color: palette.muted, marginHorizontal: 4 }).children(text)
  const { rules, failed, online } = local
  return h.view
    .style({ gap: 12, paddingTop: 12 })
    .children(
      h.text
        .prop('accessibilityRole', 'header')
        .style({ fontSize: 22, fontWeight: '700', color: palette.text })
        .children('Approvals'),
      caption(
        `Each rule lets the agents in ${where(home.pairing)}’s chats make the calls it matches without asking. After you revoke one, those calls ask again, except in a chat on YOLO.`,
      ),
      online ? null : caption(home.reason || `${home.pairing.homeName} is not connected.`),
      failed === ''
        ? null
        : h.view
            .style({ flexDirection: 'row', alignItems: 'center', gap: 12, marginHorizontal: 4 })
            .children(
              Main(h).children(Line(h, palette.error, failed).prop('accessibilityRole', 'alert')),
              QuietButton(h, palette, 'Try again', AppMessage.PressedReadRules(), !online),
            ),
      rules === null
        ? failed === '' && online
          ? caption('Reading the rules…')
          : null
        : rules.length === 0
          ? caption('No rules. Answering a call with This session or Always makes one.')
          : h.view
              .style({ backgroundColor: palette.surface, borderRadius: 12, overflow: 'hidden' })
              .children(...rules.map((rule) => Rule(h, home, local, rule, palette))),
    )
}

export const Approvals = Native.component({
  name: 'Approvals',
  props: Schema.Struct({ pairingId: Schema.String }),
  model: ApprovalsLocal,
  message: AppMessage,
  reads: { owner: { owner: Owner, onChange: () => AppMessage.ChangedOwner() } },
}).make({
  init: ($) => $.set({ now: 0, online: false, rules: null, failed: '', revokes: {} }).run(mounted),
  update: ($, message) => {
    const { pairingId } = $.props
    const read = ReadRules.make({ pairingId, answers: [] })
    switch (message._tag) {
      case 'Mounted':
      case 'ChangedOwner': {
        const home = $.reads.owner.homes.find(({ pairing }) => pairing.id === pairingId)
        const online = home?.status === 'online'
        if (online === $.model.online) return $.model
        return online ? $.evolve({ online, failed: '' }).run(read) : $.evolve({ online })
      }
      case 'ReachedDay':
        return $.evolve({ now: message.now })
      case 'PressedReadRules':
        return $.evolve({ failed: '' }).run(read)
      case 'SucceededReadRules':
        return $.evolve({ rules: message.rules, failed: '' })
      case 'FailedReadRules':
        return $.evolve({ failed: message.message })
      case 'PressedRevokeRule': {
        const { answer, ruleIds } = message
        return $.evolve({
          revokes: (revokes) => ({ ...revokes, [answer]: { status: 'sending' as const } }),
        }).run(RevokeRule.make({ pairingId, answer, ruleIds }))
      }
      case 'SucceededRevokeRule':
        return $.evolve({
          rules: (rules) => rules?.filter(({ id }) => id !== message.answer) ?? null,
        }).run(read)
      case 'FailedRevokeRule':
        return $.evolve({
          revokes: (revokes) => ({
            ...revokes,
            [message.answer]: { status: 'failed' as const, message: message.message },
          }),
        }).run(read)
      default: {
        const go = navigationOf(message)
        return go ? $.run(go) : isOwnerMessage(message) ? $.send(Owner, message) : $.model
      }
    }
  },
  subscriptions: () => [
    Subscription.make('days', days.pipe(Stream.map((now) => AppMessage.ReachedDay({ now })))),
  ],
  view: (h, local) => {
    const owner = h.reads.owner
    const palette = paletteOf(owner)
    const home = owner.homes.find(({ pairing }) => pairing.id === h.props.pairingId)
    return Page(
      h,
      owner,
      { back: '‹ Pairings' },
      pageScroll(h).children(home ? Body(h, home, local, palette) : null),
    )
  },
})
