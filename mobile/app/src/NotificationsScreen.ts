import { Pressable } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import { pushRoles, type Home, type PushNotify, type PushRole, type PushRules } from 'attn-phone-core/queue'
import { Schema } from 'effect'
import { AppMessage, isOwnerMessage, type OwnerModel } from './model'
import { Owner } from './Owner'
import { navigationOf } from './routes'
import { Page, pageScroll, paletteOf } from './Page'
import { RoleMarkView, roleMark, type RoleMark } from './RoleMark'
import { Line, Main, where, type H, type Palette } from './ui'

const notifyChoices: ReadonlyArray<{ readonly value: PushNotify; readonly label: string }> = [
  { value: 'all', label: 'All agents' },
  { value: 'roles', label: 'Chosen roles' },
  { value: 'none', label: 'None' },
]

const roleNames: Record<PushRole, string> = {
  crew: 'Chief & crew',
  orchestrator: 'Orchestrator',
  builder: 'Builder',
  pathfinder: 'Pathfinder',
  prototyper: 'Prototyper',
  other: 'Other agents',
}

const markOf = (role: PushRole): RoleMark | null =>
  role === 'crew'
    ? roleMark({ icon: null, png: null }, null)
    : role === 'other'
      ? null
      : roleMark(null, { name: roleNames[role], builtin: role, icon: null })

const withNotify = (rules: PushRules, notify: PushNotify): PushRules => ({
  ...rules,
  notify,
  roles: notify === 'roles' ? pushRoles : [],
})

const withRole = (rules: PushRules, role: PushRole): PushRules => {
  const roles = pushRoles.filter((r) => (r === role) !== rules.roles.includes(r))
  return { ...rules, notify: roles.length === 0 ? 'none' : 'roles', roles }
}

const Row = (
  h: H,
  palette: Palette,
  label: string,
  checked: boolean,
  disabled: boolean,
  onPress: AppMessage | null,
  mark: RoleMark | null,
) =>
  Pressable(h, { ...(onPress ? { onPress } : {}), props: { disabled, pressedStyle: { opacity: 0.6 } } })
    .key(label)
    .prop('accessibilityRole', 'switch')
    .prop('accessibilityLabel', label)
    .prop('accessibilityState', { checked, disabled })
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      gap: 10,
      paddingVertical: 12,
      paddingHorizontal: 14,
      borderBottomWidth: 1,
      borderBottomColor: palette.line,
      opacity: disabled ? 0.5 : 1,
    })
    .children(
      h.view.style({ width: 15 }).children(mark ? RoleMarkView(h, palette, mark, true) : null),
      Main(h).children(h.text.style({ fontSize: 16, color: palette.text }).children(label)),
      h.view
        .style({
          width: 22,
          height: 22,
          borderRadius: 11,
          borderWidth: 2,
          borderColor: checked ? palette.accent : palette.line,
          backgroundColor: checked ? palette.accent : 'transparent',
        })
        .prop('importantForAccessibility', 'no'),
    )

const Group = (h: H, palette: Palette, ...rows: ReadonlyArray<ReturnType<typeof Row> | null>) =>
  h.view.style({ backgroundColor: palette.surface, borderRadius: 12, overflow: 'hidden' }).children(...rows)

const Body = (h: H, owner: OwnerModel, home: Home, rules: PushRules, palette: Palette) => {
  const pairingId = home.pairing.id
  const request = owner.pushPrefsRequests[pairingId]
  const disabled = home.status !== 'online' || request?.status === 'sending'
  const set = (next: PushRules) => AppMessage.PressedSetPushPrefs({ pairingId, rules: next })
  const caption = (text: string) =>
    h.text.style({ fontSize: 13, color: palette.muted, marginHorizontal: 4 }).children(text)
  return h.view
    .style({ gap: 12, paddingTop: 12 })
    .children(
      h.text
        .prop('accessibilityRole', 'header')
        .style({ fontSize: 22, fontWeight: '700', color: palette.text })
        .children('Notifications'),
      caption(`Which agents notify the phones paired with ${where(home.pairing)}.`),
      Group(
        h,
        palette,
        ...notifyChoices.map((choice) =>
          Row(
            h,
            palette,
            choice.label,
            rules.notify === choice.value,
            disabled,
            rules.notify === choice.value ? null : set(withNotify(rules, choice.value)),
            null,
          ),
        ),
      ),
      rules.notify === 'roles'
        ? Group(
            h,
            palette,
            ...pushRoles.map((role) =>
              Row(
                h,
                palette,
                roleNames[role],
                rules.roles.includes(role),
                disabled,
                set(withRole(rules, role)),
                markOf(role),
              ),
            ),
          )
        : null,
      Group(
        h,
        palette,
        Row(
          h,
          palette,
          'Always notify asks',
          rules.asksAlways,
          disabled,
          set({ ...rules, asksAlways: !rules.asksAlways }),
          null,
        ),
      ),
      caption('An agent’s own notification setting, from the bell on its screen, overrides these.'),
      request?.status === 'failed'
        ? Line(h, palette.error, request.message).prop('accessibilityRole', 'alert')
        : null,
    )
}

export const Notifications = Native.component({
  name: 'Notifications',
  props: Schema.Struct({ pairingId: Schema.String }),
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
    const home = owner.homes.find((candidate) => candidate.pairing.id === h.props.pairingId)
    const rules = home?.pushPrefs.rules ?? null
    return Page(
      h,
      owner,
      { back: '‹ Pairings' },
      pageScroll(h).children(
        home && rules
          ? Body(h, owner, home, rules, palette)
          : Line(h, palette.muted, 'This home does not choose notifications by role yet.'),
      ),
    )
  },
})
