import { Animation, Pressable } from '@effect/ui-native/kit'
import { linkedSurfaces, parseMarkdown, type Parsed } from 'attn-phone-core/asks/markdown'
import { failureOfRow, type StandingContext } from 'attn-phone-core/chat/failure'
import type { ChatItem } from 'attn-phone-core/chat/items'
import { askOfCard, isCompaction } from 'attn-phone-core/chat/items'
import type { ChatRow } from 'attn-phone-core/chat/rows'
import type {
  ChatAssistantRow,
  ChatCallRow,
  ChatEndRow,
  ChatNoticeRow,
  ChatReasoningRow,
  ChatState,
} from 'attn-phone-core/chat/rows.generated'
import { answerOf, patternWords } from 'attn-phone-core/chat/rules'
import {
  answered,
  callSaid,
  callSubject,
  callVerb,
  cameFrom,
  clockTime,
  counted,
  dayName,
  heldBack,
  thoughtPreview,
  took,
  waitingFor,
  workDone,
  workedFor,
} from 'attn-phone-core/chat/words'
import { withBroughtNames } from 'attn-phone-core/files'
import type { ChatTree } from 'attn-phone-core/chat/tree'
import type { MentionIndex } from 'attn-phone-core/mentions'
import type { ListedFiles } from 'attn-phone-core/sessionFiles'
import { ParsedMarkdown, plainContext, pressLink, type MarkdownContext, type MarkdownLook } from '../Markdown'
import { Ask } from '../AskScreen'
import { Surface } from '../Surface'
import { HoppingDots } from '../Bots'
import { Card, cardSpace } from './Card'
import type { ShowMention } from '../mentions'
import { AppMessage, type HeldRule, type OpenSession } from '../model'
import { monospace } from '../monospace'
import type { ChatPalette, H } from '../ui'
import { Elapsed } from './Clocks'
import { FailureCard, FailureLine } from './Failure'
import { Fade, Icon, Spinner, ToolApprovalMark, turning, type ChatIcon } from './Marks'
import { messageImageShown, type MessageImageStates } from './MessageImages'
import { SaidWithChips, SentPictures, sentSize, type PictureStates } from './Pictures'
import { Departure, EditButton, Versions } from './Place'

export type Revoke = { readonly status: 'sending' } | { readonly status: 'failed'; readonly message: string }

export type Shown = {
  readonly open: OpenSession
  readonly palette: ChatPalette
  readonly diagram: MarkdownContext['diagram']
  readonly mention: ShowMention
  readonly mentions: MentionIndex
  readonly files: ListedFiles | undefined
  readonly state: ChatState | undefined
  readonly failureContext: StandingContext
  readonly canAct: boolean
  readonly dismissingFailure: boolean
  readonly compacting: boolean
  readonly waits: boolean
  readonly ringed: string | undefined
  readonly now: number
  readonly opened: ReadonlySet<string>
  readonly long: ReadonlySet<string>
  readonly copied: string | null
  readonly pictures: PictureStates
  readonly messageImages: MessageImageStates
  readonly loadsMessageImages: boolean
  readonly held: Readonly<Record<string, ReadonlyArray<HeldRule>>>
  readonly revokes: Readonly<Record<string, Revoke>>
  /** The bot's questions that the home tells of, which the phone draws to answer in place. */
  readonly questions: ReadonlySet<string>
  /** The question whose card lights up, and which time it does. */
  readonly lit: { readonly ask: string; readonly time: number; readonly still: boolean } | null
  /** Absent where the user cannot look at another place, such as while a message is on its way. */
  readonly tree: ChatTree | undefined
}

export const fullKey = (rowId: string) => `full/${rowId}`

const parsedRows = new WeakMap<ChatRow, Parsed>()

const parsedText = (row: ChatRow, text: string): Parsed => {
  const known = parsedRows.get(row)
  if (known) return known
  const parsed = parseMarkdown(text)
  parsedRows.set(row, parsed)
  return parsed
}

export const parsedRow = (row: ChatRow & { readonly text: string }): Parsed => parsedText(row, row.text)

const answerHeadings = [
  { fontSize: 20, lineHeight: 26 },
  { fontSize: 18, lineHeight: 24 },
]

const lookOf = (palette: ChatPalette, size: 'answer' | 'work'): MarkdownLook => ({
  ...(size === 'answer'
    ? { fontSize: 16, lineHeight: 23, color: palette.text }
    : { fontSize: 15, lineHeight: 21, color: palette.muted }),
  heading: (depth) => ({
    ...(answerHeadings[depth - 1] ?? { fontSize: 17, lineHeight: 23 }),
    fontWeight: '600',
  }),
  listGap: 3,
  listMarker: { color: size === 'answer' ? palette.text : palette.muted, minWidth: 17, paddingRight: 4 },
  listDot: { size: 5, left: 3, color: size === 'answer' ? palette.text : palette.muted },
  inlineCode: { fontSize: 13, rounded: { color: palette.sunken, radius: 5, above: 1, sides: 8 } },
  wide: 'scrolls',
})

const contextOf = (
  { palette, diagram, messageImages, loadsMessageImages, open, mention, mentions, files }: Shown,
  row: ChatAssistantRow | ChatReasoningRow,
  size: 'answer' | 'work',
): MarkdownContext => ({
  ...plainContext(palette, diagram, mention, pressLink({ ...open, entryId: row.id })),
  ...(row._tag === 'assistant'
    ? {
        image: (src) =>
          messageImageShown(messageImages, row.id, src, {
            canLoad: loadsMessageImages,
            streaming: row.streaming === true,
          }),
      }
    : {}),
  mentions,
  ...(files === undefined
    ? {}
    : {
        paths: {
          listed: files,
          press: (target: string) =>
            AppMessage.PressedFile({ pairingId: open.pairingId, sessionId: open.sessionId, target }),
        },
      }),
  look: lookOf(palette, size),
})

const numbers = { fontVariant: ['tabular-nums'] } as const

const pressedStyle = { opacity: 0.6 }

const Chevron = (h: H, palette: ChatPalette, open: boolean) =>
  turning.prop('angle', open ? 90 : 0).children(Icon(h, 'chevron', 14, palette.muted))

const CopyButton = (h: H, shown: Shown, rowId: string, text: string) =>
  Pressable(h, { onPress: AppMessage.PressedCopyMessage({ rowId, text }), props: { pressedStyle } })
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', 'Copy message')
    .style({ width: 36, height: 36, alignItems: 'center', justifyContent: 'center' })
    .children(
      shown.copied === rowId
        ? Icon(h, 'check', 16, shown.palette.muted)
        : Icon(h, 'copy', 15, shown.palette.muted),
    )

const Time = (h: H, palette: ChatPalette, at: number | undefined) =>
  at === undefined
    ? null
    : h.text.style({ fontSize: 13, color: palette.muted, ...numbers }).children(clockTime(at))

const foldedMessage = 176
const messageLine = 23
const foldedText = messageLine * (Math.floor(foldedMessage / messageLine) + 2)
export const longMessage = 352
// At most 52 characters fit a line on a 402 pt phone, so a guess from 60 stays below the real height.
const charactersPerLine = 60

/** The emoji that a bot put on a message or on the card of its question. */
const Reaction = (h: H, palette: ChatPalette, emoji: string) =>
  h.view
    .prop('testID', 'chat-reaction')
    .prop('pointerEvents', 'none')
    .style({
      padding: 2,
      borderRadius: 16,
      backgroundColor: palette.page,
    })
    .children(
      h.view
        .style({
          height: 26,
          paddingHorizontal: 7,
          borderRadius: 13,
          borderWidth: 1,
          borderColor: palette.line,
          alignItems: 'center',
          justifyContent: 'center',
        })
        .children(h.text.style({ fontSize: 14, lineHeight: 20, color: palette.text }).children(emoji)),
    )

const Message = (h: H, shown: Shown, { row, reaction }: Extract<ChatItem, { readonly kind: 'user' }>) => {
  const { palette, tree } = shown
  const long = shown.long.has(row.id)
  const full = shown.opened.has(fullKey(row.id))
  const pictures = row.pictures ?? []
  return h.view.style({ alignItems: 'flex-end', paddingBottom: 8 }).children(
    shown.state?.place === undefined ? null : Departure(h, palette, row, tree),
    row.author?.id === 'attn'
      ? h.text
          .prop('testID', 'chat-author')
          .style({ fontSize: 13, color: palette.muted, marginBottom: 4 })
          .children(row.author.name)
      : null,
    h.view
      .prop('testID', 'chat-message')
      .style({
        maxWidth: '85%',
        backgroundColor: palette.sunken,
        borderRadius: 20,
        paddingHorizontal: 14,
        paddingTop: pictures.length > 0 ? 14 : 10,
        paddingBottom: row.text === '' ? 14 : 10,
        gap: 8,
      })
      .children(
        pictures.length > 0 ? SentPictures(h, palette, shown.pictures, pictures) : null,
        row.text === ''
          ? null
          : h.view
              .style({
                overflow: 'hidden',
                ...(full ? {} : { maxHeight: long ? foldedMessage : longMessage }),
              })
              .children(
                SaidWithChips(
                  h,
                  h.text
                    .prop('selectable', true)
                    .style({
                      fontSize: 16,
                      lineHeight: messageLine,
                      color: palette.text,
                      flexShrink: 0,
                      ...(long && !full ? { height: foldedText } : {}),
                    })
                    .on('layout', ({ layout }) =>
                      !long && layout.height >= longMessage
                        ? AppMessage.MeasuredLongMessage({ rowId: row.id })
                        : undefined,
                    ),
                  withBroughtNames(row.text),
                  { chip: palette.page, ids: pictures.map(({ id }) => id), opens: true },
                ),
                long && !full ? Fade(h, palette.sunken) : null,
              ),
        long
          ? Pressable(h, {
              onPress: AppMessage.PressedChatFold({ key: fullKey(row.id) }),
              props: { pressedStyle },
            })
              .prop('accessibilityRole', 'button')
              .prop('accessibilityState', { expanded: full })
              .style({ minHeight: 44, marginTop: -4, marginBottom: -8, justifyContent: 'center' })
              .children(
                h.text
                  .style({ fontSize: 13, fontWeight: '600', color: palette.muted, textAlign: 'right' })
                  .children(full ? 'Show less' : 'Show full message'),
              )
          : null,
      ),
    reaction === undefined
      ? null
      : h.view.style({ marginTop: -8, marginRight: 6 }).children(Reaction(h, palette, reaction)),
    h.view
      .style({ flexDirection: 'row', alignItems: 'center', height: tree ? 44 : 36, marginRight: -2 })
      .children(
        tree ? Versions(h, palette, tree, row) : null,
        Time(h, palette, row.at),
        row.text === '' ? null : CopyButton(h, shown, row.id, row.text),
        tree ? EditButton(h, palette, tree, row) : null,
      ),
  )
}

const Compaction = (h: H, palette: ChatPalette, row: ChatNoticeRow) => {
  const running = row.event === 'compacting'
  const color = running
    ? palette.working
    : row.event === 'compaction_failed'
      ? palette.approval
      : palette.muted
  const rule = () => h.view.style({ flex: 1, minWidth: 8, height: 1, backgroundColor: palette.line })
  return h.view
    .prop('testID', 'chat-compaction')
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      gap: 8,
      paddingVertical: 14,
    })
    .children(
      rule(),
      Icon(h, 'shrink', 14, color),
      h.text
        .style({ flexShrink: 1, fontSize: 12, lineHeight: 17, color, textAlign: 'center', ...numbers })
        .children(running || row.at === undefined ? row.text : `${row.text}  ${clockTime(row.at)}`),
      rule(),
    )
}

const WorkingLine = (
  h: H,
  { palette, state, waits }: Shown,
  { thought }: Extract<ChatItem, { readonly kind: 'working' }>,
) => {
  const said = state?.status === 'compacting' ? 'Compacting' : 'Working'
  const status = h.view.style({ flexDirection: 'row', alignItems: 'center', gap: 6, minHeight: 40 }).children(
    waits
      ? h.text.style({ fontSize: 14, color: palette.approval }).children('Needs your OK')
      : h.view.style({ flexDirection: 'row', alignItems: 'center', gap: 6 }).children(
          Spinner(h, palette, 12),
          state?.since === undefined
            ? h.text.style({ fontSize: 14, color: palette.muted }).children(said)
            : Elapsed(h, {
                key: `${said}/${state.since}`,
                props: { said, since: state.since, color: palette.muted },
              }),
        ),
  )
  const preview = thought?.row ? thoughtPreview(thought.row.text, 'latest', thought.thinking) : ''
  const countLabel = thought ? counted(thought.count, 'thought', 'thoughts') : ''
  return h.view
    .prop('testID', 'chat-working')
    .style({
      marginBottom: 10,
      borderBottomWidth: 1,
      borderBottomColor: palette.line,
    })
    .children(
      status,
      thought === undefined
        ? null
        : Pressable(h, {
            onPress: AppMessage.PressedChatFold({ key: thought.key }),
            props: { pressedStyle },
          })
            .prop('testID', 'chat-working-thought')
            .prop('accessibilityRole', 'button')
            .prop('accessibilityState', { expanded: thought.open })
            .style({ flexDirection: 'row', alignItems: 'center', gap: 8, minHeight: 36, paddingBottom: 4 })
            .children(
              Icon(h, 'reasoning', 16, palette.muted),
              h.text
                .prop('numberOfLines', 1)
                .style({ flex: 1, fontSize: 13, color: palette.muted })
                .children(preview !== '' ? preview : countLabel),
              preview !== ''
                ? h.text.style({ fontSize: 12, color: palette.muted, ...numbers }).children(countLabel)
                : null,
              Chevron(h, palette, thought.open),
            ),
    )
}

const Work = (h: H, palette: ChatPalette, item: Extract<ChatItem, { readonly kind: 'work' }>) =>
  Pressable(h, { onPress: AppMessage.PressedChatFold({ key: item.key }), props: { pressedStyle } })
    .prop('testID', 'chat-work')
    .prop('accessibilityRole', 'button')
    .prop('accessibilityState', { expanded: item.open })
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      gap: 8,
      minHeight: 40,
      marginBottom: 6,
      borderBottomWidth: 1,
      borderBottomColor: palette.line,
    })
    .children(
      h.text.style({ fontSize: 14, color: palette.muted, ...numbers }).children(workedFor(item.row.ms)),
      h.text
        .prop('numberOfLines', 1)
        .style({ flex: 1, fontSize: 13, color: palette.muted, ...numbers })
        .children(workDone([item.row])),
      Chevron(h, palette, item.open),
    )

const Notice = (h: H, palette: ChatPalette, row: ChatNoticeRow) =>
  h.text
    .prop('testID', 'chat-notice')
    .style({ fontSize: 13, lineHeight: 19, color: palette.muted, paddingVertical: 6 })
    .children(row.text)

const callIcon = ({ kind, server }: ChatCallRow): ChatIcon => (server ? 'other' : kind)

export const patchColor = (palette: ChatPalette, line: string) =>
  line.startsWith('+') && !line.startsWith('+++')
    ? palette.added
    : line.startsWith('-') && !line.startsWith('---')
      ? palette.removed
      : line.startsWith('@@')
        ? palette.muted
        : palette.text

const Box = (h: H, palette: ChatPalette, texts: ReadonlyArray<{ text: string; color: string }>) =>
  h.scroll
    .prop('testID', 'chat-output')
    .prop('nestedScrollEnabled', true)
    .style({
      maxHeight: 190,
      flexGrow: 0,
      marginLeft: 24,
      marginBottom: 10,
      backgroundColor: palette.sunken,
      borderRadius: 10,
    })
    .children(
      h.scroll
        .horizontal()
        .prop('nestedScrollEnabled', true)
        .prop('contentContainerStyle', { paddingHorizontal: 11, paddingVertical: 9 })
        .children(
          h.text
            .prop('selectable', true)
            .style({ ...monospace, fontSize: 13, lineHeight: 19, color: palette.text })
            .children(
              ...texts.map(({ text, color }, index) =>
                h.text.key(String(index)).style({ color }).children(text),
              ),
            ),
        ),
    )

const bodyOf = (palette: ChatPalette, call: ChatCallRow, said: string | undefined) => {
  const subject = callSubject(call)
  const command =
    said !== undefined
      ? call.command?.text || call.subject
      : call.command && call.command.text !== subject
        ? call.command.text
        : undefined
  const patch = call.diff?.patch.split('\n').map((line) => ({ text: line, color: patchColor(palette, line) }))
  const output = call.output?.text
  const parts = [
    ...(command === undefined || command === '' ? [] : [[{ text: command, color: palette.text }]]),
    ...(patch === undefined ? [] : [patch]),
    ...(output === undefined || output === '' ? [] : [[{ text: output, color: palette.text }]]),
  ]
  const lines = parts.flatMap((part, index) =>
    index === 0 ? part : [{ text: '', color: palette.text }, ...part],
  )
  const shown =
    lines.length === 0 && heldBack(call) && subject !== '' ? [{ text: subject, color: palette.text }] : lines
  return shown.map((line, index) => (index === 0 ? line : { ...line, text: `\n${line.text}` }))
}

const Answered = (h: H, { palette, held, revokes }: Shown, call: ChatCallRow) => {
  const said = answered(call)
  if (said === undefined) return null
  const { words, rule } = call.approval!
  const answer = rule && answerOf(rule)
  const rules = answer === undefined ? undefined : held[answer]
  const inForce = rules !== undefined && rules.length > 0
  const revoke = answer === undefined || !inForce ? undefined : revokes[answer]
  const line = (key: string) => h.text.key(key).style({ fontSize: 13, lineHeight: 19, color: palette.muted })
  return h.view
    .prop('testID', 'chat-answered')
    .style({ paddingLeft: 24, paddingBottom: 8 })
    .children(
      line('said').children(said),
      words ? line('words').children(`You wrote: “${words}”`) : null,
      rule
        ? h.view.style({ flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center' }).children(
            line('rule').children(
              'Allows ',
              h.text
                .style({ ...monospace, fontSize: 12.5, color: palette.text })
                .children(inForce ? rules.map(({ pattern }) => pattern).join(', ') : patternWords(rule)),
              rule.scope === 'always' ? ' in every chat' : ' in this session',
              rules === undefined ? '' : inForce ? ' · In force · ' : ' · No longer in force',
            ),
            !inForce
              ? null
              : Pressable(h, {
                  onPress: AppMessage.PressedRevokeRule({
                    answer: answerOf(rule),
                    ruleIds: rules.map(({ id }) => id),
                  }),
                  props: { disabled: revoke?.status === 'sending', hitSlop: 12, pressedStyle },
                })
                  .prop('accessibilityRole', 'button')
                  .prop('accessibilityLabel', 'Revoke')
                  .children(
                    h.text
                      .style({ fontSize: 13, lineHeight: 19, fontWeight: '600', color: palette.accent })
                      .children(revoke?.status === 'sending' ? 'Revoking…' : 'Revoke'),
                  ),
          )
        : null,
      revoke?.status === 'failed'
        ? h.text
            .prop('accessibilityRole', 'alert')
            .style({ fontSize: 13, lineHeight: 19, color: palette.error })
            .children(revoke.message)
        : null,
    )
}

const firstNonEmptyLine = (text: string | undefined): string | undefined =>
  text
    ?.split('\n')
    .map((line) => line.trim())
    .find((line) => line !== '')

const heldSubject = (call: ChatCallRow): string => {
  if (call.kind === 'execute' && !call.server && !call.subject?.trim()) {
    return (
      firstNonEmptyLine(call.approval?.command) ?? firstNonEmptyLine(call.command?.text) ?? callSubject(call)
    )
  }
  return callSubject(call)
}

const Held = (h: H, { palette, ringed }: Shown, call: ChatCallRow) => {
  const subject = heldSubject(call)
  return Pressable(h, { onPress: AppMessage.PressedWaitingCall({ call: call.id }), props: { pressedStyle } })
    .prop('testID', 'chat-waiting-call')
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', `Needs your OK · ${waitingFor(call)}: ${subject}`)
    .prop('accessibilityState', { selected: ringed === call.id })
    .style({
      borderWidth: 1,
      borderColor: ringed === call.id ? palette.approvalFill : palette.line,
      borderRadius: 12,
      paddingVertical: 8,
      paddingHorizontal: 12,
      marginVertical: 2,
    })
    .children(
      h.view
        .style({ flexDirection: 'row', alignItems: 'center', gap: 8 })
        .children(
          ToolApprovalMark(h, palette, call.id),
          h.text
            .style({ flexShrink: 1, fontSize: 13, fontWeight: '600', color: palette.approval })
            .children(`Needs your OK · ${waitingFor(call)}`),
        ),
      h.text
        .prop('numberOfLines', 1)
        .style({ ...monospace, fontSize: 13, lineHeight: 19, color: palette.muted, marginTop: 2 })
        .children(subject),
    )
}

const lineLook = { flexDirection: 'row', alignItems: 'center', gap: 8, minHeight: 36 } as const

const leastTime = 1000

const Change = (h: H, palette: ChatPalette, { added = 0, removed = 0 }: NonNullable<ChatCallRow['diff']>) =>
  h.text
    .key('change')
    .style({ ...monospace, fontSize: 12 })
    .children(
      h.text.style({ color: palette.added }).children(`+${added}`),
      h.text.style({ color: palette.removed }).children(` −${removed}`),
    )

const callEnds = (palette: ChatPalette, { status }: ChatCallRow) => {
  switch (status) {
    case 'failed':
      return { icon: 'failed', color: palette.error, said: 'Failed' } as const
    case 'interrupted':
      return { icon: 'stopped', color: palette.muted, said: 'Stopped' } as const
    default:
      return undefined
  }
}

const Call = (
  h: H,
  shown: Shown,
  call: ChatCallRow,
  { open, repeated }: Pick<Extract<ChatItem, { readonly kind: 'step' }>, 'open' | 'repeated'>,
) => {
  const { palette } = shown
  if (call.approval?.state === 'waiting') return Held(h, shown, call)
  const refused = heldBack(call)
  const running = call.status === 'running' && !refused
  const said = callSaid(call)
  const body = open ? bodyOf(palette, call, said) : []
  const opens =
    call.calls !== undefined ||
    refused ||
    said !== undefined ||
    Boolean(call.output?.text || call.diff || call.command?.text)
  const ms = repeated?.ms ?? call.ms
  const ends = refused ? undefined : callEnds(palette, call)
  const actsOnFile = call.kind === 'read' || call.kind === 'edit'
  const did = call.calls ? workDone([{ calls: call.calls, files: 0 }]) : ''
  const inside = [
    Icon(h, callIcon(call), 16, palette.muted).key('icon'),
    said === undefined || refused
      ? h.text.key('verb').style({ fontSize: 14, color: palette.text }).children(callVerb(call))
      : null,
    said !== undefined
      ? h.text
          .key('said')
          .prop('numberOfLines', 1)
          .style({ flex: 1, fontSize: 14, color: refused ? palette.muted : palette.text })
          .children(said)
      : h.text
          .key('subject')
          .prop('numberOfLines', 1)
          .prop('ellipsizeMode', actsOnFile ? 'head' : 'tail')
          .style({ ...monospace, flex: 1, fontSize: 13, color: palette.muted })
          .children(callSubject(call)),
    call.diff && !refused ? Change(h, palette, call.diff) : null,
    repeated === undefined
      ? null
      : h.text
          .key('times')
          .style({ ...monospace, fontSize: 12, color: palette.muted })
          .children(`×${repeated.times}`),
    running || refused || ms === undefined || ms < leastTime
      ? null
      : h.text
          .key('took')
          .style({ fontSize: 12, color: palette.muted, ...numbers })
          .children(took(ms)),
    running
      ? Spinner(h, palette, 12).key('running').prop('accessibilityLabel', 'Running')
      : ends && Icon(h, ends.icon, 15, ends.color).key('ends').prop('accessibilityLabel', ends.said),
    opens ? Chevron(h, palette, open).key('chevron') : null,
  ]
  return h.view.prop('testID', 'chat-call').children(
    opens
      ? Pressable(h, { onPress: AppMessage.PressedChatFold({ key: call.id }), props: { pressedStyle } })
          .prop('accessibilityRole', 'button')
          .prop('accessibilityState', { expanded: open })
          .style(lineLook)
          .children(...inside)
      : h.view.style(lineLook).children(...inside),
    did === ''
      ? null
      : h.text
          .prop('testID', 'chat-agent-did')
          .style({
            fontSize: 12,
            lineHeight: 16,
            color: palette.muted,
            marginTop: -6,
            marginLeft: 24,
            paddingBottom: 6,
          })
          .children(did),
    body.length > 0 ? Box(h, palette, body) : null,
    Answered(h, shown, call),
  )
}

const Step = (h: H, shown: Shown, item: Extract<ChatItem, { readonly kind: 'step' }>) => {
  const { palette } = shown
  const { row } = item
  switch (row._tag) {
    case 'assistant':
      return h.view
        .style({ paddingBottom: 8 })
        .children(ParsedMarkdown(h, contextOf(shown, row, 'work'), parsedRow(row)))
    case 'notice':
      return isCompaction(row) ? Compaction(h, palette, row) : Notice(h, palette, row)
    case 'call':
      return Call(h, shown, row, item)
    case 'reasoning': {
      const hasText = row.text.trim() !== ''
      const preview = hasText ? thoughtPreview(row.text, 'first', item.thinking) : ''
      const said = h.text
        .prop('numberOfLines', 1)
        .style({ flex: 1, fontSize: 14, color: item.thinking ? palette.working : palette.muted })
        .children(preview !== '' ? preview : item.thinking ? 'Thinking…' : 'Thought')
      const mark = item.thinking
        ? h.view.style({ width: 16, alignItems: 'center' }).children(Spinner(h, palette, 12))
        : Icon(h, 'reasoning', 16, palette.muted)
      return h.view.prop('testID', 'chat-reasoning').children(
        !hasText
          ? h.view.style(lineLook).children(mark, said)
          : Pressable(h, { onPress: AppMessage.PressedChatFold({ key: row.id }), props: { pressedStyle } })
              .prop('accessibilityRole', 'button')
              .prop('accessibilityState', { expanded: item.open })
              .style(lineLook)
              .children(mark, said, Chevron(h, palette, item.open)),
        item.open && hasText
          ? h.view
              .style({ paddingLeft: 24, paddingBottom: 8 })
              .children(ParsedMarkdown(h, contextOf(shown, row, 'work'), parsedRow(row)))
          : null,
      )
    }
  }
}

const Aside = (h: H, palette: ChatPalette, text: string) =>
  h.text
    .prop('selectable', true)
    .style({
      fontSize: 14,
      lineHeight: 20,
      color: palette.text,
      backgroundColor: palette.sunken,
      borderRadius: 10,
      overflow: 'hidden',
      paddingHorizontal: 12,
      paddingVertical: 9,
      marginBottom: 8,
    })
    .children(text)

const Ended = (h: H, shown: Shown, row: ChatEndRow) => {
  const { palette } = shown
  const failure = failureOfRow(row, shown.failureContext)
  if (failure === undefined) {
    return h.view
      .style({ paddingTop: 10 })
      .children(
        h.text
          .prop('testID', 'chat-end')
          .style({ flexShrink: 1, fontSize: 14, lineHeight: 20, color: palette.approval })
          .children('Stopped before it answered'),
      )
  }
  const open = shown.opened.has(row.id)
  return failure.isOver
    ? FailureLine(h, palette, failure, { key: row.id, open, dismissing: shown.dismissingFailure })
    : FailureCard(h, palette, failure, {
        key: row.id,
        open,
        canAct: shown.canAct,
        dismissing: shown.dismissingFailure,
        compacting: shown.compacting,
      })
}

const Handed = (h: H, palette: ChatPalette, item: Extract<ChatItem, { readonly kind: 'handed' }>) =>
  h.view
    .prop('testID', 'chat-handed')
    .style({ paddingBottom: 4 })
    .children(
      Pressable(h, { onPress: AppMessage.PressedChatFold({ key: item.key }), props: { pressedStyle } })
        .prop('accessibilityRole', 'button')
        .prop('accessibilityState', { expanded: item.open })
        .style(lineLook)
        .children(
          Icon(h, 'bell', 14, palette.muted),
          h.text
            .prop('numberOfLines', 1)
            .style({ flexShrink: 1, fontSize: 13, color: palette.muted })
            .children(cameFrom(item.row)),
          item.row.at === undefined
            ? null
            : h.text
                .style({ fontSize: 13, color: palette.muted, ...numbers })
                .children(`· ${clockTime(item.row.at)}`),
          Chevron(h, palette, item.open),
        ),
      item.open ? Aside(h, palette, item.row.text) : null,
    )

const depthOf = (item: ChatItem | undefined) => (item !== undefined && 'depth' in item ? item.depth : 0)

const Nested = <E>(h: H, palette: ChatPalette, depth: number, closes: number, element: E): any =>
  depth === 0
    ? element
    : h.view
        .style({
          marginLeft: 3,
          marginBottom: depth <= closes ? 8 : 0,
          paddingLeft: 10,
          borderLeftWidth: 1,
          borderLeftColor: palette.line,
        })
        .children(Nested(h, palette, depth - 1, closes, element))

const linesAtLeast = (text: string) => Math.max(1, Math.floor(text.length / charactersPerLine))

const leastMessage = ({
  row: { text, pictures = [] },
  reaction,
}: Extract<ChatItem, { readonly kind: 'user' }>) =>
  (reaction === undefined ? 0 : 22) +
  (text === '' ? 0 : Math.min(longMessage, 23 * linesAtLeast(text))) +
  (pictures.length === 0 ? 0 : Math.max(...pictures.map((picture) => sentSize(picture).height)) + 8) +
  64

const replyDotsHeight = 40

export const litFor = 1_900
const fadesAfter = 855
const fadesOut = Animation.timing({ duration: litFor - fadesAfter, delay: fadesAfter })

/** Lights up the border of a card that the user was brought to. */
const CardLight = (h: H, palette: ChatPalette, { time, still }: NonNullable<Shown['lit']>) => {
  const light = h.view
    .key(`light/${time}`)
    .prop('testID', 'card-light')
    .prop('pointerEvents', 'none')
    .style({
      position: 'absolute',
      left: -2,
      right: -2,
      top: -2,
      bottom: cardSpace - 2,
      borderWidth: 3,
      borderRadius: 12,
      borderColor: palette.waiting,
    })
  return still ? light : Animation.style(light, { opacity: 0 }, fadesOut, { opacity: 1 })
}

export const leastHeight = (item: ChatItem): number => {
  switch (item.kind) {
    case 'day':
      return 47
    case 'user':
      return leastMessage(item)
    case 'handed':
      return 40 + (item.open ? 20 * linesAtLeast(item.row.text) + 26 : 0)
    case 'notice':
      return 31
    case 'compaction':
      return 45
    case 'card':
      return 21 * linesAtLeast(item.row.text) + 48
    case 'working':
      return item.thought ? 90 : 50
    case 'work':
      return 46
    case 'reading':
      return 36
    case 'step':
      return item.row._tag === 'assistant' || item.row._tag === 'notice'
        ? 21 * linesAtLeast(item.row.text)
        : 36
    case 'answer':
      return 23 * linesAtLeast(item.row.text) + 10 + (item.settled ? 36 : 0)
    case 'end':
      return 30
    case 'turnEnd':
      return 0
    case 'replyComes':
      return replyDotsHeight
  }
}

export const ItemView = (h: H, shown: Shown, item: ChatItem, next: ChatItem | undefined): any => {
  const { palette } = shown
  const nested = (element: unknown) =>
    Nested(h, palette, depthOf(item), depthOf(item) - depthOf(next), element)
  switch (item.kind) {
    case 'day':
      return h.text
        .prop('accessibilityRole', 'header')
        .style({
          textAlign: 'center',
          fontSize: 12,
          lineHeight: 17,
          color: palette.muted,
          paddingTop: 14,
          paddingBottom: 16,
        })
        .children(dayName(item.at, shown.now))
    case 'user':
      return Message(h, shown, item)
    case 'handed':
      return Handed(h, palette, item)
    case 'notice':
      return Notice(h, palette, item.row)
    case 'compaction':
      return Compaction(h, palette, item.row)
    case 'card': {
      const { pairingId } = shown.open
      const askId = askOfCard(item.row)
      return h.view.children(
        askId !== undefined && shown.questions.has(askId)
          ? Ask(h, { key: askId, props: { pairingId, askId, place: 'card' } })
          : Card(h, {
              key: item.row.id,
              props: { pairingId, row: item.row },
              onEmit: () => AppMessage.TookCardKeyboard(),
            }),
        shown.lit !== null && askId === shown.lit.ask ? CardLight(h, palette, shown.lit) : null,
        item.reaction === undefined
          ? null
          : h.view
              .style({ position: 'absolute', right: 6, bottom: 4 })
              .children(Reaction(h, palette, item.reaction)),
      )
    }
    case 'working':
      return WorkingLine(h, shown, item)
    case 'work':
      return nested(Work(h, palette, item))
    case 'step':
      return nested(Step(h, shown, item))
    case 'reading':
      return nested(
        item.failed === undefined
          ? h.view
              .style(lineLook)
              .children(
                Spinner(h, palette, 12),
                h.text.style({ fontSize: 14, color: palette.muted }).children('Reading…'),
              )
          : h.view
              .style(lineLook)
              .children(
                h.text
                  .prop('accessibilityRole', 'alert')
                  .style({ flex: 1, fontSize: 13, color: palette.approval })
                  .children(`Couldn’t read its calls: ${item.failed}`),
                Retry(h, palette, AppMessage.PressedReadFold({ rowId: item.rowId })),
              ),
      )
    case 'answer':
      return h.view
        .prop('testID', 'chat-answer')
        .style({ paddingTop: 10 })
        .children(
          ParsedMarkdown(h, contextOf(shown, item.row, 'answer'), parsedRow(item.row)),
          ...linkedSurfaces(item.row.text, parsedRow(item.row)).map((surfaceId) =>
            h.view
              .key(`surface/${surfaceId}`)
              .style({ paddingTop: 10 })
              .children(
                Surface(h, {
                  key: `${item.row.id}/${surfaceId}`,
                  props: { pairingId: shown.open.pairingId, surfaceId },
                }),
              ),
          ),
          item.settled
            ? h.view
                .style({ flexDirection: 'row', alignItems: 'center', minHeight: 36, marginLeft: -10 })
                .children(CopyButton(h, shown, item.row.id, item.row.text), Time(h, palette, item.settled.at))
            : null,
        )
    case 'end':
      return Ended(h, shown, item.row)
    case 'replyComes':
      return h.view
        .prop('testID', 'chat-reply-comes')
        .prop('accessible', true)
        .prop('accessibilityLabel', 'Working')
        .style({ height: replyDotsHeight, justifyContent: 'center', alignItems: 'flex-start' })
        .children(HoppingDots(h, { dot: 9, gap: 6, hop: 5.5 }, palette.muted))
    case 'turnEnd':
      return h.view.style({ height: next === undefined ? 0 : 26 })
  }
}

export const Retry = (h: H, palette: ChatPalette, onPress: AppMessage) =>
  Pressable(h, { onPress, props: { hitSlop: 12, pressedStyle } })
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', 'Try again')
    .children(h.text.style({ fontSize: 13, fontWeight: '600', color: palette.accent }).children('Try again'))
