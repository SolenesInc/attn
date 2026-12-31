import { Modal, Pressable } from '@effect/ui-native/kit'
import type { ChatView } from 'attn-phone-core/chat/chat'
import type { PressFailure } from 'attn-phone-core/chat/failure'
import { lastingOf, outcomeOf, requestOf, titleOf } from 'attn-phone-core/chat/permissions'
import type { ChatCallRow } from 'attn-phone-core/chat/rows.generated'
import { patternWords } from 'attn-phone-core/chat/rules'
import { counted, waitingFor } from 'attn-phone-core/chat/words'
import { Schema } from 'effect'
import { AppMessage, PermissionChoice } from '../model'
import { monospace } from '../monospace'
import type { ChatPalette, H } from '../ui'
import { PressFailureBar } from './Failure'
import { Icon, type ChatIcon } from './Marks'
import { trayHeight } from './Pictures'
import { patchColor } from './CallCard'

const Asking = { call: Schema.String }

const Face = Schema.Union([
  Schema.Struct({ shows: Schema.Literal('nothing') }),
  Schema.Struct({ shows: Schema.Literal('panel'), ...Asking }),
  Schema.Struct({ shows: Schema.Literal('review'), ...Asking }),
  Schema.Struct({ shows: Schema.Literal('words'), ...Asking, from: Schema.Literals(['panel', 'review']) }),
  Schema.Struct({ shows: Schema.Literal('outcome'), said: Schema.String }),
])
type Face = typeof Face.Type

const Answering = Schema.Struct({ status: Schema.Literal('sending'), choice: PermissionChoice })

const Measured = Schema.Struct({ height: Schema.Finite, lines: Schema.Finite })

export const Permission = Schema.Struct({
  face: Face,
  takesAnswers: Schema.Boolean,
  picks: Schema.Record(Schema.String, Schema.Finite),
  words: Schema.Record(Schema.String, Schema.String),
  answering: Schema.Record(Schema.String, Answering),
  room: Schema.Finite,
  window: Schema.Struct({ width: Schema.Finite, fontScale: Schema.Finite }),
  measured: Schema.Record(Schema.String, Measured),
})
export type Permission = typeof Permission.Type

export const noPermission: Permission = {
  face: { shows: 'nothing' },
  takesAnswers: false,
  picks: {},
  words: {},
  answering: {},
  room: 0,
  window: { width: 0, fontScale: 1 },
  measured: {},
}

export const askedCall = ({ face }: Permission): string | undefined =>
  'call' in face ? face.call : undefined

export const isWriting = ({ face }: Permission): boolean => face.shows === 'words'

const keptFor = <A>(
  kept: Readonly<Record<string, A>>,
  waiting: ReadonlySet<string>,
): Readonly<Record<string, A>> => {
  const entries = Object.entries(kept)
  const left = entries.filter(([call]) => waiting.has(call))
  return left.length === entries.length ? kept : Object.fromEntries(left)
}

export type Followed = { readonly permission: Permission; readonly toast?: string }

export const permissionFollowing = (permission: Permission, view: ChatView): Followed => {
  const { face, answering } = permission
  const calls = view.waiting.calls
  const waiting = new Set(calls.map(({ id }) => id))
  const kept = {
    ...permission,
    picks: keptFor(permission.picks, waiting),
    words: keptFor(permission.words, waiting),
    answering: keptFor(answering, waiting),
  }
  const asked = askedCall(permission)
  if (asked !== undefined && waiting.has(asked)) return { permission: kept }
  if (asked === undefined) {
    if (calls.length === 0) return { permission: { ...kept, face: noPermission.face } }
    return face.shows === 'outcome'
      ? { permission: kept }
      : { permission: { ...kept, face: { shows: 'panel', call: calls[0]!.id } } }
  }
  const sent = answering[asked]
  const { said, by } = outcomeOf(view, asked, sent?.status === 'sending' ? sent.choice : undefined)
  if (calls.length > 0) return { permission: { ...kept, face: { shows: 'outcome', said } } }
  return {
    permission: { ...kept, face: noPermission.face },
    ...(by === 'elsewhere' ? { toast: 'Answered on another device' } : {}),
  }
}

export const permissionTapped = (
  permission: Permission,
  view: ChatView,
  call: string,
): Followed | undefined =>
  view.waiting.known || view.waiting.calls.some(({ id }) => id === call)
    ? permissionFollowing({ ...permission, face: { shows: 'panel', call } }, view)
    : undefined

export const showing = (
  permission: Permission,
  calls: ReadonlyArray<ChatCallRow>,
  call: string,
  shows: 'panel' | 'review' | 'words',
): Permission => {
  if (!calls.some(({ id }) => id === call)) return permission
  const from = permission.face.shows === 'review' ? 'review' : 'panel'
  return { ...permission, face: shows === 'words' ? { shows, call, from } : { shows, call } }
}

export const answers = ({ face, takesAnswers, answering }: Permission, call: string): boolean =>
  takesAnswers && 'call' in face && face.call === call && answering[call]?.status !== 'sending'

const measureKey = ({ window }: Permission, call: string) => `${call}/${window.width}/${window.fontScale}`

export const withMeasure = (
  permission: Permission,
  key: string,
  measured: Partial<typeof Measured.Type>,
): Permission => {
  const before = permission.measured[key] ?? { height: 0, lines: 0 }
  const after = { ...before, ...measured }
  return after.height === before.height && after.lines === before.lines
    ? permission
    : { ...permission, measured: { ...permission.measured, [key]: after } }
}

// The approved page's sizes: the chat keeps 160 beside the full panel and 28 beside the smallest one,
// a one-line message field takes 66 and the field's frame 22, and the smallest panel takes 182.
const chatBesideFull = 160
const chatBesideLeast = 28
// After a stop the chat keeps 66 for Continue, and the row that names the returned messages takes 44.
const chatBesideRecovery = 66
const returnedRow = 44
const oneLineField = 66
const fieldFrame = 22
// With the model's button, the message stands over its own row of buttons: a line of 34 in a box of 96.
const controlledLineField = 96
const controlledFieldFrame = 62
const controlledOneLine = 34
const leastPanel = 182
const leastPanelFrame = 130
const lineHeight = 19
const previewLines = 2
// The approved command box is at most 160 tall, which holds 7 lines.
const wholeLines = 7

const tallestField = 120
const oneLine = 44

export const fieldFits = (
  { face, room }: Permission,
  beside: {
    readonly controls: boolean
    readonly continues: boolean
    readonly returned: boolean
    readonly pictures: boolean
    readonly panel: number
  },
): { readonly height: number; readonly tray: boolean } => {
  const least = beside.controls ? controlledOneLine : oneLine
  const frame = beside.controls ? controlledFieldFrame : fieldFrame
  const asks = face.shows !== 'nothing'
  const recovers = beside.continues || beside.returned
  if (!asks && (room === 0 || (!recovers && !beside.pictures && beside.panel === 0)))
    return { height: tallestField, tray: true }
  const others = asks
    ? leastPanel + chatBesideLeast
    : recovers
      ? chatBesideRecovery + (beside.returned ? returnedRow : 0)
      : 0
  const besidePanel = beside.panel === 0 || asks ? 0 : chatBesideLeast
  const left = room - frame - others - beside.panel - besidePanel
  const tray = left - trayHeight >= least
  const height = left - (beside.pictures && tray ? trayHeight : 0)
  return { height: Math.max(least, Math.min(tallestField, height)), tray }
}

/** What the message box holds under the panel: a tray of pictures, and the row with the model's button. */
type BesidePanel = { readonly tray: boolean; readonly controls: boolean }

type Form = 'measuring' | 'full' | 'compact' | 'least'

const formOf = (permission: Permission, call: ChatCallRow, beside: BesidePanel): Form => {
  const { window, measured } = permission
  const size = measured[measureKey(permission, call.id)]
  if (permission.room === 0 || !size || size.height === 0 || size.lines === 0) return 'measuring'
  const room =
    permission.room - (beside.controls ? controlledLineField : oneLineField) - (beside.tray ? trayHeight : 0)
  if (size.lines <= wholeLines && room - size.height >= chatBesideFull) return 'full'
  const least = leastPanelFrame + lineHeight * window.fontScale * Math.min(size.lines, previewLines)
  return room - chatBesideLeast < least ? 'least' : 'compact'
}

const cutShort = (permission: Permission, call: ChatCallRow, form: Form): boolean =>
  form === 'least' ||
  call.diff?.truncated === true ||
  (form === 'compact' && permission.measured[measureKey(permission, call.id)]!.lines > previewLines)

const pressedStyle = { opacity: 0.6 }

const IconButton = (
  h: H,
  icon: ChatIcon,
  look: { readonly size: number; readonly width: number; readonly color: string },
  label: string,
  onPress: AppMessage,
  disabled = false,
) =>
  Pressable(h, { onPress, props: { disabled, pressedStyle } })
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .prop('accessibilityState', { disabled })
    .style({
      width: look.width,
      height: 44,
      alignItems: 'center',
      justifyContent: 'center',
      flexShrink: 0,
      opacity: disabled ? 0.25 : 1,
    })
    .children(Icon(h, icon, look.size, look.color))

const Button = (
  h: H,
  palette: ChatPalette,
  label: string,
  onPress: AppMessage,
  look: {
    readonly primary?: boolean
    readonly small?: boolean
    readonly hugs?: boolean
    readonly said?: string
  },
  disabled: boolean,
) =>
  Pressable(h, { onPress, props: { disabled, pressedStyle: { opacity: 0.7 } } })
    .key(label)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', look.said ?? label)
    .prop('accessibilityState', { disabled })
    .style({
      ...(look.hugs ? {} : { flex: 1 }),
      minHeight: 44,
      alignItems: 'center',
      justifyContent: 'center',
      borderRadius: 13,
      borderWidth: 1,
      borderColor: look.primary ? palette.accent : palette.line,
      backgroundColor: look.primary ? palette.accent : palette.sunken,
      paddingVertical: 4,
      paddingHorizontal: look.hugs ? 14 : 4,
      opacity: disabled ? 0.5 : 1,
    })
    .children(
      h.text
        .style({
          fontSize: look.small ? 13.5 : 15,
          fontWeight: '600',
          textAlign: 'center',
          color: look.primary ? palette.onAccent : palette.text,
        })
        .children(label),
    )

const Pair = (h: H, ...buttons: ReadonlyArray<ReturnType<typeof Button>>) =>
  h.view.style({ flexDirection: 'row', gap: 8 }).children(...buttons)

const RequestText = (h: H, palette: ChatPalette, call: ChatCallRow) =>
  h.text.style({ ...monospace, fontSize: 13, lineHeight, color: palette.text }).children(
    requestOf(call),
    ...(call.diff?.patch.split('\n') ?? []).map((line, index) =>
      h.text
        .key(String(index))
        .style({ color: patchColor(palette, line) })
        .children(`\n${line}`),
    ),
  )

const requestBox = (palette: ChatPalette) => ({
  backgroundColor: palette.sunken,
  borderRadius: 12,
  paddingVertical: 9,
  paddingHorizontal: 12,
})

const Patterns = (
  h: H,
  palette: ChatPalette,
  permission: Permission,
  call: ChatCallRow,
  look: { readonly fontSize: number; readonly style: object },
) => {
  const lasting = lastingOf(call)
  if (!lasting) return null
  const pick = pickOf(permission, call, lasting.pick)
  const step = (icon: ChatIcon, label: string, to: number) =>
    lasting.choices.length > 1
      ? IconButton(
          h,
          icon,
          { size: 16, width: 40, color: palette.text },
          label,
          AppMessage.PressedPermissionPattern({ call: call.id, pick: to }),
          lasting.choices[to] === undefined,
        )
      : null
  return h.view
    .prop('testID', 'permission-patterns')
    .style({ flexDirection: 'row', alignItems: 'center', minHeight: 52, ...look.style })
    .children(
      step('previous', 'Previous pattern', pick - 1),
      h.view
        .prop('accessibilityLiveRegion', 'polite')
        .style({ flex: 1, paddingVertical: 7 })
        .children(
          h.text
            .style({ fontSize: look.fontSize, lineHeight: 17, color: palette.muted })
            .children('This session or Always allows'),
          ...lasting.choices[pick]!.map((pattern) =>
            h.text
              .key(pattern)
              .style({ ...monospace, fontSize: 13, lineHeight, color: palette.text })
              .children(patternWords({ tool: call.name, pattern })),
          ),
        ),
      step('chevron', 'Next pattern', pick + 1),
    )
}

const pickOf = ({ picks }: Permission, call: ChatCallRow, offered: number): number =>
  picks[call.id] ?? offered

const answerWith =
  (permission: Permission, call: ChatCallRow) =>
  (choice: PermissionChoice): AppMessage => {
    const lasting = choice === 'session' || choice === 'always' ? lastingOf(call) : undefined
    return AppMessage.PressedAnswerCall({
      call: call.id,
      choice,
      patterns: lasting ? lasting.choices[pickOf(permission, call, lasting.pick)]! : [],
    })
  }

const top = (h: H, palette: ChatPalette, calls: ReadonlyArray<ChatCallRow>, call: ChatCallRow) => {
  const at = calls.indexOf(call)
  const to = (by: number) => calls[(at + by + calls.length) % calls.length]!.id
  const pager = { size: 16, width: 38, color: palette.text }
  return h.view
    .key('top')
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      flexShrink: 0,
      gap: 2,
      minHeight: 44,
      paddingLeft: 2,
      paddingRight: 4,
    })
    .children(
      IconButton(
        h,
        'find',
        { size: 18, width: 36, color: palette.approval },
        'Show the call in the chat',
        AppMessage.PressedFindCall({ call: call.id }),
      ),
      h.text
        .prop('numberOfLines', 1)
        .style({ flex: 1, fontSize: 13, fontWeight: '600', color: palette.approval })
        .children(`Needs your OK · ${waitingFor(call)}`),
      calls.length < 2
        ? null
        : h.view.style({ flexDirection: 'row', alignItems: 'center', flexShrink: 0 }).children(
            IconButton(
              h,
              'previous',
              pager,
              'Previous call',
              AppMessage.PressedWaitingCall({ call: to(-1) }),
            ),
            h.text
              .prop('accessibilityLabel', `Call ${at + 1} of ${calls.length}`)
              .style({ fontSize: 13, fontWeight: '500', color: palette.muted, fontVariant: ['tabular-nums'] })
              .children(`${at + 1}/${calls.length}`),
            IconButton(h, 'chevron', pager, 'Next call', AppMessage.PressedWaitingCall({ call: to(1) })),
          ),
    )
}

const Card = (h: H, palette: ChatPalette, key: string) =>
  h.view.key(key).prop('testID', 'permission').prop('accessibilityLabel', 'Needs your OK').style({
    flexShrink: 1,
    borderWidth: 1,
    borderColor: palette.approvalFill,
    borderRadius: 20,
    backgroundColor: palette.surface,
    overflow: 'hidden',
  })

const Foot = (h: H) => h.view.style({ gap: 8, flexShrink: 0, paddingHorizontal: 14, paddingBottom: 14 })

const Inside = (h: H) =>
  h.scroll
    .prop('keyboardShouldPersistTaps', 'handled')
    .prop('contentContainerStyle', { paddingHorizontal: 14 })
    .style({ flexGrow: 0, flexShrink: 1 })

const Full = (
  h: H,
  palette: ChatPalette,
  permission: Permission,
  calls: ReadonlyArray<ChatCallRow>,
  call: ChatCallRow,
  live: boolean,
  measuring: boolean,
) => {
  const key = measureKey(permission, call.id)
  const answer = answerWith(permission, call)
  const off = !live || permission.answering[call.id]?.status === 'sending'
  const title = titleOf(call)
  const reason = call.approval?.reason
  return Card(h, palette, key)
    .prop('pointerEvents', measuring ? 'none' : 'auto')
    .style(
      measuring ? { position: 'absolute', left: 12, right: 12, bottom: 0, opacity: 0 } : { flexShrink: 0 },
    )
    .on('layout', ({ layout }) => AppMessage.MeasuredPermission({ key, height: layout.height }))
    .children(
      top(h, palette, calls, call),
      h.view
        .key('request')
        .style({ paddingHorizontal: 14 })
        .children(
          title
            ? h.text
                .style({
                  fontSize: 16,
                  lineHeight: 22,
                  fontWeight: '600',
                  color: palette.text,
                  marginBottom: 8,
                })
                .children(title)
            : null,
          h.view.style({ ...requestBox(palette), marginBottom: 8 }).children(
            RequestText(h, palette, call)
              .prop('testID', 'permission-request')
              .on('textLayout', ({ lines }) =>
                AppMessage.MeasuredPermission({ key, lines: Math.max(1, lines.length) }),
              ),
          ),
          reason
            ? h.text
                .style({ fontSize: 13, lineHeight: 18, color: palette.muted, marginBottom: 10 })
                .children(`Why it asks: ${reason}`)
            : null,
          Patterns(h, palette, permission, call, {
            fontSize: 12,
            style: {
              marginBottom: 10,
              borderTopWidth: 1,
              borderBottomWidth: 1,
              borderColor: palette.line,
            },
          }),
        ),
      Foot(h)
        .key('answers')
        .children(
          Pair(h, Button(h, palette, 'Now', answer('now'), { primary: true }, off)),
          lastingOf(call)
            ? Pair(
                h,
                Button(h, palette, 'This session', answer('session'), {}, off),
                Button(h, palette, 'Always', answer('always'), {}, off),
              )
            : null,
          Pair(
            h,
            Button(h, palette, 'Refuse', answer('refuse'), {}, off),
            Button(
              h,
              palette,
              'Refuse with a reason…',
              AppMessage.PressedRefuseWithWords({ call: call.id }),
              { small: true },
              off,
            ),
          ),
        ),
    )
}

const Compact = (
  h: H,
  palette: ChatPalette,
  permission: Permission,
  calls: ReadonlyArray<ChatCallRow>,
  call: ChatCallRow,
  live: boolean,
  form: 'compact' | 'least',
) => {
  const answer = answerWith(permission, call)
  const off = !live || permission.answering[call.id]?.status === 'sending'
  const review = AppMessage.PressedReviewCall({ call: call.id })
  const refuse = Button(h, palette, 'Refuse', answer('refuse'), {}, off)
  return Card(h, palette, `compact/${call.id}`).children(
    top(h, palette, calls, call),
    Inside(h)
      .key('request')
      .children(
        h.view.style({ ...requestBox(palette), marginBottom: 8 }).children(
          RequestText(h, palette, call)
            .prop('testID', 'permission-request')
            .prop('numberOfLines', form === 'least' ? 1 : previewLines),
        ),
      ),
    Foot(h)
      .key('answers')
      .children(
        cutShort(permission, call, form)
          ? Pair(h, Button(h, palette, 'Review', review, { primary: true }, false), refuse)
          : Pair(
              h,
              Button(h, palette, 'Now', answer('now'), { primary: true }, off),
              refuse,
              Button(h, palette, 'More', review, { hugs: true, said: 'More answers' }, false),
            ),
      ),
  )
}

const Words = (
  h: H,
  palette: ChatPalette,
  permission: Permission,
  calls: ReadonlyArray<ChatCallRow>,
  call: ChatCallRow,
  live: boolean,
) => {
  const off = !live || permission.answering[call.id]?.status === 'sending'
  return Card(h, palette, `words/${call.id}`).children(
    top(h, palette, calls, call),
    Inside(h)
      .key('request')
      .children(
        h.scroll
          .prop('nestedScrollEnabled', true)
          .style({
            ...requestBox(palette),
            flexGrow: 0,
            maxHeight: 18 + previewLines * lineHeight * permission.window.fontScale,
            marginBottom: 8,
          })
          .children(RequestText(h, palette, call)),
        h.input
          .value(permission.words[call.id] ?? '')
          .placeholder('Why? The agent reads this')
          .prop('autoFocus', true)
          .prop('multiline', true)
          .prop('accessibilityLabel', 'Why you refuse')
          .prop('placeholderTextColor', palette.muted)
          .style({
            minHeight: 44,
            maxHeight: 110,
            marginBottom: 10,
            borderWidth: 1,
            borderColor: palette.accent,
            borderRadius: 14,
            backgroundColor: palette.page,
            paddingVertical: 10,
            paddingHorizontal: 12,
            fontSize: 16,
            lineHeight: 22,
            color: palette.text,
          })
          .on('input', ({ value }) => AppMessage.ChangedRefusalWords({ call: call.id, value })),
      ),
    Foot(h)
      .key('answers')
      .children(
        Pair(
          h,
          Button(
            h,
            palette,
            'Back',
            AppMessage.PressedLeaveRefusalWords(),
            { said: 'Back to the request' },
            false,
          ),
          Button(h, palette, 'Refuse', answerWith(permission, call)('refuse'), { primary: true }, off),
        ),
      ),
  )
}

const Outcome = (h: H, palette: ChatPalette, said: string, calls: ReadonlyArray<ChatCallRow>) =>
  h.view
    .key('outcome')
    .prop('testID', 'permission-outcome')
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      gap: 12,
      minHeight: 66,
      paddingVertical: 8,
      paddingLeft: 14,
      paddingRight: 10,
      borderWidth: 1,
      borderColor: palette.line,
      borderRadius: 18,
      backgroundColor: palette.surface,
    })
    .children(
      h.view
        .prop('accessibilityLiveRegion', 'polite')
        .style({ flex: 1, minWidth: 0 })
        .children(
          h.text
            .style({ fontSize: 13, lineHeight: 18, fontWeight: '600', color: palette.added })
            .children(said),
          h.text
            .style({ fontSize: 13, lineHeight: 18, marginTop: 3, color: palette.muted })
            .children(`${counted(calls.length, 'request', 'requests')} left`),
        ),
      Pressable(h, {
        onPress: AppMessage.PressedReviewCall({ call: calls[0]!.id }),
        props: { pressedStyle },
      })
        .prop('accessibilityRole', 'button')
        .prop('accessibilityLabel', 'Review next')
        .style({ flexDirection: 'row', alignItems: 'center', gap: 3, minHeight: 44, paddingHorizontal: 6 })
        .children(
          h.text.style({ fontSize: 15, fontWeight: '600', color: palette.accent }).children('Review next'),
          Icon(h, 'chevron', 14, palette.accent),
        ),
    )

export const PermissionPanel = (
  h: H,
  palette: ChatPalette,
  permission: Permission,
  calls: ReadonlyArray<ChatCallRow>,
  live: boolean,
  beside: BesidePanel,
) => {
  const { face } = permission
  const slot = h.view.key('permission').style({ flexShrink: 1, paddingHorizontal: 12, paddingBottom: 2 })
  if (face.shows === 'nothing' || calls.length === 0) return null
  if (face.shows === 'outcome') return slot.children(Outcome(h, palette, face.said, calls))
  const call = calls.find(({ id }) => id === face.call)
  if (!call) return null
  if (face.shows === 'words') return slot.children(Words(h, palette, permission, calls, call, live))
  const form = formOf(permission, call, beside)
  return slot.children(
    form === 'measuring' || form === 'full'
      ? Full(h, palette, permission, calls, call, live, form === 'measuring')
      : Compact(h, palette, permission, calls, call, live, form),
  )
}

export const PermissionReview = (
  h: H,
  palette: ChatPalette,
  permission: Permission,
  calls: ReadonlyArray<ChatCallRow>,
  live: boolean,
  pressFailure: { readonly failure: PressFailure; readonly detailsOpen: boolean } | undefined = undefined,
) => {
  const { face } = permission
  if (face.shows !== 'review') return null
  const call = calls.find(({ id }) => id === face.call)
  if (!call) return null
  const close = AppMessage.PressedCloseReview()
  const answer = answerWith(permission, call)
  const off = !live || permission.answering[call.id]?.status === 'sending'
  const title = titleOf(call)
  const reason = call.approval?.reason
  return Modal(h, { onRequestClose: close, animationType: 'fade', transparent: true }).children(
    h.view.style({ flex: 1, justifyContent: 'flex-end' }).children(
      Pressable(h, { onPress: close })
        .prop('accessibilityElementsHidden', true)
        .prop('importantForAccessibility', 'no')
        .style({
          position: 'absolute',
          left: 0,
          right: 0,
          top: 0,
          bottom: 0,
          backgroundColor: palette.shade,
        }),
      h.view
        .prop('testID', 'permission-review')
        .prop('accessibilityViewIsModal', true)
        .style({
          maxHeight: '90%',
          backgroundColor: palette.surface,
          borderTopLeftRadius: 22,
          borderTopRightRadius: 22,
        })
        .children(
          h.view
            .key('header')
            .style({
              flexDirection: 'row',
              alignItems: 'center',
              gap: 7,
              paddingTop: 4,
              paddingBottom: 3,
              paddingLeft: 18,
              paddingRight: 8,
              borderBottomWidth: 1,
              borderBottomColor: palette.line,
            })
            .children(
              h.view.style({ width: 9, height: 9, borderRadius: 2.5, backgroundColor: palette.approvalFill }),
              h.text
                .prop('accessibilityRole', 'header')
                .style({ flex: 1, fontSize: 14, fontWeight: '600', color: palette.approval })
                .children(`Needs your OK · ${waitingFor(call)}`),
              IconButton(h, 'close', { size: 20, width: 44, color: palette.text }, 'Close review', close),
            ),
          pressFailure === undefined
            ? null
            : h.view
                .key('press-failure')
                .style({ flexShrink: 0, paddingTop: 10, paddingHorizontal: 4 })
                .children(
                  PressFailureBar(h, palette, pressFailure.failure, { open: pressFailure.detailsOpen }),
                ),
          h.scroll
            .key(call.id)
            .style({ flexGrow: 0, flexShrink: 1 })
            .prop('contentContainerStyle', { paddingTop: 14, paddingHorizontal: 16, paddingBottom: 34 })
            .children(
              title
                ? h.text
                    .style({
                      fontSize: 17,
                      lineHeight: 22,
                      fontWeight: '600',
                      color: palette.text,
                      marginBottom: 12,
                    })
                    .children(title)
                : null,
              h.view
                .style({ ...requestBox(palette), marginBottom: 9 })
                .children(RequestText(h, palette, call).prop('selectable', true)),
              call.diff?.truncated
                ? h.text
                    .style({ fontSize: 14, lineHeight: 20, color: palette.approval, marginBottom: 9 })
                    .children('This diff is longer. attn shows only its start.')
                : null,
              reason
                ? h.text
                    .style({ fontSize: 14, lineHeight: 20, color: palette.muted, marginBottom: 14 })
                    .children(reason)
                : null,
              Pair(
                h,
                Button(h, palette, 'Now', answer('now'), { primary: true }, off),
                Button(h, palette, 'Refuse', answer('refuse'), {}, off),
              ),
              Pressable(h, {
                onPress: AppMessage.PressedRefuseWithWords({ call: call.id }),
                props: { disabled: off, pressedStyle },
              })
                .prop('accessibilityRole', 'button')
                .prop('accessibilityState', { disabled: off })
                .style({ minHeight: 44, justifyContent: 'center' })
                .children(
                  h.text
                    .style({ fontSize: 15, fontWeight: '600', color: palette.accent, textAlign: 'center' })
                    .children('Refuse with a reason…'),
                ),
              Patterns(h, palette, permission, call, {
                fontSize: 13,
                style: {
                  borderTopWidth: 1,
                  borderTopColor: palette.line,
                  paddingTop: 4,
                  paddingBottom: 6,
                },
              }),
              lastingOf(call)
                ? h.view.children(
                    Pair(
                      h,
                      Button(h, palette, 'This session', answer('session'), {}, off),
                      Button(h, palette, 'Always', answer('always'), {}, off),
                    ),
                    h.text
                      .style({ fontSize: 12, lineHeight: 17, color: palette.muted, marginTop: 21 })
                      .children('Always applies in every chat in this profile until you revoke it.'),
                  )
                : null,
            ),
        ),
    ),
  )
}
