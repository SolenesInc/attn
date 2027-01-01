import type * as View from '@effect/ui/View'
import { Image } from '@effect/ui-native/kit'
import type * as Native from '@effect/ui-native/Native'
import type { GardenSeed, SeedStatus } from 'attn-phone-core/garden/seed'
import { homeMentionsApi } from 'attn-phone-core/link'
import {
  shortId,
  wordIndex,
  writtenIds,
  type Mention,
  type MentionedIds,
  type MentionIndex,
  type Target,
} from 'attn-phone-core/mentions'
import { isFailed, type QueueSession } from 'attn-phone-core/queue'
import { SessionMark, logoUriOf, sessionStateLabel } from './chat/Marks'
import { LinkedText, pressReference, type Reference } from './Reference'
import { AppMessage, type Mentioned, type OwnerModel } from './model'
import { seedIcons } from './seedIcons.generated'
import { chatDark, chatLight, type ChatPalette, type H } from './ui'

type Mark =
  | { readonly drawn: 'seed'; readonly status: SeedStatus; readonly color: string; readonly label: string }
  | { readonly drawn: 'dot' | 'ring'; readonly color: string; readonly label: string }
  | {
      readonly drawn: 'session'
      readonly state: QueueSession['state']
      readonly live: boolean
      readonly failed: boolean
      readonly logoUri: string | null
      readonly palette: ChatPalette
      readonly label: string
    }

export type KnownMention = {
  readonly status: 'known'
  /** What a hold on the mention copies, or null for a bot, which has no id to copy. */
  readonly reference: Reference | null
  readonly mark: Mark
  readonly ink: string
  readonly line: string
  readonly textIsRaised: boolean
  readonly press: AppMessage
}

/** The font of the text around a mention. `wordSize` is the size of the mention's own words when it differs. */
export type MentionFont = {
  readonly fontSize: number
  readonly lineHeight?: number
  readonly wordSize?: number
}

export type MentionShown =
  | KnownMention
  | { readonly status: 'absent' }
  /** The home is too old to tell what it knows. `press` opens a seed or a session. */
  | { readonly status: 'unserved'; readonly press: AppMessage | null }

export type ShowMention = (mention: Mention) => MentionShown

export const mentionKey = (pairingId: string, id: string) => `${pairingId}/${id}`

export const mentionedIn = (pairingId: string, ids: MentionedIds): ReadonlyArray<Mentioned> =>
  Object.values(ids).every((some) => some.length === 0) ? [] : [{ pairingId, ...ids }]

const textsRead = 8
const idsOfText = new Map<string, MentionedIds>()

/** Every id and name in a whole text. It keeps the last few texts, which a screen asks for at each change. */
export const idsInText = (text: string): MentionedIds => {
  const ids = idsOfText.get(text) ?? writtenIds(text, false)
  idsOfText.delete(text)
  idsOfText.set(text, ids)
  for (const oldest of idsOfText.keys()) {
    if (idsOfText.size <= textsRead) break
    idsOfText.delete(oldest)
  }
  return ids
}

/** The ids in a text, and the words that the home knows as a seed's slug or a session's short id. */
export const wordsShown = (owner: Pick<OwnerModel, 'words'>, pairingId: string): MentionIndex => {
  const named = (word: string) => owner.words[mentionKey(pairingId, word)]?.id ?? null
  return wordIndex({ seed: named, session: named })
}

const seedLabels: Record<SeedStatus, string> = {
  planted: 'Planted',
  growing: 'Growing',
  parked: 'Parked',
  harvested: 'Harvested',
  withered: 'Withered',
  unknown: 'Seed',
}

const botMentionMark = (
  palette: ChatPalette,
  session: Pick<QueueSession, 'state' | 'failure' | 'pickFailure'>,
  live: boolean,
): Mark => {
  if (!live) return { drawn: 'ring', color: palette.muted, label: 'Offline' }
  if (isFailed(session)) return { drawn: 'dot', color: palette.error, label: 'Failed' }
  const { state } = session
  const shown = state === 'working' || state === 'waiting' || state === 'needs_approval' ? state : 'idle'
  const color = shown === 'needs_approval' ? palette.approvalFill : palette[shown]
  return { drawn: 'dot', color, label: sessionStateLabel(state, true, false) }
}

const gardenStatusIndex = new WeakMap<ReadonlyArray<GardenSeed>, ReadonlyMap<string, SeedStatus>>()

const gardenStatusOf = (
  garden: ReadonlyArray<GardenSeed> | null | undefined,
): ReadonlyMap<string, SeedStatus> | null => {
  if (garden === null || garden === undefined) return null
  const known = gardenStatusIndex.get(garden)
  if (known) return known
  const index = new Map<string, SeedStatus>()
  for (const seed of garden) index.set(seed.id, seed.status)
  gardenStatusIndex.set(garden, index)
  return index
}

type SessionIndex = {
  readonly byId: ReadonlyMap<string, QueueSession>
  readonly byBot: ReadonlyMap<string, QueueSession>
}

const sessionIndexes = new WeakMap<ReadonlyArray<QueueSession>, SessionIndex>()

const sessionsOf = (sessions: ReadonlyArray<QueueSession>): SessionIndex => {
  const known = sessionIndexes.get(sessions)
  if (known) return known
  const byId = new Map<string, QueueSession>()
  const byBot = new Map<string, QueueSession>()
  for (const s of sessions) {
    byId.set(s.id, s)
    if (s.bot !== null && s.bot !== undefined && !byBot.has(s.bot)) byBot.set(s.bot, s)
  }
  const index = { byId, byBot }
  sessionIndexes.set(sessions, index)
  return index
}

export const mentionsShown = (
  owner: Pick<OwnerModel, 'homes' | 'lookedUp' | 'logos' | 'dark' | 'os'>,
  pairingId: string,
): ShowMention => {
  const home = owner.homes.find((candidate) => candidate.pairing.id === pairingId)
  if (home === undefined) return () => ({ status: 'absent' })
  if (home.api > 0 && home.api < homeMentionsApi)
    return ({ kind, id }) => ({
      status: 'unserved',
      press: kind === 'bot' ? null : pressReference({ pairingId, target: { kind, id } }),
    })
  const palette = owner.dark ? chatDark : chatLight
  const known = (mark: Mark, press: AppMessage, target: Target | null): MentionShown => ({
    status: 'known',
    reference: target === null || shortId(target) === null ? null : { pairingId, target },
    mark,
    ink: palette.text,
    line: palette.offline,
    textIsRaised: owner.os === 'ios',
    press,
  })
  const gardenById = gardenStatusOf(home.garden)
  const sessions = sessionsOf(home.sessions)
  const botSessions = sessionsOf(home.forBots)
  const lookedUp = (id: string) => owner.lookedUp[mentionKey(pairingId, id)]
  return ({ kind, id }) => {
    if (kind === 'seed') {
      const found = lookedUp(id)
      const status = gardenById?.get(id) ?? (found?.found === 'seed' ? found.status : null)
      if (status === null) return { status: 'absent' }
      return known(
        { drawn: 'seed', status, color: palette.seeds[status], label: seedLabels[status] },
        AppMessage.PressedSeed({ pairingId, seedId: id }),
        { kind, id },
      )
    }
    const session =
      kind === 'bot' ? sessions.byBot.get(id) : (sessions.byId.get(id) ?? botSessions.byId.get(id))
    if (session !== undefined) {
      const live = home.status === 'online' && !session.offline
      const mark: Mark =
        kind === 'bot' || session.bot !== null
          ? botMentionMark(palette, session, live)
          : {
              drawn: 'session',
              state: session.state,
              live,
              failed: isFailed(session),
              logoUri: logoUriOf(owner.logos, session.agentLogo),
              palette,
              label: sessionStateLabel(session.state, live, isFailed(session)),
            }
      return known(
        mark,
        AppMessage.PressedSession({ pairingId, sessionId: session.id }),
        kind === 'bot' ? null : { kind, id },
      )
    }
    const found = kind === 'session' ? lookedUp(id) : undefined
    return found?.found === 'closed'
      ? known(
          {
            drawn: 'session',
            state: 'idle',
            live: false,
            failed: false,
            logoUri: logoUriOf(owner.logos, found.agentLogo),
            palette,
            label: 'Closed',
          },
          found.workerSeed === null
            ? AppMessage.PressedSession({ pairingId, sessionId: id })
            : AppMessage.PressedSeed({ pairingId, seedId: found.workerSeed }),
          { kind: 'session', id },
        )
      : { status: 'absent' }
  }
}

/** Opens a seed or session that a person named outright, also one that the phone knows nothing of. */
export const pressTarget = (
  owner: Parameters<typeof mentionsShown>[0],
  { pairingId, target }: Reference,
): AppMessage => {
  const shown = mentionsShown(owner, pairingId)(target)
  return shown.status === 'known' ? shown.press : pressReference({ pairingId, target })
}

// Sizes at a 15 pt text, from the look the user chose. `middle` is how far the mark's middle stands above the baseline.
const seedSize = { width: 17, gap: 3, middle: 5.2 }
const sessionSize = { width: 16, gap: 4, middle: 5.2 }
const dotSize = { width: 8, gap: 5, middle: 5.4 }

// The line height of the iOS text font over its size: 19.09 pt at 16 pt.
const iosFontLine = 1.193

const textRaise = ({ fontSize, lineHeight = 0 }: MentionFont) =>
  Math.max(0, (lineHeight - fontSize * iosFontLine) / 2)

export const MarkPicture = (
  h: H,
  mark: Mark,
  side: number,
  place: object = { position: 'absolute', left: 0, top: 0 },
) =>
  mark.drawn === 'seed'
    ? Image(h, { source: { uri: seedIcons[mark.status].uri } }).style({
        ...place,
        width: side,
        height: side,
        tintColor: mark.color,
      })
    : mark.drawn === 'session'
      ? h.view.style({ ...place, width: side, height: side }).children(
          SessionMark(h, mark.palette, {
            state: mark.state,
            live: mark.live,
            failed: mark.failed,
            logoUri: mark.logoUri,
            size: side,
            ground: mark.palette.surface,
            accessible: false,
          }),
        )
      : h.view.style({
          ...place,
          width: side,
          height: side,
          borderRadius: side / 2,
          ...(mark.drawn === 'dot'
            ? { backgroundColor: mark.color }
            : { borderWidth: (1.5 * side) / dotSize.width, borderColor: mark.color }),
        })

const MarkView = (h: H, mark: Mark, fontSize: number, raise: number) => {
  const scale = fontSize / 15
  const { width, gap, middle } =
    mark.drawn === 'seed' ? seedSize : mark.drawn === 'session' ? sessionSize : dotSize
  const side = width * scale
  return h.view
    .key('mark')
    .prop('accessibilityLabel', mark.label)
    .style({ width: side + gap * scale, height: middle * scale + side / 2 + raise })
    .children(MarkPicture(h, mark, side))
}

const zeroWidthSpace = String.fromCharCode(0x200b)

const wordJoiner = String.fromCharCode(0x2060)

export const MentionWords = (
  h: H,
  {
    mark,
    ink,
    line,
    textIsRaised,
    press,
    reference,
  }: Omit<KnownMention, 'mark'> & { readonly mark: Mark | null },
  font: MentionFont,
  label: string,
  words: ReadonlyArray<View.Content<AppMessage, any> | string>,
): Native.TextElement<AppMessage, any, Native.TextEvents> =>
  LinkedText(h, label, press, reference).children(
    ...(mark === null
      ? []
      : [
          zeroWidthSpace,
          MarkView(h, mark, font.wordSize ?? font.fontSize, textIsRaised ? textRaise(font) : 0),
          wordJoiner,
        ]),
    h.text
      .key('words')
      .style({ color: ink, textDecorationLine: 'underline', textDecorationColor: line })
      .children(...words),
  )
