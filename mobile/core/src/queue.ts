import type {
  HomeGatewayClosedDispatcher,
  HomeGatewayDelegationRole,
  HomeGatewayQueueOrder,
  HomeGatewayCrewMemberBetweenSessions,
  HomeGatewayPushPrefs,
  HomeGatewaySession,
} from './homeGateway/generated'
import { Schema } from 'effect'
import { PhoneAsk } from './asks/ask'
import { failureKinds } from './chat/failure'
import { GardenSeed } from './garden/seed'
import { Pairing } from './pairing'

export const ChatFailureKindSchema = Schema.Literals(failureKinds)

export const SessionState = Schema.Literals([
  'working',
  'waiting',
  'needs_approval',
  'idle',
  'scheduled',
  'launching',
  'recoverable',
  'unknown',
])
export type SessionState = typeof SessionState.Type

export const SessionLaunch = Schema.Struct({
  step: Schema.String,
  error: Schema.NullOr(Schema.String),
})
export type SessionLaunch = typeof SessionLaunch.Type

export const PushLevel = Schema.Literals(['all', 'attention', 'none', 'unknown'])
export type PushLevel = typeof PushLevel.Type

export const KnownPushLevel = Schema.Literals(['all', 'attention', 'none'])
export type KnownPushLevel = typeof KnownPushLevel.Type

export const PushBellScope = Schema.Literals(['phone', 'session', 'unknown'])
export type PushBellScope = typeof PushBellScope.Type

export const KnownPushBellScope = Schema.Literals(['phone', 'session'])
export type KnownPushBellScope = typeof KnownPushBellScope.Type

export const SessionPushBell = Schema.Struct({
  level: PushLevel,
  until: Schema.NullOr(Schema.Finite),
  scope: PushBellScope,
})
export type SessionPushBell = typeof SessionPushBell.Type

export const pushRoles = ['crew', 'orchestrator', 'builder', 'pathfinder', 'prototyper', 'other'] as const
export const PushRole = Schema.Literals(pushRoles)
export type PushRole = typeof PushRole.Type

export const PushNotify = Schema.Literals(['all', 'none', 'roles'])
export type PushNotify = typeof PushNotify.Type

export const PushRules = Schema.Struct({
  notify: PushNotify,
  roles: Schema.Array(PushRole),
  asksAlways: Schema.Boolean,
})
export type PushRules = typeof PushRules.Type

export const PushPrefs = Schema.Struct({
  defaultLevel: PushLevel,
  paused: Schema.Boolean,
  pausedUntil: Schema.NullOr(Schema.Finite),
  rules: Schema.NullOr(PushRules),
})
export type PushPrefs = typeof PushPrefs.Type

export const defaultPushPrefs: PushPrefs = {
  defaultLevel: 'all',
  paused: false,
  pausedUntil: null,
  rules: null,
}

export const activePushBell = (bell: SessionPushBell | null, now: number): SessionPushBell | null =>
  bell && (bell.until === null || now <= 0 || bell.until > now) ? bell : null

export const isPushPaused = (prefs: PushPrefs, now: number): boolean =>
  prefs.paused && (prefs.pausedUntil === null || now <= 0 || prefs.pausedUntil > now)

export const DelegationRole = Schema.Struct({
  name: Schema.String,
  builtin: Schema.NullOr(Schema.String),
  icon: Schema.NullOr(Schema.String),
})
export type DelegationRole = typeof DelegationRole.Type

export const SessionKind = Schema.Literals(['chat', 'terminal'])
export type SessionKind = typeof SessionKind.Type

/** Why the queue of a home holds a session. */
export const NeedsYou = Schema.Struct({
  since: Schema.Finite,
  asks: Schema.Array(Schema.String),
  settles: Schema.Boolean,
  priority: Schema.Boolean,
})
export type NeedsYou = typeof NeedsYou.Type

/** A closed session that an open one below it came from. */
export const ClosedAgent = Schema.Struct({
  id: Schema.String,
  title: Schema.String,
  delegationRole: Schema.NullOr(DelegationRole),
  startedBy: Schema.NullOr(Schema.String),
})
export type ClosedAgent = typeof ClosedAgent.Type

export const QueueSession = Schema.Struct({
  id: Schema.String,
  kind: Schema.NullOr(SessionKind),
  title: Schema.String,
  agent: Schema.String,
  agentName: Schema.NullOr(Schema.String),
  agentLogo: Schema.NullOr(Schema.String),
  state: SessionState,
  waitingSince: Schema.NullOr(Schema.Finite),
  host: Schema.NullOr(Schema.String),
  offline: Schema.Boolean,
  terminalId: Schema.NullOr(Schema.String),
  crewMember: Schema.NullOr(Schema.String),
  crewMemberName: Schema.NullOr(Schema.String),
  crewMemberIcon: Schema.NullOr(Schema.String),
  crewMemberIconPng: Schema.NullOr(Schema.String),
  chief: Schema.Boolean,
  delegationRole: Schema.NullOr(DelegationRole),
  launch: Schema.NullOr(SessionLaunch),
  scrollToBottom: Schema.NullOr(Schema.String),
  pushBell: Schema.NullOr(SessionPushBell),
  turnOwed: Schema.Boolean,
  needsYou: Schema.NullOr(NeedsYou),
  bot: Schema.NullOr(Schema.String),
  description: Schema.NullOr(Schema.String),
  lastLine: Schema.NullOr(Schema.String),
  lastLineAt: Schema.NullOr(Schema.Finite),
  unread: Schema.Finite,
  running: Schema.Finite,
  workerOf: Schema.NullOr(Schema.String),
  failure: Schema.NullOr(ChatFailureKindSchema),
  pickFailure: Schema.NullOr(ChatFailureKindSchema),
  /** The session that started this one or delegated to it, open or closed. */
  startedBy: Schema.NullOr(Schema.String),
  /** The closed sessions between this one and the next open one above it, the nearest first. */
  closedAbove: Schema.Array(ClosedAgent),
})
export type QueueSession = typeof QueueSession.Type

export const CrewMemberBetweenSessions = Schema.Struct({
  crewMember: Schema.String,
  name: Schema.String,
  icon: Schema.NullOr(Schema.String),
  iconPng: Schema.NullOr(Schema.String),
  chief: Schema.Boolean,
})
export type CrewMemberBetweenSessions = typeof CrewMemberBetweenSessions.Type

/** What waits for the user in a profile, in the order to take it, as its home worked it out. */
export const QueueOrder = Schema.Struct({
  revision: Schema.Finite,
  places: Schema.Array(
    Schema.Struct({
      holds: Schema.Literals(['session', 'ask']),
      id: Schema.String,
      /** Where in `places` the one is that comes after this one. */
      next: Schema.NullOr(Schema.Finite),
    }),
  ),
})
export type QueueOrder = typeof QueueOrder.Type

export const LinkStatus = Schema.Literals(['connecting', 'online', 'home_offline', 'unreachable', 'closed'])
export type LinkStatus = typeof LinkStatus.Type

export const Home = Schema.Struct({
  pairing: Pairing,
  api: Schema.Finite,
  link: Schema.Finite,
  status: LinkStatus,
  reason: Schema.String,
  revoked: Schema.Boolean,
  sessions: Schema.Array(QueueSession),
  crewBetweenSessions: Schema.Array(CrewMemberBetweenSessions),
  forBots: Schema.Array(QueueSession),
  /** Whether the home shows the Board. */
  board: Schema.Boolean,
  /** Whether the home's queue holds each agent once with its asks. */
  queueHoldsAsks: Schema.Boolean,
  /** Null for a home that leaves the order to the phone. */
  queueOrder: Schema.NullOr(QueueOrder),
  /** Whether the profile's queue leaves out the agents above those that wait. */
  queueFolds: Schema.Boolean,
  listed: Schema.Boolean,
  asks: Schema.Array(PhoneAsk),
  garden: Schema.NullOr(Schema.Array(GardenSeed)),
  pushPrefs: PushPrefs,
  draftsRead: Schema.Boolean,
})
export type Home = typeof Home.Type

/** A session of the home, also one that works for a bot and so stands in no list. */
export const sessionOf = (home: Home | undefined, id: string): QueueSession | undefined =>
  home?.sessions.find((session) => session.id === id) ?? home?.forBots.find((session) => session.id === id)

/** Whether a worker of the bot is busy, by the rule of the desktop's `open_details`. */
export const workerIsBusy = (home: Home, bot: string): boolean =>
  home.forBots.some(
    ({ workerOf, state }) => workerOf === bot && ['launching', 'working', 'needs_approval'].includes(state),
  )

export const hasChief = (home: Home): boolean =>
  home.sessions.some((session) => session.chief) || home.crewBetweenSessions.some((member) => member.chief)

const fromHomeGatewayRole = (role: HomeGatewayDelegationRole | undefined): DelegationRole | null =>
  role ? { name: role.name, builtin: role.builtin ?? null, icon: role.icon ?? null } : null

const fromHomeGatewayClosed = (closed: HomeGatewayClosedDispatcher): ClosedAgent => ({
  id: closed.id,
  title: closed.title,
  delegationRole: fromHomeGatewayRole(closed.delegation_role),
  startedBy: closed.dispatcher_session_id ?? null,
})

export const fromHomeGatewayQueueOrder = ({ revision, places }: HomeGatewayQueueOrder): QueueOrder => ({
  revision,
  places: places.map(({ session_id, ask_id, next }) => ({
    holds: session_id === undefined ? 'ask' : 'session',
    id: session_id ?? ask_id ?? '',
    next: next ?? null,
  })),
})

/** The order to keep once `received` arrives, which may be older than the one that the phone has. */
export const laterOrder = (kept: QueueOrder | null, received: QueueOrder | null): QueueOrder | null =>
  kept !== null && received !== null && received.revision < kept.revision ? kept : received

export const fromHomeGatewaySession = (session: HomeGatewaySession): QueueSession => ({
  id: session.id,
  kind: session.kind === undefined || session.kind === 'unknown' ? null : session.kind,
  title: session.title,
  agent: session.agent,
  agentName: session.agent_name ?? null,
  agentLogo: session.agent_logo ?? null,
  state: session.state,
  waitingSince: session.waiting_since ? session.waiting_since.getTime() : null,
  host: session.host ?? null,
  offline: session.offline,
  terminalId: session.terminal_id ?? null,
  crewMember: session.crew_member ?? null,
  crewMemberName: session.crew_member_name ?? null,
  crewMemberIcon: session.crew_member_icon ?? null,
  crewMemberIconPng: session.crew_member_icon_png ?? null,
  chief: session.chief ?? false,
  delegationRole: fromHomeGatewayRole(session.delegation_role),
  launch: session.launch ? { step: session.launch.step, error: session.launch.error ?? null } : null,
  scrollToBottom: session.scroll_to_bottom ?? null,
  pushBell: session.push_bell
    ? {
        level: session.push_bell.level,
        until: session.push_bell.until ? session.push_bell.until.getTime() : null,
        scope: session.push_bell.scope,
      }
    : null,
  turnOwed: session.turn_owed ?? false,
  needsYou: session.needs_you
    ? {
        since: session.needs_you.since.getTime(),
        asks: session.needs_you.asks ?? [],
        settles: session.needs_you.settles ?? false,
        priority: session.needs_you.priority ?? false,
      }
    : null,
  bot: session.bot ?? null,
  description: session.description ?? null,
  lastLine: session.last_line ?? null,
  lastLineAt: session.last_line_at ? session.last_line_at.getTime() : null,
  unread: session.unread ?? 0,
  running: session.running ?? 0,
  workerOf: session.worker_of ?? null,
  failure: session.failure ?? null,
  pickFailure: session.pick_failure ?? null,
  startedBy: session.dispatcher_session_id ?? null,
  closedAbove: (session.closed_dispatchers ?? []).map(fromHomeGatewayClosed),
})

const isPushRole = (role: string): role is PushRole => (pushRoles as ReadonlyArray<string>).includes(role)

export const fromHomeGatewayPushPrefs = (prefs: HomeGatewayPushPrefs): PushPrefs => ({
  defaultLevel: prefs.default_level,
  paused: prefs.paused ?? false,
  pausedUntil: prefs.paused_until ? prefs.paused_until.getTime() : null,
  rules:
    prefs.rules && prefs.rules.notify !== 'unknown'
      ? {
          notify: prefs.rules.notify,
          roles: prefs.rules.roles.filter(isPushRole),
          asksAlways: prefs.rules.asks_always,
        }
      : null,
})

export const toHomeGatewayPushRules = (rules: PushRules) => ({
  notify: rules.notify,
  roles: rules.notify === 'roles' ? [...rules.roles] : [],
  asks_always: rules.asksAlways,
})

export const fromHomeGatewayCrewMemberBetweenSessions = (
  member: HomeGatewayCrewMemberBetweenSessions,
): CrewMemberBetweenSessions => ({
  crewMember: member.crew_member,
  name: member.crew_member_name,
  icon: member.crew_member_icon ?? null,
  iconPng: member.crew_member_icon_png ?? null,
  chief: member.chief ?? false,
})

/** The first api whose home lets a phone fold the queue of its profile. */
export const homeQueueFoldApi = 67

/** The first api whose home tells a phone what a bot is for, what it said and what runs for it. */
export const homeBotsApi = 52

/** The first api whose home sends a phone the screen of a bot's details. */
export const homeBotDetailsApi = 53

export const crewRowKey = (pairingId: string, crewMember: string) => `${pairingId}/crew/${crewMember}`

export type SessionRow = {
  readonly kind: 'session'
  readonly key: string
  readonly session: QueueSession
  readonly pairing: Pairing
  readonly live: boolean
}

export type BetweenSessionsRow = {
  readonly kind: 'betweenSessions'
  readonly key: string
  readonly member: CrewMemberBetweenSessions
  readonly pairing: Pairing
  readonly live: boolean
}

export type CrewRow = SessionRow | BetweenSessionsRow

export type HomeRow = {
  readonly kind: 'home'
  readonly key: string
  readonly pairing: Pairing
  readonly status: Exclude<LinkStatus, 'online'>
  readonly reason: string
}

export type BotRow = SessionRow & {
  /** The oldest open question of the bot, its workers and its routines. */
  readonly question: PhoneAsk | null
  /** Whether the home tells what a bot is for and what it said last. */
  readonly told: boolean
}

export type QueueSections = {
  readonly bots: ReadonlyArray<BotRow>
  readonly crew: ReadonlyArray<CrewRow>
  readonly waiting: ReadonlyArray<SessionRow>
  readonly working: ReadonlyArray<SessionRow>
  readonly rest: ReadonlyArray<SessionRow>
  readonly offline: ReadonlyArray<SessionRow | HomeRow>
}

/** Whether the bot's chat has a card for the ask. What a bot only tells the user has none. */
const hasCard = (ask: PhoneAsk) =>
  ask.tooLarge !== null || ask.parts.some(({ question }) => question !== null)

/** The home names the bot of an ask since api 52. An older one leaves the bot's own chat to know it by. */
export const asksOfBot = (home: Home, session: QueueSession): ReadonlyArray<PhoneAsk> =>
  session.bot === null
    ? []
    : home.asks
        .filter(
          (ask) =>
            ask.reply === null && hasCard(ask) && (ask.bot === session.bot || ask.sessionId === session.id),
        )
        .toSorted((a, b) => a.createdAt - b.createdAt || a.id.localeCompare(b.id))

export const chatWithCard = (home: Home, ask: PhoneAsk): QueueSession | undefined =>
  ask.bot === null || !hasCard(ask) ? undefined : home.sessions.find((session) => session.bot === ask.bot)

const isCrew = (session: QueueSession) => session.crewMember !== null || session.chief

export const isWaiting = (state: SessionState) => state === 'waiting' || state === 'needs_approval'

export const isFailed = (session: Pick<QueueSession, 'state' | 'failure' | 'pickFailure'>): boolean =>
  (session.failure !== null || session.pickFailure !== null) &&
  (session.state === 'idle' || session.state === 'waiting')

const byTitle = (a: SessionRow, b: SessionRow) =>
  a.session.title.localeCompare(b.session.title) || a.key.localeCompare(b.key)

const byName = (a: SessionRow, b: SessionRow) =>
  byText(a.session.title.toLowerCase(), b.session.title.toLowerCase()) || byText(a.key, b.key)

const longestWaitingFirst = (a: SessionRow, b: SessionRow) =>
  (a.session.waitingSince ?? Infinity) - (b.session.waitingSince ?? Infinity) || byTitle(a, b)

const crewOrderKey = (row: CrewRow) =>
  row.kind === 'betweenSessions' ? row.member.crewMember : (row.session.crewMember ?? row.session.id)

const crewChief = (row: CrewRow) => (row.kind === 'betweenSessions' ? row.member.chief : row.session.chief)

const byText = (a: string, b: string) => (a < b ? -1 : a > b ? 1 : 0)

const chiefThenMember = (a: CrewRow, b: CrewRow) =>
  Number(crewChief(b)) - Number(crewChief(a)) ||
  byText(crewOrderKey(a), crewOrderKey(b)) ||
  byText(a.key, b.key)

export const sessionKey = (pairingId: string, sessionId: string) => `${pairingId}/${sessionId}`

export const homeServes = (home: Home) =>
  home.status === 'online' || (home.status === 'connecting' && home.sessions.length > 0)

/** The sections of the list, without the agents that `queued` holds by `sessionKey`. */
export const buildQueue = (
  homes: ReadonlyArray<Home>,
  queued: ReadonlySet<string> = new Set(),
): QueueSections => {
  const bots: Array<BotRow> = []
  const crew: Array<CrewRow> = []
  const live: Array<SessionRow> = []
  const offline: Array<SessionRow | HomeRow> = []
  for (const home of homes) {
    const serving = homeServes(home)
    const listed = home.sessions.filter(({ id }) => !queued.has(sessionKey(home.pairing.id, id)))
    const rows = listed.map((session): SessionRow => ({
      kind: 'session',
      key:
        session.crewMember === null
          ? sessionKey(home.pairing.id, session.id)
          : crewRowKey(home.pairing.id, session.crewMember),
      session,
      pairing: home.pairing,
      live: serving && !session.offline,
    }))
    if (home.status !== 'online' && !serving) {
      offline.push({
        kind: 'home',
        key: home.pairing.id,
        pairing: home.pairing,
        status: home.status,
        reason: home.reason,
      })
    }
    bots.push(
      ...rows
        .filter((row) => row.session.bot !== null)
        .toSorted(byName)
        .map((row) => ({
          ...row,
          question: asksOfBot(home, row.session)[0] ?? null,
          told: home.api >= homeBotsApi,
        })),
    )
    crew.push(
      ...rows.filter((row) => isCrew(row.session)),
      ...home.crewBetweenSessions.map((member): BetweenSessionsRow => ({
        kind: 'betweenSessions',
        key: crewRowKey(home.pairing.id, member.crewMember),
        member,
        pairing: home.pairing,
        live: serving,
      })),
    )
    const others = rows.filter((row) => row.session.bot === null && !isCrew(row.session))
    live.push(...others.filter((row) => row.live))
    offline.push(...others.filter((row) => !row.live).toSorted(byTitle))
  }
  const queues = new Set(homes.filter((home) => home.queueHoldsAsks).map((home) => home.pairing.id))
  const waits = (row: SessionRow) =>
    !queues.has(row.pairing.id) && (isWaiting(row.session.state) || isFailed(row.session))
  return {
    bots,
    crew: crew.toSorted(chiefThenMember),
    waiting: live.filter(waits).toSorted(longestWaitingFirst),
    working: live.filter((row) => row.session.state === 'working').toSorted(byTitle),
    rest: live.filter((row) => !waits(row) && row.session.state !== 'working').toSorted(byTitle),
    offline,
  }
}

export const waitingAgents = (queue: QueueSections): number =>
  queue.waiting.length +
  queue.bots.filter((row) => row.live && (isWaiting(row.session.state) || isFailed(row.session))).length +
  queue.crew.filter(
    (row) => row.kind === 'session' && row.live && (isWaiting(row.session.state) || isFailed(row.session)),
  ).length
