import { Pressable } from '@effect/ui-native/kit'
import type * as Native from '@effect/ui-native/Native'
import type { SeedStatus } from 'attn-phone-core/garden/seed'
import type { Pairing } from 'attn-phone-core/pairing'
import type { AppMessage } from './model'
import { monospace } from './monospace'
import { copyAction, holdOf, type Reference } from './Reference'

export type H = Native.H<AppMessage>
export type Scroll = Native.ScrollElement<AppMessage, never, Native.ScrollEvents, 'scroll'>
export type Content = Native.ViewElement<AppMessage, never, Native.ViewEvents, 'view'> | null

export const light = {
  page: '#f6f6f4',
  surface: '#ffffff',
  sunken: '#eeeeea',
  text: '#1c1c1a',
  code: '#696968',
  muted: '#6d6d68',
  line: '#e4e4df',
  accent: '#2f6fe4',
  waiting: '#d9822b',
  approval: '#c94a3b',
  working: '#3f9d5d',
  offline: '#9a9a94',
  error: '#c0392b',
}
export type Palette = typeof light
export const dark: Palette = {
  page: '#121211',
  surface: '#1c1c1b',
  sunken: '#262624',
  text: '#ecece8',
  code: '#a5a5a2',
  muted: '#9a9a94',
  line: '#2c2c2a',
  accent: '#6b9cff',
  waiting: '#f0a050',
  approval: '#ef7766',
  working: '#6cc58a',
  offline: '#6d6d68',
  error: '#ef7766',
}

export type ChatPalette = Palette & {
  readonly onAccent: string
  readonly onWaiting: string
  readonly unread: string
  /** The ground of the busy dots on a bot's picture. */
  readonly busy: string
  readonly glow: number
  readonly workingWash: string
  readonly idle: string
  readonly approvalFill: string
  readonly errorFill: string
  readonly errorBorder: string
  readonly added: string
  readonly removed: string
  readonly addedFill: string
  readonly removedFill: string
  readonly shade: string
  /** The colour of the way to the place that the user looks at, the desktop's `focus`, and of its row in the tree. */
  readonly way: string
  readonly onWay: string
  readonly placeFill: string
  /** The lines and marks of the tree's other branches. */
  readonly branch: string
  /** `state_color` in the desktop's `desktop/seed_chip.rs`, worked out from the attn colour scheme. */
  readonly seeds: Readonly<Record<SeedStatus, string>>
}

export const chatLight: ChatPalette = {
  ...light,
  sunken: '#eaeae5',
  muted: '#666661',
  line: '#dfdfd9',
  waiting: '#d23aae',
  approval: '#8a5f00',
  working: '#006d80',
  error: '#b8263a',
  onAccent: '#ffffff',
  onWaiting: '#ffffff',
  unread: '#1f6bea',
  busy: '#5b5b57',
  glow: 0.55,
  workingWash: 'rgba(0, 109, 128, 0.16)',
  idle: '#52515a',
  approvalFill: '#9e6d00',
  errorFill: 'rgba(184, 38, 58, 0.08)',
  errorBorder: 'rgba(184, 38, 58, 0.35)',
  added: '#1a7846',
  removed: '#b8263a',
  addedFill: 'rgba(26, 120, 70, 0.1)',
  removedFill: 'rgba(184, 38, 58, 0.09)',
  shade: 'rgba(20, 20, 18, 0.36)',
  way: '#7246d8',
  onWay: '#ffffff',
  placeFill: '#e9e1fb',
  branch: '#9a9aa6',
  seeds: {
    planted: '#54463a',
    growing: '#16452d',
    parked: '#2d4c58',
    harvested: '#5c3a0e',
    withered: '#693743',
    unknown: '#5f5f68',
  },
}

export const chatDark: ChatPalette = {
  ...dark,
  line: '#2f2f2d',
  waiting: '#ff4fd8',
  approval: '#ffc93a',
  working: '#2ee6f6',
  error: '#ff7a62',
  onAccent: '#0d1420',
  onWaiting: '#16060f',
  unread: '#3d84f7',
  busy: '#4a4a48',
  glow: 0.85,
  workingWash: 'rgba(46, 230, 246, 0.20)',
  idle: '#a8a8b2',
  approvalFill: '#ffc93a',
  errorFill: 'rgba(255, 122, 98, 0.10)',
  errorBorder: 'rgba(255, 122, 98, 0.35)',
  added: '#3ee69a',
  removed: '#ff7a62',
  addedFill: 'rgba(62, 230, 154, 0.12)',
  removedFill: 'rgba(255, 122, 98, 0.12)',
  shade: 'rgba(0, 0, 0, 0.6)',
  way: '#b08cff',
  onWay: '#0d1420',
  placeFill: '#241d38',
  branch: '#6a6a76',
  seeds: {
    planted: '#ccbca9',
    growing: '#96eac6',
    parked: '#92c9d4',
    harvested: '#f7d095',
    withered: '#d39b96',
    unknown: '#96969f',
  },
}

export const readable = { width: '100%', maxWidth: 752, alignSelf: 'center' } as const

const leastPictureWidth = 480

type Size = { readonly width: number; readonly height: number }

export const pictureWidth = ({ width }: Size) =>
  ({ width: '100%', maxWidth: width > 0 ? Math.max(width, leastPictureWidth) : '100%' }) as const

export const pictureShape = ({ width, height }: Size) =>
  ({ width: '100%', aspectRatio: width > 0 && height > 0 ? width / height : 1.6 }) as const

export const where = (pairing: Pairing, host: string | null = null) =>
  [pairing.homeName, pairing.profileName, host].filter(Boolean).join(' · ')

export const waitedFor = (since: number, now: number): string => {
  const minutes = Math.max(0, Math.floor((now - since) / 60_000))
  if (minutes < 1) return 'now'
  if (minutes < 60) return `${minutes}m`
  const hours = Math.floor(minutes / 60)
  return hours < 24 ? `${hours}h` : `${Math.floor(hours / 24)}d`
}

export const Badge = (h: H, palette: Palette, text: string, color: string, outlined: boolean) =>
  h.text
    .style({
      fontSize: 12,
      fontWeight: '600',
      paddingHorizontal: 8,
      paddingVertical: 2,
      borderRadius: 999,
      borderWidth: 1,
      borderColor: outlined ? color : palette.line,
      color,
      overflow: 'hidden',
    })
    .children(text)

export const Row = (
  h: H,
  palette: Palette,
  key: string,
  onPress: AppMessage | undefined,
  testID = 'queue-entry',
  isOpen = false,
  /** The seed or session that the row opens and names only by its id. */
  unnamed: Reference | null = null,
) => {
  const row = (
    onPress === undefined
      ? h.view
      : Pressable(h, {
          onPress,
          onLongPress: holdOf(unnamed),
          props: { pressedStyle: { backgroundColor: palette.line } },
        }).prop('accessible', true)
  )
    .key(key)
    .prop('testID', testID)
    .prop('accessibilityRole', onPress === undefined ? 'none' : 'button')
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      gap: 12,
      paddingVertical: 12,
      paddingHorizontal: 14,
      borderBottomWidth: 1,
      borderBottomColor: palette.line,
    })
  const shown = unnamed === null ? row : copyAction(row, unnamed.target)
  return isOpen
    ? shown.prop('accessibilityState', { selected: true }).style({ backgroundColor: palette.line })
    : shown
}

export const Title = (h: H, palette: Palette, color: string, text: string, chief: boolean) =>
  h.text
    .style({ fontSize: 16, fontWeight: '600', color, flexShrink: 1 })
    .prop('numberOfLines', 1)
    .children(
      text,
      chief && text.toLowerCase() !== 'chief'
        ? h.text.style({ fontSize: 11, fontWeight: '600', color: palette.muted }).children('  Chief')
        : null,
    )

export const Line = (h: H, color: string, text: string) =>
  h.text.style({ fontSize: 13, color }).children(text)

export const Main = (h: H) => h.view.style({ flex: 1, minWidth: 0 })

export const Side = (h: H) => h.view.style({ alignItems: 'flex-end', gap: 2 })

export const Chevron = (h: H, palette: Palette) =>
  h.text.prop('importantForAccessibility', 'no').style({ fontSize: 20, color: palette.muted }).children('›')

const barLooks = {
  key: { box: { flex: 1, minWidth: 0 }, text: monospace },
  hide: { box: { flexGrow: 0, flexShrink: 0, paddingHorizontal: 10 }, text: { fontWeight: '600' } },
} as const

export const BarButton = (
  h: H,
  palette: Palette,
  look: keyof typeof barLooks,
  label: string,
  onPress: AppMessage,
  disabled: boolean,
) =>
  Pressable(h, { onPress, props: { disabled, pressedStyle: { backgroundColor: palette.line } } })
    .key(label)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .prop('accessibilityState', { disabled })
    .style({
      ...barLooks[look].box,
      paddingVertical: 10,
      alignItems: 'center',
      borderRadius: 8,
      backgroundColor: palette.surface,
      opacity: disabled ? 0.4 : 1,
    })
    .children(
      h.text
        .prop('numberOfLines', 1)
        .prop('adjustsFontSizeToFit', true)
        .style({ ...barLooks[look].text, fontSize: 14, color: palette.text })
        .children(label),
    )

export const QuietButton = (h: H, palette: Palette, label: string, onPress: AppMessage, disabled = false) =>
  Pressable(h, { onPress, props: { disabled, pressedStyle: { opacity: 0.5 }, hitSlop: 8 } })
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .prop('accessibilityState', { disabled })
    .children(
      h.text
        .style({ fontSize: 14, color: disabled ? palette.muted : palette.accent, fontWeight: '600' })
        .children(label),
    )

export const PrimaryButton = (
  h: H,
  palette: Palette,
  label: string,
  onPress: AppMessage,
  disabled: boolean,
) =>
  Pressable(h, { onPress, props: { disabled, pressedStyle: { opacity: 0.7 } } })
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .prop('accessibilityState', { disabled })
    .style({
      backgroundColor: palette.accent,
      opacity: disabled ? 0.5 : 1,
      borderRadius: 12,
      paddingVertical: 14,
      paddingHorizontal: 16,
      alignItems: 'center',
    })
    .children(h.text.style({ color: 'white', fontSize: 16, fontWeight: '600' }).children(label))

type SectionExtras = {
  readonly count?: number
  readonly action?: ReturnType<typeof QuietButton> | null
  readonly note?: ReturnType<typeof Alert> | null
}

const SectionTitle = (h: H, palette: Palette, title: string, count: number) =>
  h.text
    .prop('accessibilityRole', 'header')
    .style({
      marginTop: 18,
      marginBottom: 6,
      marginHorizontal: 4,
      fontSize: 13,
      fontWeight: '600',
      letterSpacing: 0.5,
      color: palette.muted,
    })
    .children(`${title.toUpperCase()} · ${count}`)

const SectionTop = (h: H, title: ReturnType<typeof Line>, action: NonNullable<SectionExtras['action']>) =>
  h.view
    .style({ flexDirection: 'row', alignItems: 'flex-end', justifyContent: 'space-between' })
    .children(title, action.style({ marginBottom: 5, marginRight: 4 }))

export const Section = (
  h: H,
  palette: Palette,
  title: string,
  rows: ReadonlyArray<ReturnType<typeof Row>>,
  { count = rows.length, action = null, note = null }: SectionExtras = {},
) =>
  rows.length === 0
    ? null
    : h.view
        .key(title)
        .children(
          action === null
            ? SectionTitle(h, palette, title, count)
            : SectionTop(h, SectionTitle(h, palette, title, count), action),
          note,
          h.view
            .style({ backgroundColor: palette.surface, borderRadius: 12, overflow: 'hidden' })
            .children(...rows),
        )

export const Empty = (h: H, palette: Palette, ...lines: ReadonlyArray<string>) =>
  h.view.style({ paddingVertical: 48, paddingHorizontal: 8, gap: 8 }).children(
    ...lines.map((line, index) =>
      h.text
        .key(String(index))
        .style({
          textAlign: 'center',
          fontSize: index === 0 ? 16 : 14,
          color: index === 0 ? palette.text : palette.muted,
        })
        .children(line),
    ),
  )

export const Alert = (h: H, palette: Palette, text: string) =>
  h.text.prop('accessibilityRole', 'alert').style({ fontSize: 14, color: palette.error }).children(text)

export const Field = (
  h: H,
  palette: Palette,
  options: {
    readonly label: string
    readonly placeholder: string
    readonly value: string
    readonly disabled: boolean
    readonly lines: number
    readonly keyboardType?: 'default' | 'numeric' | 'number-pad' | 'numbers-and-punctuation'
    readonly invalid?: boolean
    readonly onInput: (value: string) => AppMessage
  },
) => {
  const growsWithText = options.lines > 1
  return h.input
    .value(options.value)
    .placeholder(options.placeholder)
    .prop('multiline', growsWithText)
    .prop('scrollEnabled', !growsWithText)
    .prop('editable', !options.disabled)
    .prop('keyboardType', options.keyboardType ?? 'default')
    .prop('accessibilityLabel', options.label)
    .prop('placeholderTextColor', palette.muted)
    .style({
      minHeight: 20 * options.lines + 24,
      borderWidth: 1,
      borderColor: options.invalid ? palette.error : palette.line,
      borderRadius: 12,
      padding: 12,
      fontSize: 15,
      color: palette.text,
      backgroundColor: palette.surface,
      textAlignVertical: 'top',
    })
    .on('input', ({ value }) => options.onInput(value))
}
