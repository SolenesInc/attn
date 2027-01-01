import { Pressable } from '@effect/ui-native/kit'
import type * as Native from '@effect/ui-native/Native'
import { shortId, type Target } from 'attn-phone-core/mentions'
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

const anchorOf = ({ x, y }: Native.PressPayload): Anchor => ({ x, top: y - halfLine, bottom: y + halfLine })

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

/** Lets a screen reader copy the id of an element that a tap opens. */
export const copyAction = <B extends Native.ViewElement<AppMessage, any, any, any>>(
  element: B,
  target: Target,
): B => {
  const copied = shortId(target)
  return copied === null
    ? element
    : (element
        .prop('accessibilityActions', [{ name: 'copy', label: `Copy ${copied}` }])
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
