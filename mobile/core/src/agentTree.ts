import { agentKey, queuePlaces, type QueuePlace } from './agentQueue'
import type { Pairing } from './pairing'
import {
  homeServes,
  sessionKey,
  sessionOf,
  type ClosedAgent,
  type Home,
  type QueueSession,
  type SessionRow,
} from './queue'

/** An agent that stands in the tree for the ones below it, or in a chain of agents. */
export type TreeAgent =
  | { readonly kind: 'open'; readonly key: string; readonly row: SessionRow }
  | { readonly kind: 'closed'; readonly key: string; readonly pairing: Pairing; readonly agent: ClosedAgent }

export type TreeRow<Shown> = {
  readonly shown: Shown
  readonly depth: number
  /** The depths above this row whose line goes on past it. */
  readonly through: ReadonlyArray<number>
  readonly hasBelow: boolean
  /** Who started the first agent of a branch, where that one has a row elsewhere. */
  readonly startedBy: string | null
}

type Node<Shown> = { shown: Shown; readonly below: Array<Node<Shown>>; readonly startedBy: string | null }

const rowsOf = <Shown>(
  nodes: ReadonlyArray<Node<Shown>>,
  depth = 0,
  through: ReadonlyArray<number> = [],
): ReadonlyArray<TreeRow<Shown>> =>
  nodes.flatMap(({ shown, below, startedBy }, index) => {
    const on = depth > 0 && index < nodes.length - 1 ? [...through, depth - 1] : through
    return [
      { shown, depth, through: on, hasBelow: below.length > 0, startedBy },
      ...rowsOf(below, depth + 1, on),
    ]
  })

const openAgent = (home: Home, session: QueueSession): TreeAgent => ({
  kind: 'open',
  key: agentKey(home, session.id),
  row: {
    kind: 'session',
    key: sessionKey(home.pairing.id, session.id),
    session,
    pairing: home.pairing,
    live: homeServes(home) && !session.offline,
  },
})

/** The crew, the Chief and the bots have rows of their own, and each agent that they start begins a branch. */
export const hasOwnRow = (session: QueueSession): boolean =>
  session.crewMember !== null || session.chief || session.bot !== null

export const nameOf = (session: QueueSession): string =>
  session.crewMemberName ?? (session.title || session.id)

type Above = { readonly agents: ReadonlyArray<TreeAgent>; readonly startedBy: string | null }

/** The agents above the session, the nearest first. */
const aboveOf = (home: Home, session: QueueSession): Above => {
  const agents: Array<TreeAgent> = []
  const met = new Set([session.id])
  for (let at = session; ;) {
    for (const agent of at.closedAbove) {
      if (met.has(agent.id)) return { agents, startedBy: null }
      met.add(agent.id)
      agents.push({ kind: 'closed', key: agentKey(home, agent.id), pairing: home.pairing, agent })
    }
    const nearestClosed = at.closedAbove.at(-1)
    const above = nearestClosed === undefined ? at.startedBy : nearestClosed.startedBy
    const next = above === null || met.has(above) ? undefined : sessionOf(home, above)
    if (next === undefined) return { agents, startedBy: null }
    if (hasOwnRow(next)) return { agents, startedBy: nameOf(next) }
    met.add(next.id)
    agents.push(openAgent(home, next))
    at = next
  }
}

const grow =
  <Shown>(roots: Array<Node<Shown>>, nodes: Map<string, Node<Shown>>) =>
  (path: ReadonlyArray<readonly [string, Shown]>, startedBy: string | null) => {
    let beside = roots
    let starter = startedBy
    for (const [key, shown] of path) {
      let node = nodes.get(key)
      if (node === undefined) {
        node = { shown, below: [], startedBy: starter }
        nodes.set(key, node)
        beside.push(node)
      }
      beside = node.below
      starter = null
    }
  }

/** Agents that do not wait, each the only one that the one before it has below it in the tree. */
export type Run = {
  readonly kind: 'run'
  /** The key of the first agent. */
  readonly key: string
  /** The first agent to the one nearest to those that wait. */
  readonly agents: readonly [TreeAgent, ...ReadonlyArray<TreeAgent>]
}

export type QueueRow = TreeRow<QueuePlace | Run>

const isPlace = (shown: QueuePlace | TreeAgent): shown is QueuePlace =>
  shown.kind === 'agent' || shown.kind === 'ask'

const joinRuns = (nodes: ReadonlyArray<Node<QueuePlace | TreeAgent>>): Array<Node<QueuePlace | Run>> =>
  nodes.map(({ shown, below, startedBy }) => {
    if (isPlace(shown)) return { shown, below: joinRuns(below), startedBy }
    const further: Array<TreeAgent> = []
    let under = below
    while (under.length === 1 && !isPlace(under[0]!.shown)) {
      further.push(under[0]!.shown)
      under = under[0]!.below
    }
    return {
      shown: { kind: 'run', key: shown.key, agents: [shown, ...further] },
      below: joinRuns(under),
      startedBy,
    }
  })

/**
 * The rows of the queue. A home that orders its queue also shows the agents above each place, as runs,
 * unless the profile folds it. A branch stands where its first place does.
 */
export const queueRows = (homes: ReadonlyArray<Home>): ReadonlyArray<QueueRow> => {
  const places = queuePlaces(homes)
  const held = new Map(places.map((place) => [place.key, place]))
  const roots: Array<Node<QueuePlace | TreeAgent>> = []
  const add = grow(roots, new Map())
  for (const place of places) {
    const pairing = place.kind === 'ask' ? place.pairing : place.row.pairing
    const home = homes.find((candidate) => candidate.pairing.id === pairing.id)!
    const isTree = place.kind === 'agent' && home.queueOrder !== null && !home.queueFolds
    const { agents, startedBy } =
      isTree && !hasOwnRow(place.row.session)
        ? aboveOf(home, place.row.session)
        : { agents: [], startedBy: null }
    const path = agents.toReversed().map((agent) => [agent.key, held.get(agent.key) ?? agent] as const)
    add([...path, [place.key, place]], startedBy)
  }
  return rowsOf(joinRuns(roots))
}

/** The agents with a row in the queue, by `sessionKey`, for `buildQueue`. */
export const sessionsInRows = (rows: ReadonlyArray<QueueRow>): ReadonlySet<string> =>
  new Set(
    rows
      .flatMap(({ shown }): ReadonlyArray<QueuePlace | TreeAgent> =>
        shown.kind === 'run' ? shown.agents : [shown],
      )
      .flatMap((shown) => (shown.kind === 'agent' || shown.kind === 'open' ? [shown.row.key] : [])),
  )

/** The agents that started another one which the home still knows, by id. */
export const startersIn = (home: Home): ReadonlySet<string> =>
  new Set(
    [...home.sessions, ...home.forBots]
      .flatMap((session) => [session.startedBy, ...session.closedAbove.map(({ startedBy }) => startedBy)])
      .filter((id) => id !== null),
  )

/** Every agent above the session and every open one that came from the same first agent, or null without the session. */
export const agentChain = (home: Home, sessionId: string): ReadonlyArray<TreeRow<TreeAgent>> | null => {
  const session = sessionOf(home, sessionId)
  if (session === undefined) return null
  const pathTo = (of: QueueSession) => {
    const { agents, startedBy } = aboveOf(home, of)
    return { path: [...agents.toReversed(), openAgent(home, of)], startedBy }
  }
  const first = pathTo(session).path[0]!.key
  const roots: Array<Node<TreeAgent>> = []
  const add = grow(roots, new Map())
  const byTitle = [...home.sessions, ...home.forBots].toSorted((a, b) => a.title.localeCompare(b.title))
  for (const candidate of byTitle) {
    const { path, startedBy } = pathTo(candidate)
    if (path[0]!.key === first)
      add(
        path.map((agent) => [agent.key, agent] as const),
        startedBy,
      )
  }
  return rowsOf(roots)
}
