import * as Native from '@effect/ui-native/Native'
import {
  markOf,
  placesWaiting,
  queuePlaces,
  stopAt,
  type AgentPlace,
  type AskPlace,
} from 'attn-phone-core/agentQueue'
import { plainInline } from 'attn-phone-core/asks/markdown'
import { waitSections } from 'attn-phone-core/garden/wait'
import {
  buildQueue,
  isFailed,
  waitingAgents,
  type BetweenSessionsRow,
  type HomeRow,
  type QueueSession,
  type SessionLaunch,
  type SessionRow,
} from 'attn-phone-core/queue'
import { queueRows, sessionsInRows, type QueueRow } from 'attn-phone-core/agentTree'
import { Schema } from 'effect'
import { AgentMark, Dot, Shape, colorOf } from './AgentTrack'
import {
  BranchLines,
  ChainMark,
  chainAction,
  TreeAgentRow,
  showsChain,
  standOf,
  standStyle,
  stepOf,
  type Stand,
} from './AgentTree'
import { AskEntry } from './AskScreen'
import { BotEntry } from './Bots'
import { EndedWaitEntry, OpenWaitEntry } from './GardenScreen'
import { AppMessage, isOwnerMessage, type CrewStart, type Forget, type OwnerModel } from './model'
import type { Reference } from './Reference'
import { Owner, askRowOf, askRows, foldingHomes } from './Owner'
import { UnsentComments } from './CommentBar'
import { ListPlace, listNavigationOf, opensBeside } from './routes'
import { Page, PairHint, PushNotes, pageScroll, paletteOf } from './Page'
import { ForgetButtons, ForgetWarning } from './PairingsScreen'
import { Icon, SessionMark, chatWhere, logoUriOf } from './chat/Marks'
import { roleMark, RoleMarkView, type RoleMark } from './RoleMark'
import { stateLabel } from './stateLabel'
import {
  Alert,
  Badge,
  Empty,
  Line,
  Main,
  QuietButton,
  Row,
  Section,
  Side,
  Title,
  chatDark,
  chatLight,
  waitedFor,
  where,
  type H,
  type ChatPalette,
  type Palette,
} from './ui'

const waitedAgo = (since: number, now: number) => {
  const waited = waitedFor(since, now)
  return waited === 'now' ? 'just now' : `${waited} ago`
}

export const launchFailed = (session: QueueSession) =>
  session.launch !== null && session.launch.error !== null

const homeStatusLabel: Record<HomeRow['status'], string> = {
  connecting: 'connecting…',
  home_offline: 'offline',
  unreachable: 'unreachable',
  closed: 'not allowed',
}

export const launchText = (launch: SessionLaunch) =>
  launch.error === null ? launch.step : `${launch.step} failed: ${launch.error}`

const LaunchLine = (h: H, palette: Palette, launch: SessionLaunch | null) =>
  launch === null ? null : Line(h, launch.error === null ? palette.muted : palette.error, launchText(launch))

const MarkedTitle = (
  h: H,
  palette: Palette,
  mark: RoleMark | null,
  live: boolean,
  title: ReturnType<typeof Title>,
) =>
  h.view
    .style({ flexDirection: 'row', alignItems: 'center', gap: 6 })
    .children(mark === null ? null : RoleMarkView(h, palette, mark, live), title)

const roleMarkOf = (session: QueueSession): RoleMark | null =>
  roleMark(
    session.crewMember !== null || session.chief
      ? { icon: session.crewMemberIcon, png: session.crewMemberIconPng }
      : null,
    session.delegationRole,
  )

const unnamedSession = ({ pairing, session }: SessionRow): Reference | null =>
  (session.crewMemberName ?? session.title)
    ? null
    : { pairingId: pairing.id, target: { kind: 'session', id: session.id } }

const ChatEntry = (h: H, owner: OwnerModel, row: SessionRow, place: ListPlace) => {
  const { session } = row
  const palette = owner.dark ? chatDark : chatLight
  const press = AppMessage.PressedSession({ pairingId: row.pairing.id, sessionId: session.id })
  const isOpen = opensBeside(press, place)
  return Row(h, palette, row.key, press, undefined, isOpen, unnamedSession(row)).children(
    SessionMark(h, palette, {
      state: session.state,
      live: row.live,
      failed: isFailed(session),
      logoUri: logoUriOf(owner.logos, session.agentLogo),
      size: 24,
      ground: isOpen ? palette.line : palette.surface,
    }),
    Main(h).children(
      MarkedTitle(
        h,
        palette,
        roleMarkOf(session),
        row.live,
        Title(
          h,
          palette,
          row.live ? palette.text : palette.offline,
          session.crewMemberName ?? (session.title || session.id),
          session.chief,
        ),
      ),
      Line(h, palette.muted, chatWhere(row.pairing, session, owner.homes.length)),
      LaunchLine(h, palette, session.launch),
    ),
    row.live && session.waitingSince !== null
      ? h.text
          .style({ fontSize: 12, color: palette.muted })
          .children(waitedFor(session.waitingSince, owner.now))
      : null,
    Icon(h, 'chevron', 16, palette.muted),
  )
}

const SessionEntry = (
  h: H,
  owner: OwnerModel,
  palette: Palette,
  row: SessionRow,
  place: ListPlace,
  title?: string,
) => {
  const { session } = row
  if (session.kind === 'chat') return ChatEntry(h, owner, row, place)
  const failed = launchFailed(session)
  const color = !row.live
    ? palette.offline
    : failed
      ? palette.error
      : session.state === 'waiting'
        ? palette.waiting
        : session.state === 'needs_approval'
          ? palette.approval
          : session.state === 'working'
            ? palette.working
            : palette.muted
  const press = AppMessage.PressedSession({ pairingId: row.pairing.id, sessionId: session.id })
  return Row(
    h,
    palette,
    row.key,
    press,
    undefined,
    opensBeside(press, place),
    title === undefined ? unnamedSession(row) : null,
  ).children(
    Main(h).children(
      MarkedTitle(
        h,
        palette,
        roleMarkOf(session),
        row.live,
        Title(
          h,
          palette,
          row.live ? palette.text : palette.offline,
          title ?? (session.title || session.id),
          session.chief,
        ),
      ),
      Line(h, palette.muted, `${session.agent} · ${where(row.pairing, session.host)}`),
      LaunchLine(h, palette, session.launch),
    ),
    Side(h).children(
      Badge(
        h,
        palette,
        !row.live ? 'offline' : failed ? 'failed' : stateLabel[session.state],
        color,
        row.live && color !== palette.muted,
      ),
      row.live && session.waitingSince !== null
        ? h.text
            .style({ fontSize: 12, color: palette.muted })
            .children(waitedFor(session.waitingSince, owner.now))
        : null,
    ),
  )
}

const AgentMarks = (h: H, palette: ChatPalette, { row, asks }: AgentPlace) => {
  const isApproval = row.session.state === 'needs_approval'
  return h.view
    .prop('testID', 'queue-marks')
    .style({ flexDirection: 'row', alignItems: 'center', gap: 5, minHeight: 9 })
    .children(
      ...asks.map((ask) => {
        const mark = markOf(ask)
        return Dot(h, colorOf(palette, mark), mark)
          .key(ask.id)
          .prop('accessible', true)
          .prop('accessibilityLabel', plainInline(ask.subject))
      }),
      isApproval
        ? Dot(h, palette.approvalFill).key('agent')
        : row.session.turnOwed && asks.length > 0
          ? h.view
              .key('agent')
              .style({ width: 7, height: 7, borderRadius: 3.5, borderWidth: 1.2, borderColor: palette.muted })
          : null,
    )
}

const PlaceRow = (
  h: H,
  palette: ChatPalette,
  key: string,
  press: AppMessage,
  isOpen: boolean,
  sign: ReturnType<typeof AgentMark>,
  title: ReturnType<typeof Title> | ReturnType<typeof MarkedTitle>,
  under: ReadonlyArray<ReturnType<typeof Icon> | ReturnType<typeof ChainMark> | string>,
  age: string,
  marks: ReturnType<typeof AgentMarks> | null,
  stand: Stand,
  unnamed: Reference | null = null,
) =>
  Row(h, palette, key, press, 'queue-place', isOpen, unnamed)
    .style(standStyle(stand))
    .children(
      ...BranchLines(h, palette, stand),
      sign,
      Main(h).children(
        title,
        h.view
          .style({ flexDirection: 'row', alignItems: 'center', gap: 6, marginTop: 2 })
          .children(
            ...under.map((part) =>
              typeof part === 'string'
                ? h.text
                    .prop('numberOfLines', 1)
                    .style({ flexShrink: 1, fontSize: 13, color: palette.muted })
                    .children(part)
                : part,
            ),
          ),
      ),
      h.view
        .style({ alignItems: 'flex-end', gap: 7 })
        .children(
          h.text.style({ fontSize: 12, color: palette.muted, fontVariant: ['tabular-nums'] }).children(age),
          marks,
        ),
      Icon(h, 'chevron', 16, palette.muted),
    )

const AgentEntry = (
  h: H,
  palette: ChatPalette,
  owner: OwnerModel,
  place: AgentPlace,
  { startedBy }: QueueRow,
  stand: Stand,
  list: ListPlace,
) => {
  const { row, needs } = place
  const { session, pairing, live } = row
  const home = owner.homes.find((candidate) => candidate.pairing.id === pairing.id)
  const chained = home !== undefined && showsChain(home, session)
  const stop = stopAt(place)
  const openAgent = AppMessage.PressedSession({ pairingId: pairing.id, sessionId: session.id })
  const press =
    stop.askId === null
      ? openAgent
      : askRowOf(owner, pairing.id, stop.askId)?.botChat
        ? AppMessage.PressedSession({ pairingId: pairing.id, sessionId: session.id, ask: stop.askId })
        : AppMessage.PressedAsk({ pairingId: pairing.id, askId: stop.askId })
  const isOpen =
    opensBeside(openAgent, list) ||
    place.asks.some((ask) =>
      opensBeside(AppMessage.PressedAsk({ pairingId: pairing.id, askId: ask.id }), list),
    )
  const ground = isOpen ? palette.line : palette.surface
  const state =
    session.launch !== null
      ? launchText(session.launch)
      : session.state === 'waiting' || session.state === 'idle'
        ? null
        : stateLabel[session.state]
  const unnamed = unnamedSession(row)
  const title = Title(
    h,
    palette,
    live ? palette.text : palette.offline,
    session.crewMemberName ?? (session.title || session.id),
    session.chief,
  )
  const kind = Icon(h, session.kind === 'chat' ? 'chat' : 'execute', 13, palette.muted)
  const role = chained ? session.delegationRole : null
  const under = [
    role?.name,
    startedBy === null ? null : `from ${startedBy}`,
    live ? state : null,
    chatWhere(pairing, session, owner.homes.length),
  ]
  const entry = PlaceRow(
    h,
    palette,
    place.key,
    press,
    isOpen,
    AgentMark(h, palette, owner, session, live, 24, ground),
    chained ? title.prop('numberOfLines', 2) : MarkedTitle(h, palette, roleMarkOf(session), live, title),
    [
      chained && (role !== null || session.startedBy !== null)
        ? ChainMark(h, palette, home, session, live)
        : kind,
      under.filter(Boolean).join(' · '),
    ],
    waitedFor(needs.since, owner.now),
    AgentMarks(h, palette, place),
    stand,
    unnamed,
  )
  return chained && unnamed === null ? chainAction(entry, home, session) : entry
}

const LoneAskEntry = (
  h: H,
  palette: ChatPalette,
  owner: OwnerModel,
  place: AskPlace,
  stand: Stand,
  list: ListPlace,
) => {
  const { ask, pairing } = place
  const press = AppMessage.PressedAsk({ pairingId: pairing.id, askId: ask.id })
  const mark = markOf(ask)
  return PlaceRow(
    h,
    palette,
    place.key,
    press,
    opensBeside(press, list),
    h.view
      .style({ width: 24, height: 24, alignItems: 'center', justifyContent: 'center' })
      .children(Shape(h, mark, 10).style({ backgroundColor: colorOf(palette, mark) })),
    Title(h, palette, palette.text, plainInline(ask.subject), false),
    [['no agent', ask.seedTitle ?? ask.routine].filter(Boolean).join(' · ')],
    waitedFor(ask.createdAt, owner.now),
    null,
    stand,
  )
}

const QueueEntries = (h: H, owner: OwnerModel, rows: ReadonlyArray<QueueRow>, list: ListPlace) => {
  const palette = owner.dark ? chatDark : chatLight
  const step = stepOf(rows)
  return rows.map((row, index) => {
    const { shown } = row
    const stand = standOf(rows, index, step)
    if (shown.kind === 'agent') return AgentEntry(h, palette, owner, shown, row, stand, list)
    if (shown.kind === 'ask') return LoneAskEntry(h, palette, owner, shown, stand, list)
    const press = AppMessage.PressedSession(
      shown.kind === 'open'
        ? { pairingId: shown.row.pairing.id, sessionId: shown.row.session.id }
        : { pairingId: shown.pairing.id, sessionId: shown.agent.id },
    )
    return TreeAgentRow(h, palette, owner, { ...row, shown }, stand, opensBeside(press, list), press)
  })
}

const FoldButton = (h: H, owner: OwnerModel, palette: Palette) => {
  const homes = foldingHomes(owner)
  const [home] = homes
  if (home === undefined) return null
  const folds = homes.every(({ queueFolds }) => queueFolds)
  return QuietButton(
    h,
    palette,
    folds ? 'Expand' : 'Fold',
    homes.length > 1
      ? AppMessage.PressedChooseFold()
      : AppMessage.PressedFold({ pairingId: home.pairing.id, fold: !folds }),
    homes.every(
      ({ status, pairing }) => status !== 'online' || owner.folding[pairing.id]?.status === 'sending',
    ),
  )
}

const FoldNote = (h: H, owner: OwnerModel, palette: Palette) => {
  const failed = foldingHomes(owner).flatMap(({ pairing }) => {
    const folding = owner.folding[pairing.id]
    return folding?.status === 'failed' ? [folding.message] : []
  })
  return failed.length === 0 ? null : Alert(h, palette, failed.join('\n'))
}

const BetweenSessionsEntry = (
  h: H,
  palette: Palette,
  row: BetweenSessionsRow,
  start: CrewStart | undefined,
) => {
  const starting = start?.status === 'starting'
  const tappable = row.live && !starting
  return Row(
    h,
    palette,
    row.key,
    tappable
      ? AppMessage.PressedMemberBetweenSessions({
          pairingId: row.pairing.id,
          crewMember: row.member.crewMember,
        })
      : undefined,
  ).children(
    Main(h).children(
      MarkedTitle(
        h,
        palette,
        roleMark({ icon: row.member.icon, png: row.member.iconPng }, null),
        row.live,
        Title(h, palette, row.live ? palette.muted : palette.offline, row.member.name, row.member.chief),
      ),
      Line(h, palette.muted, where(row.pairing)),
      row.live && start?.status === 'refused' ? Line(h, palette.error, start.message) : null,
    ),
    Side(h).children(
      Badge(
        h,
        palette,
        !row.live ? 'offline' : starting ? 'starting…' : 'between sessions',
        palette.muted,
        false,
      ),
    ),
  )
}

const HomeEntry = (h: H, palette: Palette, row: HomeRow, forget: Forget | undefined) =>
  Row(h, palette, row.key, undefined).children(
    Main(h).children(
      Title(h, palette, palette.offline, where(row.pairing), false),
      row.reason ? Line(h, palette.muted, row.reason) : null,
      ForgetWarning(h, palette, forget),
    ),
    Side(h).children(
      Badge(
        h,
        palette,
        homeStatusLabel[row.status],
        row.status === 'unreachable' || row.status === 'closed' ? palette.error : palette.offline,
        false,
      ),
      ForgetButtons(h, palette, row.pairing.id, forget),
    ),
  )

const waitsOf = (owner: OwnerModel) =>
  waitSections(
    owner.homes.map((home) => ({
      pairing: home.pairing,
      live: home.status === 'online',
      garden: home.garden,
    })),
    owner.now,
  )

/** The homes whose asks are a list of their own, because their queue does not hold them. */
const listingAsks = (owner: OwnerModel) => owner.homes.filter((home) => !home.queueHoldsAsks)

const QueueBody = (h: H, owner: OwnerModel, palette: Palette, place: ListPlace) => {
  if (!owner.loaded) return h.view
  if (owner.homes.length === 0) return PairHint(h, owner, palette)
  const places = queuePlaces(owner.homes)
  const rows = queueRows(owner.homes)
  const queue = buildQueue(owner.homes, sessionsInRows(rows))
  const asks = askRows(listingAsks(owner))
  const waits = waitsOf(owner)
  const sessions = (rows: ReadonlyArray<SessionRow>) =>
    rows.map((row) => SessionEntry(h, owner, palette, row, place))
  const entries =
    places.length +
    queue.bots.length +
    queue.crew.length +
    asks.length +
    queue.waiting.length +
    queue.working.length +
    queue.rest.length +
    waits.open.length +
    waits.ended.length +
    queue.offline.length
  const nothing = entries === 0 && owner.homes.every((home) => home.listed)
  return h.view.children(
    nothing ? Empty(h, palette, 'No agents yet.') : null,
    Section(h, palette, 'Queue', QueueEntries(h, owner, rows, place), {
      count: places.length,
      action: FoldButton(h, owner, palette),
      note: FoldNote(h, owner, palette),
    }),
    Section(
      h,
      palette,
      'Bots',
      queue.bots.map((row) => BotEntry(h, owner, row, place, LaunchLine(h, palette, row.session.launch))),
    ),
    Section(
      h,
      palette,
      'Crew',
      queue.crew.map((row) =>
        row.kind === 'betweenSessions'
          ? BetweenSessionsEntry(h, palette, row, owner.crewStarts[row.key])
          : SessionEntry(
              h,
              owner,
              palette,
              row,
              place,
              (row.session.crewMemberName ?? row.session.title) || undefined,
            ),
      ),
    ),
    Section(
      h,
      palette,
      'Asks',
      asks.map((row) => AskEntry(h, palette, row, waitedFor(row.ask.createdAt, owner.now), place)),
    ),
    Section(h, palette, 'Your turn', sessions(queue.waiting)),
    Section(h, palette, 'Working', sessions(queue.working)),
    Section(h, palette, 'Other agents', sessions(queue.rest)),
    Section(
      h,
      palette,
      'Waiting',
      waits.open.map((row) => OpenWaitEntry(h, palette, row, owner.waitRequests[row.key], owner.now, place)),
    ),
    Section(
      h,
      palette,
      'Ended today',
      waits.ended.map((row) => EndedWaitEntry(h, palette, row, owner.now, waitedAgo, place)),
    ),
    Section(
      h,
      palette,
      'Offline',
      queue.offline.map((row) =>
        row.kind === 'home'
          ? HomeEntry(h, palette, row, owner.forgets[row.pairing.id])
          : SessionEntry(h, owner, palette, row, place),
      ),
    ),
  )
}

const waitingCount = (owner: OwnerModel) => {
  const homes = listingAsks(owner)
  return placesWaiting(queuePlaces(owner.homes)) + waitingAgents(buildQueue(homes)) + askRows(homes).length
}

export const Queue = Native.component({
  name: 'Queue',
  props: Schema.Struct({ place: ListPlace }),
  model: Schema.Null,
  message: AppMessage,
  reads: { owner: Owner },
}).make({
  init: () => null,
  update: ($, message) => {
    const go = listNavigationOf(message, $.props.place)
    return go ? $.run(go) : isOwnerMessage(message) ? $.send(Owner, message) : $.model
  },
  view: (h) => {
    const owner = h.reads.owner
    const palette = paletteOf(owner)
    const waiting = waitingCount(owner)
    return Page(
      h,
      owner,
      {
        title: 'Queue',
        ...(waiting > 0 ? { note: { text: `${waiting} waiting`, color: palette.waiting } } : {}),
      },
      pageScroll(h).children(
        PushNotes(h, owner, palette),
        UnsentComments(h, owner, palette, owner.homes, ({ notebook }) => notebook === undefined),
        QueueBody(h, owner, palette, h.props.place),
      ),
    )
  },
})
