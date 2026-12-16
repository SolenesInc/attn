import { Image } from '@effect/ui-native/kit'
import type { DelegationRole } from 'attn-phone-core/queue'
import { roleIcons } from './roleIcons.generated'
import type { H, Palette } from './ui'

export type RoleMark =
  | { readonly label: string; readonly icon: keyof typeof roleIcons }
  | { readonly label: string; readonly letter: string }
  | { readonly label: string; readonly emoji: string }
  | { readonly label: string; readonly png: string }

const builtinIcons: Record<string, string> = {
  pathfinder: 'search',
  builder: 'code',
  reviewer: 'list',
  orchestrator: 'spark',
  prototyper: 'layers',
}

const isRoleIcon = (name: string): name is keyof typeof roleIcons =>
  name !== 'crew' && Object.hasOwn(roleIcons, name)

type CrewMark = { readonly icon: string | null; readonly png: string | null }

const crewMark = ({ icon, png }: CrewMark): RoleMark => {
  if (png !== null && png !== '') return { label: 'Crew', png }
  if (icon === null || icon === '') return { label: 'Crew', icon: 'crew' }
  return isRoleIcon(icon) ? { label: 'Crew', icon } : { label: 'Crew', emoji: icon }
}

export const roleMark = (crew: CrewMark | null, role: DelegationRole | null): RoleMark | null => {
  if (crew !== null) return crewMark(crew)
  if (role === null) return null
  const named = role.icon || builtinIcons[role.builtin ?? '']
  return named !== undefined && isRoleIcon(named)
    ? { label: role.name, icon: named }
    : { label: role.name, letter: Array.from(role.name.trim())[0]?.toUpperCase() ?? '○' }
}

const size = 15

export const RoleMarkView = (h: H, palette: Palette, mark: RoleMark, live: boolean) => {
  const color = live ? palette.muted : palette.offline
  if ('png' in mark)
    return Image(h, { source: { uri: `data:image/png;base64,${mark.png}` } })
      .prop('accessible', true)
      .prop('accessibilityRole', 'image')
      .prop('accessibilityLabel', mark.label)
      .style({ width: size, height: size, opacity: live ? 1 : 0.5 })
  if ('emoji' in mark)
    return h.text
      .prop('accessibilityRole', 'image')
      .prop('accessibilityLabel', mark.label)
      .style({ width: size + 4, textAlign: 'center', fontSize: 13, opacity: live ? 1 : 0.5 })
      .children(mark.emoji)
  return 'icon' in mark
    ? Image(h, { source: { uri: roleIcons[mark.icon].uri } })
        .prop('accessible', true)
        .prop('accessibilityRole', 'image')
        .prop('accessibilityLabel', mark.label)
        .style({ width: size, height: size, tintColor: color })
    : h.text
        .prop('accessibilityRole', 'image')
        .prop('accessibilityLabel', mark.label)
        .style({ width: size, textAlign: 'center', fontSize: 13, fontWeight: '700', color })
        .children(mark.letter)
}
