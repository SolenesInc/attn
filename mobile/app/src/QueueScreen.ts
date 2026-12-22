import * as Native from '@effect/ui-native/Native'
import { waitSections } from 'attn-phone-core/garden/wait'
import { sidebarScreen } from 'attn-phone-core/moduleData'
import {
  buildQueue,
  waitingAgents,
  type BetweenSessionsRow,
  type HomeRow,
  type QueueSession,
  type SessionLaunch,
  type SessionRow,
} from 'attn-phone-core/queue'
import { Schema } from 'effect'
import { AskEntry } from './AskScreen'
import { EndedWaitEntry, OpenWaitEntry } from './GardenScreen'
import { AppMessage, isOwnerMessage, type CrewStart, type Forget, type OwnerModel } from './model'
import { Owner, askRows } from './Owner'
import { navigationOf } from './routes'
import { Page, PairHint, PushNotes, pageScroll, paletteOf } from './Page'
import { ForgetButtons, ForgetWarning } from './PairingsScreen'
import { Icon, StateMark, chatWhere } from './chat/Marks'
import { showsChats } from './chat/shows.generated'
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

const ChatEntry = (h: H, owner: OwnerModel, row: SessionRow) => {
  const { session } = row
  const palette = owner.dark ? chatDark : chatLight
  return Row(
    h,
    palette,
    row.key,
    AppMessage.PressedSession({ pairingId: row.pairing.id, sessionId: session.id }),
  ).children(
    StateMark(h, palette, row.key, session.state, row.live),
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

const SessionEntry = (h: H, owner: OwnerModel, palette: Palette, row: SessionRow, title?: string) => {
  const { session } = row
  if (showsChats && session.kind === 'chat') return ChatEntry(h, owner, row)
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
  return Row(
    h,
    palette,
    row.key,
    AppMessage.PressedSession({ pairingId: row.pairing.id, sessionId: session.id }),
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

const ModuleEntries = (h: H, owner: OwnerModel, palette: Palette) =>
  owner.os !== 'ios'
    ? null
    : Section(
        h,
        palette,
        'Module screens',
        owner.homes.flatMap((home) => {
          const shown = home.status === 'online' ? sidebarScreen(home.modules, home.attnData) : null
          return shown === null
            ? []
            : [
                Row(
                  h,
                  palette,
                  `module:${home.pairing.id}`,
                  AppMessage.PressedModule({ pairingId: home.pairing.id }),
                  'module-entry',
                ).children(
                  Main(h).children(
                    Title(h, palette, palette.text, shown.screen.name, false),
                    Line(h, palette.muted, where(home.pairing)),
                  ),
                ),
              ]
        }),
      )

const QueueBody = (h: H, owner: OwnerModel, palette: Palette) => {
  if (!owner.loaded) return h.view
  if (owner.homes.length === 0) return PairHint(h, owner, palette)
  const queue = buildQueue(owner.homes)
  const asks = askRows(owner.homes)
  const waits = waitsOf(owner)
  const sessions = (rows: ReadonlyArray<SessionRow>) =>
    rows.map((row) => SessionEntry(h, owner, palette, row))
  const entries =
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
    ModuleEntries(h, owner, palette),
    nothing ? Empty(h, palette, 'No agents yet.') : null,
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
              row.session.crewMemberName ?? row.session.title ?? row.session.id,
            ),
      ),
    ),
    Section(
      h,
      palette,
      'Asks',
      asks.map((row) => AskEntry(h, palette, row, waitedFor(row.ask.createdAt, owner.now))),
    ),
    Section(h, palette, 'Your turn', sessions(queue.waiting)),
    Section(h, palette, 'Working', sessions(queue.working)),
    Section(h, palette, 'Other agents', sessions(queue.rest)),
    Section(
      h,
      palette,
      'Waiting',
      waits.open.map((row) => OpenWaitEntry(h, palette, row, owner.waitRequests[row.key], owner.now)),
    ),
    Section(
      h,
      palette,
      'Ended today',
      waits.ended.map((row) => EndedWaitEntry(h, palette, row, owner.now, waitedAgo)),
    ),
    Section(
      h,
      palette,
      'Offline',
      queue.offline.map((row) =>
        row.kind === 'home'
          ? HomeEntry(h, palette, row, owner.forgets[row.pairing.id])
          : SessionEntry(h, owner, palette, row),
      ),
    ),
  )
}

const waitingCount = (owner: OwnerModel) =>
  waitingAgents(buildQueue(owner.homes)) + askRows(owner.homes).length

export const Queue = Native.component({
  name: 'Queue',
  model: Schema.Null,
  message: AppMessage,
  reads: { owner: Owner },
}).make({
  init: () => null,
  update: ($, message) => {
    const go = navigationOf(message)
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
      pageScroll(h).children(PushNotes(h, owner, palette), QueueBody(h, owner, palette)),
    )
  },
})
