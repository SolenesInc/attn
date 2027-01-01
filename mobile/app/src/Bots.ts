import { Css, Pressable } from '@effect/ui-native/kit'
import { isFailed, type BotRow, type QueueSession } from 'attn-phone-core/queue'
import { BotStateMark, Icon, chatWhere, turning } from './chat/Marks'
import { AppMessage, type OwnerModel } from './model'
import { SessionTitle, type Reference } from './Reference'
import { opensBeside, type ListPlace } from './routes'
import { Main, Row, chatDark, chatLight, waitedFor, type ChatPalette, type H, type Line } from './ui'

const grounds = ['#72a7f0', '#e6a95e', '#7ac48a', '#c485e6', '#e68585', '#6ec6c6'] as const
const ink = '#0e0e10'

/** The colour that `monogram.rs` gives the name on the desktop. */
export const groundOf = (name: string): string => {
  let hash = 0
  for (const byte of new TextEncoder().encode(
    name.trim().replace(/[A-Z]/g, (letter) => letter.toLowerCase()),
  ))
    hash = (hash * 31 + byte) % 1_000_003
  return grounds[hash % grounds.length]!
}

type Hop = { readonly dot: number; readonly gap: number; readonly hop: number }

const stillDot = 0.8

export const HoppingDots = (h: H, { dot, gap, hop }: Hop, color: string) =>
  turning
    .prop('hops', hop)
    .prop('testID', 'busy-dots')
    .style({ flexDirection: 'row', alignItems: 'center', gap })
    .children(
      ...[0, 1, 2].map((at) =>
        h.view.key(String(at)).style({
          width: dot,
          height: dot,
          borderRadius: dot / 2,
          backgroundColor: color,
          opacity: stillDot,
        }),
      ),
    )

const stillGlow = 0.55
const glowBlur = 0.34
const glowSpread = 0.09

const Glow = (h: H, palette: ChatPalette, size: number, radius: number, color: string) => {
  const reach = Math.ceil(size * (glowBlur + glowSpread))
  return turning
    .key('glow')
    .prop('breathes', palette.glow)
    .prop('testID', 'running-glow')
    .style({
      position: 'absolute',
      left: -reach,
      top: -reach,
      width: size + 2 * reach,
      height: size + 2 * reach,
      padding: reach + 1,
      opacity: stillGlow,
    })
    .children(
      h.view.style({
        flex: 1,
        borderRadius: radius,
        boxShadow: [
          {
            offsetX: 0,
            offsetY: 0,
            blurRadius: size * glowBlur,
            spreadDistance: size * glowSpread,
            color: Css.color(color),
          },
        ],
      }),
    )
}

const pictureLooks = {
  row: {
    size: 44,
    radius: 12,
    letter: 19,
    pill: { height: 18, padding: 6, hop: { dot: 4.5, gap: 3, hop: 2.8 } },
  },
  header: {
    size: 36,
    radius: 10,
    letter: 17,
    pill: { height: 16, padding: 5, hop: { dot: 4, gap: 2.5, hop: 2.5 } },
  },
} as const

const pillRing = 2.5
const pillRight = 9
const pillBelow = 7

const isBusy = (session: QueueSession) => session.state === 'working'

export const BotPicture = (
  h: H,
  palette: ChatPalette,
  look: keyof typeof pictureLooks,
  session: QueueSession,
  live: boolean,
  on: string,
) => {
  const { size, radius, letter, pill } = pictureLooks[look]
  const name = session.title.trim()
  const color = groundOf(name)
  return h.view.style({ width: size, height: size, flexShrink: 0 }).children(
    live && session.running > 0 ? Glow(h, palette, size, radius, color) : null,
    h.view
      .key('face')
      .prop('accessibilityElementsHidden', true)
      .prop('importantForAccessibility', 'no-hide-descendants')
      .style({
        width: size,
        height: size,
        borderRadius: radius,
        alignItems: 'center',
        justifyContent: 'center',
        backgroundColor: color,
        opacity: live ? 1 : 0.5,
      })
      .children(
        h.text
          .prop('allowFontScaling', false)
          .style({ fontSize: letter, fontWeight: '600', color: ink })
          .children((Array.from(name)[0] ?? '+').toUpperCase()),
      ),
    live && isBusy(session)
      ? h.view
          .key('busy')
          .style({
            position: 'absolute',
            right: -(pillRight + pillRing),
            bottom: -(pillBelow + pillRing),
            padding: pillRing,
            borderRadius: pill.height / 2 + pillRing,
            backgroundColor: on,
          })
          .children(
            h.view
              .style({
                height: pill.height,
                paddingHorizontal: pill.padding,
                borderRadius: pill.height / 2,
                justifyContent: 'center',
                backgroundColor: palette.busy,
              })
              .children(HoppingDots(h, pill.hop, '#ffffff')),
          )
      : null,
  )
}

const Sign = (h: H, said: string, ground: string, color: string, testID: string) =>
  h.view
    .prop('testID', testID)
    .style({
      minWidth: 20,
      height: 20,
      paddingHorizontal: 5,
      borderRadius: 10,
      alignItems: 'center',
      justifyContent: 'center',
      backgroundColor: ground,
    })
    .children(
      h.text
        .prop('allowFontScaling', false)
        .style({ fontSize: 12.5, lineHeight: 16, fontWeight: '600', color })
        .children(said),
    )

export const QuestionSign = (h: H, palette: ChatPalette) =>
  Sign(h, '?', palette.waiting, palette.onWaiting, 'bot-question')

export const RingedQuestionSign = (h: H, palette: ChatPalette) =>
  h.view
    .style({
      padding: 3,
      borderWidth: 1,
      borderRadius: 14,
      borderColor: palette.waiting,
      backgroundColor: `${palette.waiting}2e`,
    })
    .children(QuestionSign(h, palette))

const otherStates: Partial<Record<QueueSession['state'], string>> = {
  waiting: 'waiting',
  needs_approval: 'needs approval',
  scheduled: 'scheduled',
  launching: 'launching',
  recoverable: 'recoverable',
  unknown: 'unknown',
}

type Spoken = Pick<BotRow, 'session' | 'live' | 'question'>

const waitsWords = ({ question, session }: Spoken) =>
  question !== null
    ? 'a question for you'
    : session.unread === 1
      ? '1 unread message'
      : session.unread > 1
        ? `${session.unread} unread messages`
        : undefined

/** What a screen reader says after the bot's name. */
export const botWords = (row: Spoken): string => {
  if (!row.live) return 'offline'
  const { session } = row
  const goesOn = isBusy(session) ? 'busy' : session.running > 0 ? 'working in the background' : undefined
  const stateWord = isFailed(session) ? 'failed' : otherStates[session.state]
  const said = [goesOn, stateWord, waitsWords(row)].filter((words) => words !== undefined)
  return said.length === 0 ? 'idle' : said.join(', ')
}

const underName = ({ session, told, pairing }: BotRow, homes: number) =>
  session.launch !== null
    ? undefined
    : told
      ? (session.lastLine ?? session.description ?? '')
      : chatWhere(pairing, session, homes)

export const BotEntry = (
  h: H,
  owner: OwnerModel,
  row: BotRow,
  place: ListPlace,
  launch: ReturnType<typeof Line> | null,
) => {
  const { session } = row
  const palette = owner.dark ? chatDark : chatLight
  const press = AppMessage.PressedSession({ pairingId: row.pairing.id, sessionId: session.id })
  const isOpen = opensBeside(press, place)
  const calls = row.live && (row.question !== null || session.unread > 0)
  const failed = isFailed(session)
  const state =
    !row.live || (row.question === null && (failed || otherStates[session.state] !== undefined))
      ? BotStateMark(h, palette, row.key, session.state, row.live, failed)
      : null
  const line = underName(row, owner.homes.length)
  const unnamed: Reference | null = session.title
    ? null
    : { pairingId: row.pairing.id, target: { kind: 'session', id: session.id } }
  return Row(h, palette, row.key, press, 'bot-entry', isOpen, unnamed)
    .prop('accessibilityLabel', `Open ${session.title}`)
    .prop('accessibilityValue', { text: botWords(row) })
    .style({ gap: 15, minHeight: 70 })
    .children(
      BotPicture(h, palette, 'row', session, row.live, isOpen ? palette.line : palette.surface),
      Main(h).children(
        h.text
          .prop('numberOfLines', 1)
          .style({
            fontSize: 16,
            lineHeight: 21,
            fontWeight: calls ? '600' : '400',
            color: row.live ? palette.text : palette.offline,
          })
          .children(session.title || session.id),
        line === undefined
          ? launch
          : h.text
              .prop('numberOfLines', 1)
              .style({ fontSize: 14, lineHeight: 19, color: calls ? palette.text : palette.muted })
              .children(line),
      ),
      h.view
        .style({ alignItems: 'flex-end', justifyContent: 'space-between', gap: 4, minHeight: 42 })
        .children(
          h.text
            .style({ fontSize: 13, lineHeight: 18, color: palette.muted })
            .children(
              session.lastLine !== null && session.lastLineAt !== null
                ? waitedFor(session.lastLineAt, owner.now)
                : '',
            ),
          h.view
            .style({ flexDirection: 'row', alignItems: 'center', gap: 6, minHeight: 20 })
            .children(
              state,
              !calls
                ? null
                : row.question !== null
                  ? QuestionSign(h, palette)
                  : Sign(h, String(session.unread), palette.unread, '#ffffff', 'bot-unread'),
            ),
        ),
    )
}

export const HeaderButton = (
  h: H,
  label: string,
  onPress: AppMessage,
  inside: ReturnType<typeof Icon> | ReturnType<typeof QuestionSign>,
) =>
  Pressable(h, { onPress, props: { pressedStyle: { opacity: 0.6 } } })
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .style({ width: 44, height: 44, alignItems: 'center', justifyContent: 'center' })
    .children(inside)

/** The top of a bot's chat and of its details. */
export const BotTop = (
  h: H,
  palette: ChatPalette,
  { session, live, question, under }: Spoken & { readonly under: string | null },
  buttons: ReadonlyArray<ReturnType<typeof HeaderButton> | null>,
) =>
  h.view
    .prop('testID', 'chat-header')
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      minHeight: 62,
      paddingHorizontal: 4,
      borderBottomWidth: 1,
      borderBottomColor: palette.line,
    })
    .children(
      HeaderButton(h, 'Back', AppMessage.PressedBack(), Icon(h, 'back', 24, palette.accent)),
      h.view
        .prop('testID', 'bot-name')
        .prop('accessible', true)
        .prop('accessibilityRole', 'header')
        .prop('accessibilityLabel', session.title || session.id)
        .prop('accessibilityValue', { text: botWords({ session, live, question }) })
        .style({ flex: 1, minWidth: 0, flexDirection: 'row', alignItems: 'center', gap: 14 })
        .children(
          BotPicture(h, palette, 'header', session, live, palette.page),
          h.view.style({ flex: 1, minWidth: 0 }).children(
            SessionTitle(
              h,
              session,
              h.text
                .prop('numberOfLines', 1)
                .style({ fontSize: 17, lineHeight: 21, fontWeight: '600', color: palette.text })
                .children(session.title || session.id),
            ),
            under === null
              ? null
              : h.text
                  .prop('numberOfLines', 1)
                  .style({ fontSize: 12, lineHeight: 16, color: palette.muted })
                  .children(under),
          ),
        ),
      ...buttons,
    )
