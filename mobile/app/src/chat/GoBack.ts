import { AccessibilityInfo, Animation, Pressable } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Subscription from '@effect/ui/Subscription'
import * as UiSchema from '@effect/ui/UiSchema'
import type { ChatItem } from 'attn-phone-core/chat/items'
import { lineOf, type Leaving, type PointFiles, type Summary } from 'attn-phone-core/chat/goBack'
import type { ChatWentBackRow } from 'attn-phone-core/chat/rows.generated'
import { counted } from 'attn-phone-core/chat/words'
import { Schema, Stream } from 'effect'
import { AppMessage, type OpenSession } from '../model'
import type { ChatPalette, H } from '../ui'
import { Fade, Icon, Spinner, type ChatIcon } from './Marks'

// The sizes of the card in look.html on s-t0xqm1.
const deck = { width: 34, height: 24 }
const deckCard = { width: 25, height: 16 }
const cardRadius = 14
const cardGap = 20
const target = 44
const rowHeight = 52
const choiceHeight = 36
const lineSquares = 5
const summaryFold = 3 * 21
// A row of a card reaches under the next one, or the page shows through where their edges round apart.
const rowOverlap = 1

// How the desktop shows what was set aside, in blocks/turn_deck.rs.
const asideStrength = 0.55

const pressedStyle = { opacity: 0.6 }

// The desktop's FOLD, a spring of 0.42 s with a bounce of 0.12, as stiffness and damping for a mass of 1.
const fold = Animation.spring({ stiffness: 224, damping: 26.3, mass: 1 })
const foldsFrom = 48

export const goBackCardHeight = rowHeight + cardGap

const messages = (turns: number) => counted(turns, 'message', 'messages')

type Card = { readonly key: string; readonly left: number; readonly top: number }

const cardsOf = (turns: number): ReadonlyArray<Card> =>
  turns === 1
    ? [{ key: 'only', left: 2, top: 4 }]
    : [
        { key: 'behind', left: 5, top: 5 },
        { key: 'front', left: 0, top: 0 },
      ]

const cardLook = (color: string, fill: string, { left, top }: Card) =>
  ({
    position: 'absolute',
    left,
    top,
    ...deckCard,
    borderRadius: 4,
    borderWidth: 1.3,
    borderColor: color,
    backgroundColor: fill,
  }) as const

const Deck = (h: H, palette: ChatPalette, turns: number) =>
  h.view
    .key('deck')
    .style({ ...deck, flexShrink: 0 })
    .children(
      ...cardsOf(turns).map((card) =>
        h.view.key(card.key).style(cardLook(palette.goBackEdge, palette.sunken, card)),
      ),
    )

const FoldMessage = UiSchema.TaggedEnum({ LearnedReduceMotion: { reduced: Schema.Boolean } })

/** The turns that leave fold into the deck, or it is just there for someone who asked for less motion. */
const FoldingDeck = Native.component({
  name: 'FoldingDeck',
  props: Schema.Struct({ turns: Schema.Finite, color: Schema.String, fill: Schema.String }),
  model: Schema.Struct({ motion: Schema.Literals(['asking', 'reduced', 'full']) }),
  message: FoldMessage,
}).make({
  init: () => ({ motion: 'asking' as const }),
  update: {
    LearnedReduceMotion: (_, { reduced }) => ({ motion: reduced ? ('reduced' as const) : ('full' as const) }),
  },
  subscriptions: ({ model }) => [
    model.motion === 'asking' &&
      Subscription.make(
        'reduce-motion',
        Stream.fromEffect(AccessibilityInfo.isEnabled('reduceMotion')).pipe(
          Stream.map((reduced) => FoldMessage.LearnedReduceMotion({ reduced })),
        ),
      ),
  ],
  view: (h, { motion }) => {
    const { turns, color, fill } = h.props
    const cards = cardsOf(turns)
    const drawn = (card: Card, index: number) =>
      motion === 'full'
        ? Animation.style(
            h.view.key(card.key).style(cardLook(color, fill, card)),
            { opacity: 1, transform: [{ translateY: 0 }] },
            fold,
            { opacity: 0, transform: [{ translateY: foldsFrom * (cards.length - index) }] },
          )
        : h.view.key(`${card.key}-still`).style(cardLook(color, fill, card))
    return h.view.style({ ...deck, flexShrink: 0 }).children(...(motion === 'asking' ? [] : cards.map(drawn)))
  },
})

/** The count, which is never cut, and the first words. The files that went along begin a second line. */
const Said = (
  h: H,
  palette: ChatPalette,
  count: string,
  words: string | undefined,
  moved?: string | undefined,
) =>
  h.view
    .key('said')
    .style({ flex: 1, flexDirection: moved === undefined ? 'row' : 'column', minWidth: 0 })
    .children(
      h.text
        .key('count')
        .style({ flexShrink: 0, fontSize: 15, lineHeight: 21, fontWeight: '500', color: palette.text })
        .children(count),
      words === undefined && moved === undefined
        ? null
        : h.text
            .key('words')
            .prop('numberOfLines', 1)
            .style({ flexShrink: 1, fontSize: 15, lineHeight: 21, color: palette.muted })
            .children(`${moved ?? ''}${words === undefined ? '' : ` · ${words}`}`),
    )

const RowButton = (
  h: H,
  icon: ChatIcon,
  color: string,
  label: string,
  onPress: AppMessage | (() => AppMessage),
) =>
  Pressable(h, { onPress, props: { pressedStyle } })
    .key(icon)
    .prop('accessible', true)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .style({ width: target, height: target, alignItems: 'center', justifyContent: 'center' })
    .children(Icon(h, icon, 19, color))

const rowLook = {
  flexDirection: 'row',
  alignItems: 'center',
  gap: 8,
  minHeight: rowHeight,
  paddingLeft: 12,
  paddingRight: 4,
} as const

export const GoBackButton = (h: H, palette: ChatPalette, rowId: string, bringsBack: boolean) =>
  RowButton(
    h,
    'goBack',
    palette.muted,
    bringsBack ? 'Go back to here' : 'Go back to here. This is final',
    AppMessage.PressedGoBack({ rowId }),
  )

const agentName = (agent: string | undefined) => agent ?? 'The agent'

const WordButton = (h: H, color: string, label: string, onPress: AppMessage) =>
  Pressable(h, { onPress, props: { pressedStyle } })
    .key(label)
    .prop('accessible', true)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .style({ minHeight: target, justifyContent: 'center' })
    .children(h.text.style({ fontSize: 15, lineHeight: 21, fontWeight: '500', color }).children(label))

const part = (palette: ChatPalette) =>
  ({ borderTopWidth: 1, borderTopColor: palette.line, paddingHorizontal: 16 }) as const

const summaryTitle = (h: H, palette: ChatPalette, title: string) =>
  h.text
    .key('title')
    .prop('numberOfLines', 1)
    .style({ flex: 1, fontSize: 13, lineHeight: 18, color: palette.muted })
    .children(title)

/** What a chat that goes back can do about a summary of the turns that leave. */
export type Summarizing = {
  readonly summary: Summary | null
  readonly offered: boolean
  readonly works: boolean
}

/** A control on a line of its own under the head of the card, framed as the desktop's is where a chat is narrow. */
const Choice = (
  h: H,
  palette: ChatPalette,
  key: string,
  look: {
    readonly icon: ChatIcon
    readonly label: string
    readonly onPress: AppMessage | (() => AppMessage)
    readonly hint?: string
    readonly mark?: unknown
    readonly chosen?: boolean
    readonly disabled?: boolean
    readonly note?: string
  },
) => {
  const { chosen = false, disabled = false } = look
  return h.view
    .key(key)
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      gap: 10,
      paddingHorizontal: 12,
      paddingBottom: target - choiceHeight,
    })
    .children(
      Pressable(h, {
        onPress: look.onPress,
        props: { disabled, pressedStyle, hitSlop: (target - choiceHeight) / 2 },
      })
        .key('choice')
        .prop('accessible', true)
        .prop('accessibilityRole', 'button')
        .prop('accessibilityLabel', look.label)
        .prop('accessibilityHint', look.hint)
        .prop('accessibilityState', { disabled, ...(look.chosen === undefined ? {} : { selected: chosen }) })
        .style({
          flexDirection: 'row',
          alignItems: 'center',
          flexShrink: 0,
          gap: 8,
          height: choiceHeight,
          paddingHorizontal: 12,
          borderWidth: 1,
          borderRadius: 10,
          borderColor: chosen ? palette.muted : palette.line,
          backgroundColor: chosen ? palette.line : palette.sunken,
          opacity: disabled ? 0.5 : 1,
        })
        .children(
          Icon(h, look.icon, 16, palette.muted),
          (look.mark ?? null) as any,
          h.text
            .key('label')
            .style({ fontSize: 14, lineHeight: 19, fontWeight: '500', color: palette.text })
            .children(look.label),
        ),
      look.note === undefined
        ? null
        : h.text
            .key('note')
            .prop('numberOfLines', 2)
            .style({ flex: 1, fontSize: 13, lineHeight: 17, color: palette.muted })
            .children(look.note),
    )
}

const AskSummary = (h: H, palette: ChatPalette, open: OpenSession, works: boolean) =>
  Choice(h, palette, 'ask', {
    icon: 'edit',
    label: 'Keep a summary',
    onPress: () => AppMessage.PressedKeepSummary({ ...open, requestId: crypto.randomUUID() }),
    disabled: works,
    ...(works ? { note: 'once the agent stops working' } : {}),
  })

const files = (count: number) => counted(count, 'file', 'files')

/** How the lines that changed since the message divide into written and taken out: gray once they leave too. */
const LineSquares = (h: H, palette: ChatPalette, written: number, takenOut: number, leaves: boolean) => {
  const share = Math.floor((lineSquares * takenOut) / (written + takenOut))
  const red = takenOut === 0 ? 0 : written === 0 ? lineSquares : Math.min(Math.max(share, 1), lineSquares - 1)
  return h.view
    .key('lines')
    .style({ flexDirection: 'row', gap: 2 })
    .children(
      ...Array.from({ length: lineSquares }, (_, square) =>
        h.view.key(String(square)).style({
          width: 8,
          height: 8,
          borderRadius: 2,
          backgroundColor: leaves
            ? palette.muted
            : square < lineSquares - red
              ? palette.added
              : palette.removed,
        }),
      ),
    )
}

/** What a chat that goes back knows about its files, and whether they go back too. */
export type TakingFiles = { readonly files: PointFiles | null; readonly takes: boolean }

/**
 * Says whether the files go back too, when some changed since the message, something keeps them, or the agent
 * works and may still change them.
 */
const FilesChoice = (
  h: H,
  palette: ChatPalette,
  open: OpenSession,
  { files: known, takes }: TakingFiles,
  works: boolean,
) => {
  const toggle = {
    icon: takes ? 'goBack' : 'file',
    onPress: AppMessage.PressedPointFiles(open),
    chosen: takes,
  } as const
  const leave = 'Leaves the files as they are'
  if (known?._tag === 'Stay')
    return Choice(h, palette, 'files', {
      ...toggle,
      icon: 'file',
      chosen: false,
      label: 'Files stay',
      disabled: true,
      note: known.why,
    })
  const take = 'Takes the files back to how they were before this message'
  const kept =
    takes && known?._tag === 'Change' && known.leftOut > 0
      ? { note: `${known.leftOut} more stay: attn kept no copy` }
      : {}
  const moves = known?._tag === 'Moved' || (known?._tag === 'Change' && works)
  if (takes && (moves || known?._tag !== 'Change' || known.changes === 0))
    return Choice(h, palette, 'files', { ...toggle, label: 'Files go back', hint: leave, ...kept })
  if (moves) return Choice(h, palette, 'files', { ...toggle, label: 'Files stay', hint: take })
  if (known?._tag !== 'Change') return null
  const { changes, added, removed } = known
  if (changes === 0) return null
  const one = changes === 1
  const lines = added + removed > 0
  const since = lines ? ` (+${removed} −${added} lines since)` : ''
  return Choice(h, palette, 'files', {
    ...toggle,
    label: `${files(changes)} ${takes ? (one ? 'goes back' : 'go back') : one ? 'stays' : 'stay'}`,
    hint: takes ? leave : `${take}${since}`,
    ...(lines ? { mark: LineSquares(h, palette, removed, added, takes) } : {}),
    ...kept,
  })
}

const KeptSummary = (
  h: H,
  palette: ChatPalette,
  open: OpenSession,
  agent: string,
  summary: Exclude<Summary, { readonly _tag: 'Failed' }>,
) => {
  const coming = summary._tag === 'Coming'
  return h.view
    .key('summary')
    .prop('testID', 'chat-summary')
    .style({ ...part(palette), paddingBottom: coming ? 0 : 12 })
    .children(
      h.view
        .key('head')
        .style({ flexDirection: 'row', alignItems: 'center', gap: 8 })
        .children(
          coming ? Spinner(h, palette, 12).key('writes') : null,
          summaryTitle(
            h,
            palette,
            coming ? `${agent} writes a summary…` : `Summary for ${agent}, you can edit it`,
          ).prop('accessibilityLiveRegion', 'polite'),
          WordButton(h, palette.text, 'Remove', AppMessage.PressedRemoveSummary(open)).prop(
            'accessibilityLabel',
            'Remove the summary',
          ),
        ),
      coming
        ? null
        : h.input
            .key('words')
            .value(summary.text)
            .prop('multiline', true)
            .prop('scrollEnabled', false)
            .prop('accessibilityLabel', 'Summary, you can edit it')
            .style({ padding: 0, fontSize: 15, lineHeight: 21, color: palette.text })
            .on('input', ({ value }) => AppMessage.ChangedSummary({ ...open, value })),
    )
}

export const LeavingCard = (
  h: H,
  palette: ChatPalette,
  open: OpenSession,
  agent: string,
  leaving: Leaving,
  { summary, offered, works }: Summarizing,
  takingFiles: TakingFiles,
) => {
  const { said, turns, sent, point } = leaving
  const count = `${messages(turns)} will leave${point.bringsBack ? '' : ' for good'}`
  const kept = summary !== null && summary._tag !== 'Failed' ? summary : null
  return h.view
    .prop('testID', 'chat-leaving')
    .style({
      marginBottom: cardGap,
      borderWidth: 1,
      borderRadius: cardRadius,
      borderColor: palette.goBackEdge,
      backgroundColor: palette.surface,
    })
    .children(
      h.view
        .key('head')
        .style(rowLook)
        .children(
          FoldingDeck(h, { key: 'deck', props: { turns, color: palette.goBackEdge, fill: palette.sunken } }),
          sent
            ? Said(h, palette, count, said)
                .prop('accessible', true)
                .prop('accessibilityRole', 'progressbar')
                .prop('accessibilityLabel', `Going back, ${count}`)
            : Said(h, palette, count, said),
          sent ? null : RowButton(h, 'close', palette.text, 'Cancel', AppMessage.PressedCancelGoBack(open)),
        ),
      sent ? null : FilesChoice(h, palette, open, takingFiles, works),
      kept === null ? null : KeptSummary(h, palette, open, agent, kept),
      offered && kept === null ? AskSummary(h, palette, open, works) : null,
      summary?._tag === 'Failed'
        ? h.text
            .key('failed')
            .prop('accessibilityRole', 'alert')
            .style({
              paddingHorizontal: 16,
              paddingBottom: 12,
              fontSize: 13,
              lineHeight: 18,
              color: palette.error,
            })
            .children(`Could not write a summary: ${summary.why}`)
        : null,
    )
}

const SentSummary = (
  h: H,
  palette: ChatPalette,
  rowId: string,
  { title, words, long, whole, fold }: SentLook,
) =>
  h.view
    .key('summary')
    .prop('testID', 'chat-summary')
    .style({ ...part(palette), paddingTop: 12, paddingBottom: long ? 0 : 12, gap: 6 })
    .children(
      h.view
        .key('head')
        .style({ flexDirection: 'row' })
        .children(summaryTitle(h, palette, title)),
      h.view
        .key('words')
        .style({ overflow: 'hidden', ...(whole ? {} : { maxHeight: summaryFold }) })
        .children(
          h.view
            .key('said')
            .style({ flexShrink: 0 })
            .on('layout', ({ layout }) =>
              !long && layout.height > summaryFold + 1
                ? AppMessage.MeasuredLongMessage({ rowId })
                : undefined,
            )
            .children(words as any),
          long && !whole ? Fade(h, palette.surface) : null,
        ),
      long
        ? WordButton(
            h,
            palette.goBack,
            whole ? 'Show less' : 'Show all',
            AppMessage.PressedChatFold({ key: fold }),
          ).prop('accessibilityState', { expanded: whole })
        : null,
    )

/** The summary that the agent got, with `words` as drawn: three lines of them unless it is shown `whole`. */
type SentLook = {
  readonly title: string
  readonly words: unknown
  readonly long: boolean
  readonly whole: boolean
  readonly fold: string
}

const shares = (item: ChatItem | undefined, aside: boolean): boolean =>
  item !== undefined &&
  (aside ? item.aside === true && item.kind === 'wentBack' : item.aside === true || item.kind === 'wentBack')

const cardPart = (palette: ChatPalette, starts: boolean, ends: boolean) =>
  ({
    marginBottom: ends ? cardGap : -rowOverlap,
    borderLeftWidth: 1,
    borderRightWidth: 1,
    borderBottomWidth: ends ? 1 : 0,
    borderColor: palette.line,
    backgroundColor: palette.surface,
    borderTopLeftRadius: starts ? cardRadius : 0,
    borderTopRightRadius: starts ? cardRadius : 0,
    borderBottomLeftRadius: ends ? cardRadius : 0,
    borderBottomRightRadius: ends ? cardRadius : 0,
  }) as const

/** A go-back is a part of a card. Go-backs with nothing between them, and the turns opened to read, share it. */
export const WentBackRow = (
  h: H,
  palette: ChatPalette,
  row: ChatWentBackRow,
  look: {
    readonly open: boolean
    readonly reads: boolean
    readonly swaps: boolean
    readonly aside: boolean
    readonly above: ChatItem | undefined
    readonly below: ChatItem | undefined
    readonly summary: (Omit<SentLook, 'title'> & { readonly agent: string | undefined }) | undefined
  },
) => {
  const what = messages(row.turns)
  const said = lineOf(row.said ?? '')
  const moved = row.files === undefined || row.files === 0 ? undefined : `and ${files(row.files)}`
  return h.view
    .prop('testID', 'chat-went-back')
    .style({
      ...cardPart(palette, !shares(look.above, look.aside), !shares(look.below, look.aside)),
      borderTopWidth: 1,
      paddingBottom: shares(look.below, look.aside) ? rowOverlap : 0,
    })
    .children(
      h.view
        .key('head')
        .style(rowLook)
        .children(
          Deck(h, palette, row.turns),
          Said(h, palette, `${what} set aside`, said === '' ? undefined : said, moved),
          look.reads
            ? RowButton(
                h,
                'read',
                look.open ? palette.goBack : palette.text,
                `${look.open ? 'Hide' : 'Read'} ${what} set aside`,
                AppMessage.PressedChatFold({ key: row.id }),
              ).prop('accessibilityState', { expanded: look.open })
            : null,
          look.swaps
            ? RowButton(
                h,
                'swap',
                palette.text,
                `Bring back ${moved === undefined ? what : `${what} ${moved}`}`,
                () => AppMessage.PressedBringBack({ goBack: row.entry, requestId: crypto.randomUUID() }),
              )
            : null,
        ),
      look.summary === undefined
        ? null
        : SentSummary(h, palette, row.id, {
            ...look.summary,
            title: `${agentName(look.summary.agent)} got this summary`,
          }),
    )
}

/** A row of the turns opened to read, in the card of their go-back. The rule beside them runs unbroken to the last. */
export const SetAside = (
  h: H,
  palette: ChatPalette,
  ends: { readonly first: boolean; readonly turn: boolean; readonly all: boolean; readonly card: boolean },
  element: unknown,
): any =>
  h.view
    .style({
      ...cardPart(palette, false, ends.card),
      paddingHorizontal: 16,
      paddingTop: ends.first ? 12 : 0,
      paddingBottom: ends.all ? 16 : 0,
    })
    .children(
      h.view
        .prop('testID', 'chat-aside')
        .style({
          borderLeftWidth: 2,
          borderLeftColor: palette.goBackEdge,
          paddingLeft: 12,
          paddingBottom: ends.all ? 0 : rowOverlap + (ends.turn ? 12 : 0),
          opacity: asideStrength,
        })
        .children(element as any),
    )
