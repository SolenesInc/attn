import { Animation, Pressable } from '@effect/ui-native/kit'
import { deckCards, type Leaving } from 'attn-phone-core/chat/goBack'
import type { ChatWentBackRow } from 'attn-phone-core/chat/rows.generated'
import { counted } from 'attn-phone-core/chat/words'
import { AppMessage, type OpenSession } from '../model'
import type { ChatPalette, H } from '../ui'
import { Icon } from './Marks'

// The sizes of the desktop's decks, in blocks/turn_deck.rs.
const deckWidth = 430
const deckCard = 50
const deckStep = 7
const miniDeck = { width: 48, height: 32 }
const miniCard = { width: 30, height: 19 }
const miniStep = 4
const asideStrength = 0.55

const target = 44
const deckGap = 14

const pressedStyle = { opacity: 0.6 }

// The desktop's FOLD, a spring of 0.42 s with a bounce of 0.12, as stiffness and damping for a mass of 1.
const fold = Animation.spring({ stiffness: 224, damping: 26.3, mass: 1 })
const spreadBetween = 34

const deckHeight = (cards: number) => deckCard + (cards - 1) * deckStep

export const leavingHeight = ({ said }: Leaving) => deckGap + deckHeight(said.length) + target

export const wentBackHeight = 52

const Count = (h: H, palette: ChatPalette, turns: number) =>
  h.view
    .style({
      minWidth: 20,
      height: 20,
      borderRadius: 10,
      paddingHorizontal: 6,
      alignItems: 'center',
      justifyContent: 'center',
      backgroundColor: palette.goBack,
    })
    .children(
      h.text
        .style({
          fontSize: 12,
          lineHeight: 16,
          fontWeight: '600',
          color: palette.onGoBack,
          fontVariant: ['tabular-nums'],
        })
        .children(String(turns)),
    )

export const GoBackButton = (h: H, palette: ChatPalette, rowId: string, bringsBack: boolean) =>
  Pressable(h, { onPress: AppMessage.PressedGoBack({ rowId }), props: { pressedStyle } })
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', bringsBack ? 'Go back to here' : 'Go back to here. This is final')
    .style({ width: target, height: target, alignItems: 'center', justifyContent: 'center' })
    .children(Icon(h, 'goBack', 17, palette.muted))

export const LeavingDeck = (h: H, palette: ChatPalette, open: OpenSession, leaving: Leaving) => {
  const { said, turns, sent } = leaving
  const cards = said.map((words, depth) =>
    Animation.style(
      h.view
        .key(`card/${depth}`)
        .prop('testID', 'chat-deck-card')
        .style({
          position: 'absolute',
          top: depth * deckStep,
          left: depth * deckStep,
          right: depth * deckStep,
          height: deckCard,
          flexDirection: 'row',
          alignItems: 'center',
          gap: 8,
          paddingHorizontal: 14,
          borderRadius: 14,
          borderWidth: 1,
          borderColor: palette.goBackEdge,
          backgroundColor: palette.surface,
        }),
      { opacity: 1, transform: [{ translateY: 0 }] },
      fold,
      { opacity: 0, transform: [{ translateY: (depth + 1) * spreadBetween }] },
    ).children(
      h.text
        .prop('numberOfLines', 1)
        .style({ flex: 1, fontSize: 15, lineHeight: 21, color: palette.muted })
        .children(words),
      depth === 0 ? Count(h, palette, turns) : null,
    ),
  )
  const look = { width: '100%', maxWidth: deckWidth, height: deckHeight(said.length) } as const
  const what = counted(turns, 'turn', 'turns')
  return h.view
    .prop('testID', 'chat-leaving')
    .style({ alignItems: 'center', paddingTop: deckGap })
    .children(
      sent
        ? h.view
            .key('deck')
            .prop('accessible', true)
            .prop('accessibilityRole', 'progressbar')
            .prop('accessibilityLabel', `Going back, ${what}`)
            .prop('accessibilityLiveRegion', 'polite')
            .style(look)
            .children(...[...cards].reverse())
        : Pressable(h, { onPress: AppMessage.PressedCancelGoBack(open), props: { pressedStyle } })
            .key('deck')
            .prop('accessibilityRole', 'button')
            .prop('accessibilityLabel', `Unfold and cancel, ${what}`)
            .style(look)
            .children(...[...cards].reverse()),
      sent
        ? h.view.key('cancel').style({ height: target })
        : Pressable(h, { onPress: AppMessage.PressedCancelGoBack(open), props: { pressedStyle } })
            .key('cancel')
            .prop('accessibilityRole', 'button')
            .prop('accessibilityLabel', 'Cancel going back')
            .style({ width: target, height: target, alignItems: 'center', justifyContent: 'center' })
            .children(Icon(h, 'close', 18, palette.muted)),
    )
}

export const WentBackLine = (
  h: H,
  palette: ChatPalette,
  row: ChatWentBackRow,
  look: { readonly open: boolean; readonly swaps: boolean },
) => {
  const rule = (key: string) =>
    h.view.key(key).style({ flex: 1, minWidth: 16, height: 1, backgroundColor: palette.line })
  const cards = Math.min(row.turns, deckCards)
  return h.view
    .prop('testID', 'chat-went-back')
    .style({ flexDirection: 'row', alignItems: 'center', gap: 8, height: wentBackHeight })
    .children(
      rule('before'),
      Pressable(h, { onPress: AppMessage.PressedChatFold({ key: row.id }), props: { pressedStyle } })
        .key('deck')
        .prop('accessibilityRole', 'button')
        .prop(
          'accessibilityLabel',
          `${look.open ? 'Hide' : 'Show'} what was set aside, ${counted(row.turns, 'turn', 'turns')}`,
        )
        .prop('accessibilityState', { expanded: look.open })
        .style({ minWidth: target, height: target, alignItems: 'center', justifyContent: 'center' })
        .children(
          look.open
            ? Icon(h, 'close', 18, palette.muted)
            : h.view.style(miniDeck).children(
                ...Array.from({ length: cards }, (_, depth) =>
                  h.view.key(String(depth)).style({
                    position: 'absolute',
                    left: depth * miniStep,
                    top: depth * miniStep,
                    ...miniCard,
                    borderRadius: 5,
                    borderWidth: 1,
                    borderColor: palette.goBackEdge,
                    backgroundColor: palette.surface,
                  }),
                ).reverse(),
                h.view
                  .key('count')
                  .style({ position: 'absolute', right: 0, bottom: 0 })
                  .children(Count(h, palette, row.turns)),
              ),
        ),
      look.swaps
        ? Pressable(h, {
            onPress: () => AppMessage.PressedBringBack({ goBack: row.entry, requestId: crypto.randomUUID() }),
            props: { pressedStyle },
          })
            .key('swap')
            .prop('accessible', true)
            .prop('accessibilityRole', 'button')
            .prop('accessibilityLabel', 'Bring back')
            .style({ width: target, height: target, alignItems: 'center', justifyContent: 'center' })
            .children(Icon(h, 'swap', 18, palette.text))
        : null,
      rule('after'),
    )
}

export const SetAside = (h: H, palette: ChatPalette, endsTurn: boolean, element: unknown): any =>
  h.view
    .prop('testID', 'chat-aside')
    .style({
      borderLeftWidth: 2,
      borderLeftColor: palette.goBackEdge,
      paddingLeft: 12,
      marginBottom: endsTurn ? 12 : 0,
      opacity: asideStrength,
    })
    .children(element as any)
