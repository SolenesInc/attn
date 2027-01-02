import { Pressable } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import {
  firstOpenAsk,
  isFinished,
  leavingAgent,
  placeAfter,
  trackOf,
  type Leaving,
  type Stop,
  type StopMark,
} from 'attn-phone-core/agentQueue'
import { plainInline } from 'attn-phone-core/asks/markdown'
import { isFailed, type Home, type QueueSession } from 'attn-phone-core/queue'
import { Schema } from 'effect'
import { HeaderButton } from './Bots'
import { composerKey } from './chatDrafts'
import { Icon, SessionMark, Spinner, logoUriOf } from './chat/Marks'
import { AppMessage, LeavingPlace, OpenSession, OwnerModel } from './model'
import { Owner, shownAt } from './Owner'
import { SessionTitle } from './Reference'
import { AppRoute, navigationOf, replacedBy, showRoot, stopRoute } from './routes'
import { Alert, Title, chatDark, chatLight, type ChatPalette, type H, type Palette } from './ui'

const answerFirst = 'Answer open questions before settling'

/** The way on from a page whose ask or turn is done: within its agent, or away from it for the app to finish. */
export const goOn = (owner: OwnerModel, leaving: Leaving | null, next: Stop | null) =>
  next !== null && !isFinished(leaving, next)
    ? { go: showRoot(AppRoute.Queue(), shownAt(owner, next)) }
    : { finished: AppMessage.FinishedPlace({ next: owner.afterSettling === 'queue' ? null : next }) }

export const colorOf = (palette: ChatPalette, mark: StopMark) =>
  mark === 'question' ? palette.working : mark === 'notice' ? palette.way : palette.added

export const Shape = (h: H, mark: StopMark, size: number) =>
  h.view.style({
    width: size,
    height: size,
    ...(mark === 'notice'
      ? { borderRadius: 1.5, transform: [{ rotate: '45deg' }] }
      : { borderRadius: size / 2 }),
  })

export const Dot = (h: H, color: string, mark: StopMark = 'question') =>
  Shape(h, mark, mark === 'notice' ? 6 : 7).style({ backgroundColor: color })

const stopSide = 32

const TrackStop = (
  h: H,
  palette: ChatPalette,
  stop: Stop,
  label: string,
  isHere: boolean,
  sign: ReturnType<typeof Icon> | ReturnType<typeof Dot>,
) =>
  Pressable(h, {
    onPress: AppMessage.PressedTrackStop(stop),
    props: {
      disabled: isHere,
      hitSlop: { top: 6, bottom: 6, left: 4, right: 4 },
      pressedStyle: { opacity: 0.6 },
    },
  })
    .key(stop.askId ?? 'agent')
    .prop('testID', 'track-stop')
    .prop('accessible', true)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .prop('accessibilityState', { selected: isHere })
    .style({
      width: stopSide,
      height: stopSide,
      borderRadius: stopSide / 2,
      alignItems: 'center',
      justifyContent: 'center',
      backgroundColor: isHere ? palette.line : 'transparent',
    })
    .children(sign)

/** The way through what an agent has for the user. `askId` is the ask on the page, and null on the agent's own page. */
export const Track = (
  h: H,
  palette: ChatPalette,
  home: Home,
  session: QueueSession,
  askId: string | null,
) => {
  const track = trackOf(home, session)
  if (track === null) return null
  const at = { pairingId: home.pairing.id, sessionId: session.id }
  const { kind, approval } = track.agent
  const name = kind === 'chat' ? 'Chat' : 'Terminal'
  return h.scroll
    .prop('testID', 'track')
    .prop('horizontal', true)
    .prop('showsHorizontalScrollIndicator', false)
    .prop('keyboardShouldPersistTaps', 'handled')
    .style({ flexGrow: 0, flexShrink: 1 })
    .children(
      h.view.style({ flexDirection: 'row', alignItems: 'center', paddingHorizontal: 2 }).children(
        ...track.asks.flatMap(({ ask, mark }) => {
          const color = colorOf(palette, mark)
          const isHere = ask.id === askId
          const sign =
            mark === 'closed'
              ? Icon(h, 'check', 15, color)
              : Shape(h, mark, mark === 'notice' ? 9 : 10).style(
                  isHere ? { backgroundColor: color } : { borderWidth: 1.5, borderColor: color },
                )
          return [
            TrackStop(h, palette, { ...at, askId: ask.id }, plainInline(ask.subject), isHere, sign),
            h.view
              .key(`${ask.id}/line`)
              .style({ width: 10, height: 1, backgroundColor: mark === 'closed' ? color : palette.branch }),
          ]
        }),
        TrackStop(
          h,
          palette,
          { ...at, askId: null },
          approval ? `${name}, approval waiting` : name,
          askId === null,
          h.view.children(
            Icon(h, kind === 'chat' ? 'chat' : 'execute', 17, askId === null ? palette.text : palette.muted),
            approval
              ? h.view
                  .style({ position: 'absolute', top: -3, right: -4 })
                  .children(Dot(h, palette.approvalFill))
              : null,
          ),
        ),
      ),
    )
}

const statusOf = (owner: OwnerModel, open: OpenSession) => owner.settling[composerKey(open)]?.status

const sessionIn = (owner: OwnerModel, { pairingId, sessionId }: OpenSession) => {
  const home = owner.homes.find(({ pairing }) => pairing.id === pairingId)
  const session = home?.sessions.find(({ id }) => id === sessionId)
  return home === undefined || session === undefined ? null : { home, session }
}

/** What the page shows from the moment it settles until it has left: what it showed then. */
const Settling = Schema.NullOr(OwnerModel)

const settlingAfter = (owner: OwnerModel, open: OpenSession, held: OwnerModel | null): OwnerModel | null => {
  const status = statusOf(owner, open)
  return status === 'failed' ? null : (held ?? (status === 'sending' ? owner : null))
}

/** What stands under the header of a chat or a terminal. */
export const UnderHeader = Native.component({
  name: 'UnderHeader',
  props: OpenSession,
  model: Schema.Struct({ settling: Settling }),
  message: AppMessage,
  reads: { owner: { owner: Owner, onChange: () => AppMessage.ChangedOwner() } },
}).make({
  init: () => ({ settling: null }),
  update: ($, message) => {
    if (message._tag === 'ChangedOwner')
      return $.evolve({ settling: (held) => settlingAfter($.reads.owner, $.props, held) })
    const go = navigationOf(message)
    return go ? $.run(go) : $.model
  },
  view: (h, { settling }) => {
    const owner = settling ?? h.reads.owner
    const shown = sessionIn(owner, h.props)
    if (shown === null) return h.view
    const { home, session } = shown
    const palette = owner.dark ? chatDark : chatLight
    const track = Track(h, palette, home, session, null)
    const settle = owner.settling[composerKey(h.props)]
    const failure = settle?.status === 'failed' && session.needsYou?.settles === true ? settle.message : null
    if (track === null && failure === null) return h.view
    return h.view
      .style({
        paddingHorizontal: 10,
        paddingVertical: 4,
        gap: 4,
        borderBottomWidth: 1,
        borderBottomColor: palette.line,
      })
      .children(track, failure === null ? null : Alert(h, palette, failure))
  },
})

/** The top of an ask's page where an agent holds the ask. */
export const AskTop = (h: H, owner: OwnerModel, home: Home, session: QueueSession, askId: string) => {
  const palette = owner.dark ? chatDark : chatLight
  return h.view
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      minHeight: 56,
      paddingLeft: 4,
      paddingRight: 8,
      borderBottomWidth: 1,
      borderBottomColor: palette.line,
    })
    .children(
      HeaderButton(h, 'Back', AppMessage.PressedBack(), Icon(h, 'back', 24, palette.accent)),
      AgentMark(h, palette, owner, session, home.status === 'online' && !session.offline, 20, palette.page),
      h.view
        .style({ flex: 1, minWidth: 90, paddingHorizontal: 10 })
        .children(
          SessionTitle(
            h,
            session,
            Title(
              h,
              palette,
              palette.text,
              session.crewMemberName ?? (session.title || session.id),
              session.chief,
            ),
          ),
        ),
      Track(h, palette, home, session, askId),
    )
}

export const AgentMark = (
  h: H,
  palette: ChatPalette,
  owner: OwnerModel,
  session: QueueSession,
  live: boolean,
  size: number,
  ground: string,
) =>
  SessionMark(h, palette, {
    state: session.state,
    live,
    failed: isFailed(session),
    logoUri: logoUriOf(owner.logos, session.agentLogo),
    size,
    ground,
  })

/** The button that settles an agent. It stays while it settles, and then goes to the next place in the queue. */
export const Settle = Native.component({
  name: 'Settle',
  props: OpenSession,
  model: Schema.Struct({ leaving: Schema.NullOr(LeavingPlace), settling: Settling }),
  message: AppMessage,
  reads: { owner: { owner: Owner, onChange: () => AppMessage.ChangedOwner() } },
}).make({
  init: () => ({ leaving: null, settling: null }),
  update: ($, message) => {
    const owner = $.reads.owner
    const shown = sessionIn(owner, $.props)
    if (shown === null) return $.model
    const { home, session } = shown
    switch (message._tag) {
      case 'PressedSettle': {
        const ask = firstOpenAsk(home, session)
        return ask === undefined
          ? $.send(Owner, message)
          : $.run(replacedBy(stopRoute({ ...$.props, askId: ask.id })))
      }
      case 'ChangedOwner': {
        const { leaving } = $.model
        const status = statusOf(owner, $.props)
        const settling = settlingAfter(owner, $.props, $.model.settling)
        if (status === 'sending')
          return $.evolve({ settling, leaving: leaving ?? leavingAgent(owner.homes, home, session.id) })
        if (leaving === null) return $.model
        const left = $.evolve({ settling, leaving: null })
        if (status === 'failed') return left
        const on = goOn(owner, leaving, placeAfter(owner.homes, leaving))
        return on.finished === undefined ? left.run(on.go) : left.send(Owner, on.finished)
      }
      default:
        return $.model
    }
  },
  view: (h, { settling }) => {
    const owner = settling ?? h.reads.owner
    const palette = owner.dark ? chatDark : chatLight
    const shown = sessionIn(owner, h.props)
    if (shown === null) return h.view
    const { home, session } = shown
    const isSending = statusOf(owner, h.props) === 'sending'
    if (!isSending && session.needsYou?.settles !== true) return h.view
    const disabled = isSending || home.status !== 'online'
    return Pressable(h, {
      onPress: AppMessage.PressedSettle(h.props),
      props: { disabled, pressedStyle: { opacity: 0.6 } },
    })
      .prop('testID', 'settle')
      .prop('accessible', true)
      .prop('accessibilityRole', 'button')
      .prop('accessibilityLabel', 'Settle')
      .prop('accessibilityHint', firstOpenAsk(home, session) === undefined ? '' : answerFirst)
      .prop('accessibilityState', { disabled })
      .style({ width: 44, height: 44, alignItems: 'center', justifyContent: 'center' })
      .children(
        h.view
          .style({
            width: 34,
            height: 32,
            borderRadius: 8,
            borderWidth: 1,
            borderColor: palette.way,
            backgroundColor: palette.placeFill,
            alignItems: 'center',
            justifyContent: 'center',
            opacity: disabled ? 0.6 : 1,
          })
          .children(isSending ? Spinner(h, palette, 14) : Icon(h, 'check', 18, palette.text)),
      )
  },
})

/** The button beside the agent's other ones, for a home whose queue holds its asks. */
export const SettleButton = (h: H, home: Home, session: QueueSession) =>
  home.queueHoldsAsks && session.bot === null
    ? Settle(h, { key: 'settle', props: { pairingId: home.pairing.id, sessionId: session.id } })
    : null

export const MoreWaiting = (h: H, palette: Palette, open: number) =>
  open === 0
    ? null
    : h.text
        .prop('testID', 'more-waiting')
        .style({ flexShrink: 1, fontSize: 14, color: palette.muted })
        .children(`${open} more waiting on this agent`)
