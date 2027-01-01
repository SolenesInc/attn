import * as Native from '@effect/ui-native/Native'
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
import { Schema } from 'effect'
import { AskEntry } from './AskScreen'
import { BotEntry } from './Bots'
import { EndedWaitEntry, OpenWaitEntry } from './GardenScreen'
import { AppMessage, isOwnerMessage, type CrewStart, type Forget, type OwnerModel } from './model'
import type { Reference } from './Reference'
import { Owner, askRows } from './Owner'
import { UnsentComments } from './CommentBar'
import { ListPlace, listNavigationOf, opensBeside } from './routes'
import { Page, PairHint, PushNotes, pageScroll, paletteOf } from './Page'
import { ForgetButtons, ForgetWarning } from './PairingsScreen'
import { Icon, SessionMark, chatWhere, logoUriOf } from './chat/Marks'
import { roleMark, RoleMarkView, type RoleMark } from './RoleMark'
import {
  Badge,
  Empty,
  Line,
  Main,
  Row,
  Section,
  Side,
  Title,
  chatDark,
  chatLight,
  waitedFor,
  where,
  type H,
  type Palette,
} from './ui'

export const stateLabel: Record<QueueSession['state'], string> = {
  waiting: 'waiting',
  needs_approval: 'needs approval',
  working: 'working',
  idle: 'idle',
  scheduled: 'scheduled',
  launching: 'launching',
  recoverable: 'recoverable',
  unknown: 'unknown',
}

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

const QueueBody = (h: H, owner: OwnerModel, palette: Palette, place: ListPlace) => {
  if (!owner.loaded) return h.view
  if (owner.homes.length === 0) return PairHint(h, owner, palette)
  const queue = buildQueue(owner.homes)
  const asks = askRows(owner.homes)
  const waits = waitsOf(owner)
  const sessions = (rows: ReadonlyArray<SessionRow>) =>
    rows.map((row) => SessionEntry(h, owner, palette, row, place))
  const entries =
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

const waitingCount = (owner: OwnerModel) =>
  waitingAgents(buildQueue(owner.homes)) + askRows(owner.homes).length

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
