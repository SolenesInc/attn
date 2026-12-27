import { AccessibilityInfo, Animation, Pressable } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Subscription from '@effect/ui/Subscription'
import * as UiSchema from '@effect/ui/UiSchema'
import type { ChatItem } from 'attn-phone-core/chat/items'
import type { Leaving } from 'attn-phone-core/chat/goBack'
import type { ChatWentBackRow } from 'attn-phone-core/chat/rows.generated'
import { counted } from 'attn-phone-core/chat/words'
import { Schema, Stream } from 'effect'
import { AppMessage, type OpenSession } from '../model'
import type { ChatPalette, H } from '../ui'
import { Icon, type ChatIcon } from './Marks'

// The sizes of the card in look.html on s-t0xqm1.
const deck = { width: 34, height: 24 }
const deckCard = { width: 25, height: 16 }
const cardRadius = 14
const cardGap = 20
const target = 44
const rowHeight = 52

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

const Said = (h: H, palette: ChatPalette, count: string, words: string | undefined) =>
  h.view
    .key('said')
    .style({ flex: 1, flexDirection: 'row', minWidth: 0 })
    .children(
      h.text
        .key('count')
        .style({ flexShrink: 0, fontSize: 15, lineHeight: 21, fontWeight: '500', color: palette.text })
        .children(count),
      words === undefined
        ? null
        : h.text
            .key('words')
            .prop('numberOfLines', 1)
            .style({ flexShrink: 1, fontSize: 15, lineHeight: 21, color: palette.muted })
            .children(` · ${words}`),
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

export const LeavingCard = (h: H, palette: ChatPalette, open: OpenSession, leaving: Leaving) => {
  const { said, turns, sent, point } = leaving
  const count = `${messages(turns)} will leave${point.bringsBack ? '' : ' for good'}`
  return h.view
    .prop('testID', 'chat-leaving')
    .style({
      ...rowLook,
      marginBottom: cardGap,
      borderWidth: 1,
      borderRadius: cardRadius,
      borderColor: palette.goBackEdge,
      backgroundColor: palette.surface,
    })
    .children(
      FoldingDeck(h, { key: 'deck', props: { turns, color: palette.goBackEdge, fill: palette.sunken } }),
      sent
        ? Said(h, palette, count, said)
            .prop('accessible', true)
            .prop('accessibilityRole', 'progressbar')
            .prop('accessibilityLabel', `Going back, ${count}`)
        : Said(h, palette, count, said),
      sent ? null : RowButton(h, 'close', palette.text, 'Cancel', AppMessage.PressedCancelGoBack(open)),
    )
}

/** A go-back is a row of a card, and go-backs with nothing between them share one. */
export const WentBackRow = (
  h: H,
  palette: ChatPalette,
  row: ChatWentBackRow,
  look: {
    readonly open: boolean
    readonly reads: boolean
    readonly swaps: boolean
    readonly above: ChatItem | undefined
    readonly below: ChatItem | undefined
  },
) => {
  const starts = look.above?.kind !== 'wentBack'
  const ends = look.below?.kind !== 'wentBack'
  const what = messages(row.turns)
  return h.view
    .prop('testID', 'chat-went-back')
    .style({
      ...rowLook,
      marginBottom: ends ? cardGap : 0,
      borderWidth: 1,
      borderTopWidth: starts ? 1 : 0,
      borderColor: palette.line,
      backgroundColor: palette.surface,
      borderTopLeftRadius: starts ? cardRadius : 0,
      borderTopRightRadius: starts ? cardRadius : 0,
      borderBottomLeftRadius: ends ? cardRadius : 0,
      borderBottomRightRadius: ends ? cardRadius : 0,
    })
    .children(
      Deck(h, palette, row.turns),
      Said(h, palette, `${what} set aside`, undefined),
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
        ? RowButton(h, 'swap', palette.text, `Bring back ${what}`, () =>
            AppMessage.PressedBringBack({ goBack: row.entry, requestId: crypto.randomUUID() }),
          )
        : null,
    )
}

/** The rule beside what was set aside runs unbroken to the last row of it. */
export const SetAside = (
  h: H,
  palette: ChatPalette,
  ends: { readonly turn: boolean; readonly all: boolean },
  element: unknown,
): any =>
  h.view
    .prop('testID', 'chat-aside')
    .style({
      borderLeftWidth: 2,
      borderLeftColor: palette.goBackEdge,
      paddingLeft: 12,
      paddingBottom: ends.turn && !ends.all ? 12 : 0,
      marginBottom: ends.all ? cardGap : 0,
      opacity: asideStrength,
    })
    .children(element as any)
