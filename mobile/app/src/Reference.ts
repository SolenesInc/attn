import { Pressable } from '@effect/ui-native/kit'
import type * as Native from '@effect/ui-native/Native'
import { isHexRef, namingWords, shortId, wordKind, type Target } from 'attn-phone-core/mentions'
import { AppMessage, type Anchor } from './model'
import type { H } from './ui'

/** A seed or session on a home. A person can copy its short id, and open it. */
export type Reference = { readonly pairingId: string; readonly target: Target }

export const pressReference = ({ pairingId, target: { kind, id } }: Reference): AppMessage =>
  kind === 'seed'
    ? AppMessage.PressedSeed({ pairingId, seedId: id })
    : AppMessage.PressedSession({ pairingId, sessionId: id })

// Half of the line of text that a finger covers, in points.
const halfLine = 11

export const anchorOf = ({ x, y }: Native.PressPayload): Anchor => ({
  x,
  top: y - halfLine,
  bottom: y + halfLine,
})

const held = (reference: Reference) => (press: Native.PressPayload) =>
  AppMessage.HeldReference({ ...reference, at: anchorOf(press) })

/** Words of a text that open `press`. Holding them offers the id of `reference`. */
export const LinkedText = (h: H, label: string, press: AppMessage, reference: Reference | null) =>
  Pressable<AppMessage, Words>(h, {
    element: h.text,
    onPress: press,
    onLongPress: holdOf(reference),
  })
    .prop('accessibilityRole', 'link')
    .prop('accessibilityLabel', label)

type Words = Native.TextElement<AppMessage, never, Native.TextEvents>

/** What a hold on an element that opens `reference` does. A screen reader has `copyAction` for it. */
export const holdOf = (reference: Reference | null) =>
  reference === null || shortId(reference.target) === null ? undefined : held(reference)

export const copyActions = (target: Target) => {
  const copied = shortId(target)
  return copied === null ? [] : [{ name: 'copy', label: `Copy ${copied}` }]
}

/** Lets a screen reader copy the id of an element that a tap opens. */
export const copyAction = <B extends Native.ViewElement<AppMessage, any, any, any>>(
  element: B,
  target: Target,
): B => {
  const actions = copyActions(target)
  return actions.length === 0
    ? element
    : (element
        .prop('accessibilityActions', actions)
        .on('accessibilityAction', () => AppMessage.PressedCopyReference({ target, at: null })) as B)
}

/** Words that stand for a seed or session and open nothing. A tap copies its short id. */
export const PlainId = (h: H, target: Target, words: Words): Words => {
  const copied = shortId(target)
  return copied === null
    ? words
    : Pressable<AppMessage, Words>(h, {
        element: words,
        onPress: (press) => AppMessage.PressedCopyReference({ target, at: anchorOf(press) }),
        props: { hitSlop: { top: 12, bottom: 12, left: 0, right: 0 } },
      })
        .prop('testID', 'copy-id')
        .prop('accessible', true)
        .prop('accessibilityRole', 'button')
        .prop('accessibilityLabel', `Copy ${copied}`)
}

/** The title of an open session, which copies its id when the id is all that names it. */
export const SessionTitle = (
  h: H,
  session: { readonly id: string; readonly title: string; readonly crewMemberName?: string | null },
  title: Words,
): Words =>
  (session.crewMemberName ?? session.title) ? title : PlainId(h, { kind: 'session', id: session.id }, title)

/** What a touch on words that may name a seed or a session sends. The words that win first come first. */
export type Touched<Msg> = (touch: {
  readonly words: ReadonlyArray<string>
  readonly held: boolean
  readonly at: Anchor | null
}) => Msg

/** How the words of a text lift what holds them, in the place of offering an id. */
type Lifts<Msg> = { readonly onLongPress: Msg; readonly onPressOut: Msg }

type TextOf<Msg> = Native.TextElement<Msg, never, Native.TextEvents>

// Eight hex digits may be any commit, and a slug any words joined by hyphens.
const spokenId = (word: string) => {
  const kind = wordKind(word)
  if (kind === 'session') return shortId({ kind, id: word })
  return kind === 'slug' || isHexRef(word) ? null : word
}

const idsIn = (text: string) =>
  namingWords(text).flatMap((piece) => (typeof piece === 'string' ? [] : [piece]))

/** A text that a tap does nothing to, where a tap on an id copies it and a hold offers that. */
export const textWithIds = <Msg>(
  h: Native.H<Msg>,
  element: TextOf<Msg>,
  text: string,
  touched: Touched<Msg>,
  lifts: Lifts<Msg> | null = null,
): TextOf<Msg> =>
  element.children(
    ...namingWords(text).map((piece, index) => {
      if (typeof piece === 'string') return piece
      const { words } = piece
      const id = spokenId(piece.text)
      const pressed = Pressable<Msg, TextOf<Msg>>(h, {
        element: h.text,
        onPress: (press) => touched({ words, held: false, at: anchorOf(press) }),
        ...(lifts ?? {
          onLongPress: (press: Native.PressPayload) => touched({ words, held: true, at: anchorOf(press) }),
        }),
      }).key(String(index))
      const named =
        id === null
          ? pressed
          : pressed.prop('accessibilityRole', 'link').prop('accessibilityLabel', `Copy ${id}`)
      return named.children(piece.text)
    }),
  )

/** What a hold does on a control that says `text`: it offers the one id that the control says. */
export const holdIdIn = <Msg>(text: string, touched: Touched<Msg>) => {
  const named = idsIn(text)
  const ids = named.filter(({ text: word }) => wordKind(word) !== 'slug')
  const [only, ...others] = ids.length > 0 ? ids : named
  return only === undefined || others.length > 0
    ? undefined
    : (press: Native.PressPayload) => touched({ words: only.words, held: true, at: anchorOf(press) })
}

/** Lets a screen reader copy each id that an element says and does not itself copy. */
export const copiesIdsIn = <Msg, B extends Native.ViewElement<Msg, any, any, any>>(
  element: B,
  text: string,
  touched: Touched<Msg>,
): B => {
  const named = idsIn(text).filter(({ text: word }) => spokenId(word) !== null)
  return named.length === 0
    ? element
    : (element
        .prop(
          'accessibilityActions',
          named.map(({ text: word }) => ({ name: word, label: `Copy ${spokenId(word)}` })),
        )
        .on('accessibilityAction', ({ actionName }: Native.AccessibilityActionPayload) =>
          touched({
            words: named.find(({ text: word }) => word === actionName)?.words ?? [],
            held: false,
            at: null,
          }),
        ) as B)
}
