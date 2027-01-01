import type { PhoneAsk } from './asks/ask'
import type { Pairing } from './pairing'
import { homeServes, sessionKey, type Home, type NeedsYou, type QueueSession, type SessionRow } from './queue'

/** What a home's queue holds: an agent with its open asks, or an ask that no agent holds. */
export type QueuePlace = AgentPlace | AskPlace

export type AgentPlace = {
  readonly kind: 'agent'
  readonly key: string
  readonly row: SessionRow
  readonly needs: NeedsYou
  /** Its open asks, the oldest first. */
  readonly asks: ReadonlyArray<PhoneAsk>
}

export type AskPlace = {
  readonly kind: 'ask'
  readonly key: string
  readonly pairing: Pairing
  readonly ask: PhoneAsk
}

export type StopMark = 'question' | 'notice' | 'closed'

/** What an agent has for the user: its asks, the oldest first, and then the agent itself. */
export type AskTrack = {
  readonly asks: ReadonlyArray<{ readonly ask: PhoneAsk; readonly mark: StopMark }>
  readonly agent: { readonly kind: 'chat' | 'terminal'; readonly approval: boolean }
}

/** An ask, or an agent's own view where `askId` is null. */
export type Stop = { readonly pairingId: string; readonly sessionId: string; readonly askId: string | null }

/** Where the user stood in the queue when an answer or a settle went out. */
export type Leaving = { readonly place: string; readonly places: ReadonlyArray<string> }

const oldestFirst = (a: PhoneAsk, b: PhoneAsk) => a.createdAt - b.createdAt || a.id.localeCompare(b.id)

const isOpen = (ask: PhoneAsk) => ask.reply === null

const agentKey = (home: Home, sessionId: string) => `${home.pairing.id}/agent/${sessionId}`
const askPlaceKey = (home: Home, askId: string) => `${home.pairing.id}/ask/${askId}`

/** Why the home's queue holds the session. A bot is in it for the asks that it brought. */
export const needsOf = (home: Home, session: QueueSession): NeedsYou | null => {
  if (!home.queueHoldsAsks) return null
  if (session.bot === null) return session.needsYou
  const asks = home.asks
    .filter((ask) => isOpen(ask) && (ask.bot === session.bot || ask.sessionId === session.id))
    .toSorted(oldestFirst)
  return asks.length === 0
    ? null
    : { since: asks[0]!.createdAt, asks: asks.map(({ id }) => id), settles: false, priority: false }
}

const openAsksOf = (home: Home, needs: NeedsYou): ReadonlyArray<PhoneAsk> =>
  home.asks.filter((ask) => isOpen(ask) && needs.asks.includes(ask.id)).toSorted(oldestFirst)

/** The listed session that the user finds the ask at. */
export const holderOf = (home: Home, askId: string): QueueSession | undefined => {
  const held = home.sessions.find((session) => needsOf(home, session)?.asks.includes(askId))
  const asker = home.asks.find(({ id }) => id === askId)?.sessionId
  return held ?? home.sessions.find(({ id }) => id === asker)
}

const isReachable = (place: QueuePlace) => place.kind === 'ask' || place.row.live

const sinceOf = (place: QueuePlace) => (place.kind === 'ask' ? place.ask.createdAt : place.needs.since)

const inOrder = (a: QueuePlace, b: QueuePlace) =>
  Number(isReachable(b)) - Number(isReachable(a)) ||
  Number(isFirst(b)) - Number(isFirst(a)) ||
  sinceOf(a) - sinceOf(b) ||
  a.key.localeCompare(b.key)

const isFirst = (place: QueuePlace) => place.kind === 'agent' && place.needs.priority

const placesOf = (home: Home): ReadonlyArray<QueuePlace> => {
  if (!home.queueHoldsAsks) return []
  const serving = homeServes(home)
  const held = new Set<string>()
  const agents = home.sessions.flatMap((session): ReadonlyArray<AgentPlace> => {
    const needs = needsOf(home, session)
    if (needs === null) return []
    const asks = openAsksOf(home, needs)
    for (const { id } of asks) held.add(id)
    const live = serving && !session.offline
    if (!live && asks.length === 0) return []
    const row: SessionRow = {
      kind: 'session',
      key: sessionKey(home.pairing.id, session.id),
      session,
      pairing: home.pairing,
      live,
    }
    return [{ kind: 'agent', key: agentKey(home, session.id), row, needs, asks }]
  })
  const listed = new Set([...home.sessions, ...home.forBots].map(({ id }) => id))
  const asks = home.asks
    .filter((ask) => isOpen(ask) && !held.has(ask.id) && !listed.has(ask.sessionId))
    .map((ask): AskPlace => ({
      kind: 'ask',
      key: askPlaceKey(home, ask.id),
      pairing: home.pairing,
      ask,
    }))
  return [...agents, ...asks]
}

/** The places in the queues of the homes, the one to take first at the top and the unreachable last. */
export const queuePlaces = (homes: ReadonlyArray<Home>): ReadonlyArray<QueuePlace> =>
  homes.flatMap(placesOf).toSorted(inOrder)

/** The agents that the places hold, for `buildQueue`. */
export const queuedSessions = (places: ReadonlyArray<QueuePlace>): ReadonlySet<string> =>
  new Set(places.flatMap((place) => (place.kind === 'agent' ? [place.row.key] : [])))

export const placesWaiting = (places: ReadonlyArray<QueuePlace>): number => places.filter(isReachable).length

export const markOf = (ask: PhoneAsk): StopMark =>
  !isOpen(ask)
    ? 'closed'
    : ask.tooLarge !== null || ask.parts.some(({ question }) => question !== null)
      ? 'question'
      : 'notice'

/**
 * The open asks of the session and those that closed since it began to wait. Null without any, and
 * for a bot, whose questions are cards in its chat. A snoozed agent is not in the queue, and keeps
 * its open asks here.
 */
export const trackOf = (home: Home, session: QueueSession): AskTrack | null => {
  if (!home.queueHoldsAsks || session.bot !== null) return null
  const needs = needsOf(home, session)
  const asks = home.asks
    .filter((ask) =>
      ask.reply === null
        ? (needs?.asks.includes(ask.id) ?? ask.sessionId === session.id)
        : needs !== null && ask.sessionId === session.id && ask.reply.answeredAt >= needs.since,
    )
    .toSorted(oldestFirst)
  return asks.length === 0
    ? null
    : {
        asks: asks.map((ask) => ({ ask, mark: markOf(ask) })),
        agent: {
          kind: session.kind === 'chat' ? 'chat' : 'terminal',
          approval: session.state === 'needs_approval',
        },
      }
}

export const openBesides = (track: AskTrack | null, askId: string): number =>
  track?.asks.filter(({ ask, mark }) => mark !== 'closed' && ask.id !== askId).length ?? 0

/** The open ask that settling the session meets first, a question before a notice. */
export const firstOpenAsk = (home: Home, session: QueueSession): PhoneAsk | undefined => {
  const open = trackOf(home, session)?.asks.filter(({ mark }) => mark !== 'closed') ?? []
  return (open.find(({ mark }) => mark === 'question') ?? open[0])?.ask
}

export const leavingAsk = (homes: ReadonlyArray<Home>, home: Home, askId: string): Leaving => {
  const holder = holderOf(home, askId)
  return {
    place: holder === undefined ? askPlaceKey(home, askId) : agentKey(home, holder.id),
    places: queuePlaces(homes).map(({ key }) => key),
  }
}

export const leavingAgent = (homes: ReadonlyArray<Home>, home: Home, sessionId: string): Leaving => ({
  place: agentKey(home, sessionId),
  places: queuePlaces(homes).map(({ key }) => key),
})

/** What opening the place shows: an agent's oldest open ask, or else the agent. */
export const stopAt = (place: QueuePlace): Stop =>
  place.kind === 'ask'
    ? { pairingId: place.pairing.id, sessionId: place.ask.sessionId, askId: place.ask.id }
    : {
        pairingId: place.row.pairing.id,
        sessionId: place.row.session.id,
        askId: place.asks[0]?.id ?? null,
      }

/** The place after the one that the user left, in the order that the queue had then. */
export const placeAfter = (homes: ReadonlyArray<Home>, { place: left, places }: Leaving): Stop | null => {
  const now = queuePlaces(homes).filter((place) => place.key !== left && isReachable(place))
  const first = now[0]
  if (first === undefined) return null
  if (isFirst(first)) return stopAt(first)
  const at = places.indexOf(left) + 1
  const order = [...places.slice(at), ...places.slice(0, at)]
  const next = order.map((key) => now.find((place) => place.key === key)).find((place) => place !== undefined)
  return stopAt(next ?? first)
}

/**
 * Where the user goes once `askId` is answered or dismissed: to the agent's next open ask, to the
 * agent while it owes a turn or waits for an approval, else to the next place in the queue.
 */
export const afterAsk = (homes: ReadonlyArray<Home>, askId: string, leaving: Leaving): Stop | null => {
  for (const home of homes) {
    const session = home.sessions.find(({ id }) => agentKey(home, id) === leaving.place)
    if (session === undefined) continue
    const stop = { pairingId: home.pairing.id, sessionId: session.id }
    const asks = trackOf(home, session)?.asks ?? []
    const at = asks.findIndex(({ ask }) => ask.id === askId) + 1
    const next = [...asks.slice(at), ...asks.slice(0, at)].find(
      ({ ask, mark }) => mark !== 'closed' && ask.id !== askId,
    )
    if (next !== undefined) return { ...stop, askId: next.ask.id }
    if (session.bot === null && (session.turnOwed || session.state === 'needs_approval'))
      return { ...stop, askId: null }
  }
  return placeAfter(homes, leaving)
}
