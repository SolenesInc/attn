import { Pressable, VirtualList } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Command from '@effect/ui/Command'
import { sha256 } from '@noble/hashes/sha2.js'
import { bytesToHex } from '@noble/hashes/utils.js'
import { marshalAttnDocCanonical, parseAttnDocTolerant } from 'attn-phone-core/attndoc/codec'
import { applyBlockOps } from 'attn-phone-core/attndoc/ot'
import {
  Verb,
  fromHomeGatewayDetail,
  gardenSections,
  loadChunkedSeedBody,
  verbSpecs,
  type GardenSeed,
  type PlotProgress,
  type SeedDetail,
} from 'attn-phone-core/garden/seed'
import { verbsFor } from 'attn-phone-core/garden/verbs'
import {
  conditionText,
  endedText,
  untilText,
  waitKey,
  waiterName,
  wakesText,
  type SeedWait,
  type WaitRequest,
  type WaitRow,
} from 'attn-phone-core/garden/wait'
import type { Pairing } from 'attn-phone-core/pairing'
import { homeGardenApi } from 'attn-phone-core/link'
import { joinedIds } from 'attn-phone-core/mentions'
import type { LinkStatus } from 'attn-phone-core/queue'
import { Effect, Schema } from 'effect'
import { AttnDoc, parsedSeedAttnDoc, type AttnDocContext } from './AttnDoc'
import { Markdown, plainContext, pressLink, type MarkdownContext } from './Markdown'
import { idsInText, mentionedIn, mentionsShown, wordsShown } from './mentions'
import {
  AppMessage,
  MoveDraft,
  SeedPage,
  TodoToggleState,
  type NoteDraft,
  type SeedVisuals,
  Zoom,
  isOwnerMessage,
  type OwnerModel,
} from './model'
import { PlainId, copyAction, holdOf, type Reference } from './Reference'
import { Owner, SeedResult, emptyNote, replyFailure, seedKey, seedResultMessage } from './Owner'
import {
  Page,
  PairHint,
  PushNotes,
  ZoomView,
  diagramShown,
  pageScroll,
  paletteOf,
  zoomAfter,
  zoomWidths,
} from './Page'
import { keepsPlace } from './readingPlace'
import { AppRoute, ListPlace, listNavigationOf, mounted, navigationOf, opensBeside } from './routes'
import { ReviewButton } from './planReviews'
import { Phone } from './Phone'
import {
  Alert,
  Badge,
  Chevron,
  Field,
  Line,
  Main,
  PrimaryButton,
  QuietButton,
  Row,
  Section,
  Side,
  Title,
  waitedFor,
  where,
  type Content,
  type H,
  type Palette,
  type Scroll,
} from './ui'

export type GardenHome = {
  readonly pairing: Pairing
  readonly seeds: ReadonlyArray<GardenSeed> | null
  readonly status: LinkStatus
  readonly reason: string
  readonly tooOld: boolean
}

export type OpenSeed = {
  readonly pairing: Pairing
  readonly live: boolean
  readonly dark: boolean
  readonly gardenSeeds: ReadonlyArray<GardenSeed>
  readonly page: SeedPage
  readonly note: NoteDraft
  readonly move: MoveDraft | null
  readonly toggledBlocks: Readonly<Record<string, boolean>>
  readonly todoToggle: TodoToggleState
  readonly waitRequest: WaitRequest | undefined
  readonly now: number
  readonly review: Content
}

const statusLabel: Record<GardenSeed['status'], string> = {
  planted: 'planted',
  growing: 'growing',
  parked: 'parked',
  harvested: 'harvested',
  withered: 'withered',
  unknown: 'unknown',
}

export const progressText = (progress: PlotProgress): string =>
  [
    `${progress.done}/${progress.total} done`,
    progress.growing ? `${progress.growing} growing` : '',
    progress.ready ? `${progress.ready} ready` : '',
    progress.blocked ? `${progress.blocked} blocked` : '',
    progress.parked ? `${progress.parked} parked` : '',
    progress.withered ? `${progress.withered} withered` : '',
  ]
    .filter(Boolean)
    .join(' · ')

const seedLine = (seed: GardenSeed, plotTitle: string | null): string =>
  [
    seed.progress ? progressText(seed.progress) : '',
    seed.status === 'growing' && seed.tender ? seed.tender : '',
    seed.status === 'planted' && !seed.ready && seed.waitsFor.length > 0
      ? `waits for ${seed.waitsFor.length}`
      : '',
    seed.status === 'harvested' || seed.status === 'withered' ? (seed.reason ?? '') : '',
    plotTitle ?? '',
  ]
    .filter(Boolean)
    .join(' · ')

const SeedEntry = (
  h: H,
  palette: Palette,
  key: string,
  seed: GardenSeed,
  line: string,
  current: boolean,
  pairingId: string,
  place?: ListPlace,
) => {
  const press = AppMessage.PressedSeed({ pairingId, seedId: seed.id })
  const checks = seed.checks ? `✓${seed.checks.confirmed}/${seed.checks.total}` : ''
  return Row(h, palette, key, press, 'seed-entry', opensBeside(press, place))
    .prop('accessibilityLabel', seed.title)
    .prop('accessibilityValue', { text: [line, statusLabel[seed.status], checks].filter(Boolean).join(', ') })
    .children(
      Main(h).children(
        Title(h, palette, current ? palette.text : palette.offline, seed.title, false),
        line ? Line(h, palette.muted, line) : null,
      ),
      Side(h).children(
        Badge(h, palette, statusLabel[seed.status], palette.muted, false),
        checks ? h.text.style({ fontSize: 12, color: palette.muted }).children(checks) : null,
      ),
      Chevron(h, palette),
    )
}

const isCurrent = (home: GardenHome) => home.status === 'online' && home.seeds !== null

const staleLabel: Record<LinkStatus, string> = {
  online: 'loading',
  connecting: 'connecting',
  home_offline: 'offline',
  unreachable: 'unreachable',
  closed: 'not allowed',
}

const unavailableText = (home: GardenHome): string => {
  const name = where(home.pairing)
  const status = {
    online: `Loading the Garden from ${name}…`,
    connecting: `Connecting to ${name}…`,
    home_offline: `${name} is offline.`,
    unreachable: `Can’t reach ${name}.`,
    closed: [`${name} closed the connection.`, home.reason].filter(Boolean).join(' '),
  }[home.status]
  return home.seeds && home.seeds.length > 0 ? `${status} Its seeds are as of the last connection.` : status
}

const homeNotice = (
  home: GardenHome,
): { readonly key: string; readonly text: string; readonly alarm: boolean } | null =>
  home.tooOld
    ? {
        key: `old/${home.pairing.id}`,
        text: `attn on ${where(home.pairing)} is too old to show the Garden. Update it to the latest attn.`,
        alarm: false,
      }
    : isCurrent(home)
      ? null
      : {
          key: `away/${home.pairing.id}`,
          text: unavailableText(home),
          alarm: home.status !== 'online' && home.status !== 'connecting',
        }

type GardenItem =
  | { readonly kind: 'notice'; readonly key: string; readonly text: string; readonly alarm: boolean }
  | { readonly kind: 'empty'; readonly key: string }
  | { readonly kind: 'heading'; readonly key: string; readonly title: string; readonly count: number }
  | {
      readonly kind: 'seed'
      readonly key: string
      readonly pairingId: string
      readonly current: boolean
      readonly seed: GardenSeed
      readonly line: string
      readonly first: boolean
      readonly last: boolean
    }

const sectionTitles = [
  ['plots', 'Plots'],
  ['growing', 'Growing'],
  ['ready', 'Ready'],
  ['blocked', 'Blocked'],
  ['parked', 'Parked'],
  ['closed', 'Closed today'],
] as const

const gardenItems = (homes: ReadonlyArray<GardenHome>): ReadonlyArray<GardenItem> => {
  const many = homes.length > 1
  const perHome = homes.map((home) => {
    const seeds = home.seeds ?? []
    return {
      home,
      titles: new Map(seeds.map((seed) => [seed.id, seed.title])),
      sections: gardenSections(seeds),
    }
  })
  const notices = homes.flatMap((home): ReadonlyArray<GardenItem> => {
    const notice = homeNotice(home)
    return notice ? [{ kind: 'notice', ...notice }] : []
  })
  const shown = homes.some((home) => (home.seeds ?? []).length > 0)
  const known = homes.every((home) => home.seeds !== null || home.tooOld)
  const sections = sectionTitles.flatMap(([section, title]): ReadonlyArray<GardenItem> => {
    const rows = perHome.flatMap(({ home, titles, sections }) =>
      sections[section].map((seed) => {
        const current = isCurrent(home)
        const line = [
          seedLine(seed, seed.plotId ? (titles.get(seed.plotId) ?? null) : null),
          many || !current ? where(home.pairing) : '',
          current ? '' : staleLabel[home.status],
        ]
          .filter(Boolean)
          .join(' · ')
        return { home, current, seed, line }
      }),
    )
    return rows.length === 0
      ? []
      : [
          { kind: 'heading', key: `heading/${title}`, title, count: rows.length },
          ...rows.map(({ home, current, seed, line }, index): GardenItem => ({
            kind: 'seed',
            key: `${home.pairing.id}/${seed.id}`,
            pairingId: home.pairing.id,
            current,
            seed,
            line,
            first: index === 0,
            last: index === rows.length - 1,
          })),
        ]
  })
  return [...notices, ...(shown || !known ? [] : [{ kind: 'empty', key: 'empty' } as const]), ...sections]
}

const GardenItemView = (h: H, palette: Palette, item: GardenItem, place: ListPlace) => {
  switch (item.kind) {
    case 'notice':
      return h.view
        .key(item.key)
        .style({ paddingTop: 8 })
        .children(Line(h, item.alarm ? palette.error : palette.muted, item.text))
    case 'empty':
      return h.view
        .key(item.key)
        .children(
          h.text
            .style({ fontSize: 15, color: palette.muted, textAlign: 'center', paddingVertical: 32 })
            .children('Nothing is planted.'),
        )
    case 'heading':
      return h.view
        .key(item.key)
        .style({ paddingTop: 26, paddingBottom: 6 })
        .children(
          h.text
            .prop('accessibilityRole', 'header')
            .style({
              marginHorizontal: 4,
              fontSize: 13,
              fontWeight: '600',
              letterSpacing: 0.5,
              color: palette.muted,
            })
            .children(`${item.title.toUpperCase()} · ${item.count}`),
        )
    case 'seed':
      return h.view
        .key(item.key)
        .style({
          backgroundColor: palette.surface,
          overflow: 'hidden',
          borderTopLeftRadius: item.first ? 12 : 0,
          borderTopRightRadius: item.first ? 12 : 0,
          borderBottomLeftRadius: item.last ? 12 : 0,
          borderBottomRightRadius: item.last ? 12 : 0,
        })
        .children(SeedEntry(h, palette, item.key, item.seed, item.line, item.current, item.pairingId, place))
  }
}

// An iPhone 17 Pro shows a heading and about 10 rows of 60 to 75 points
// (measured in the Simulator on a 616-seed garden); a Pro Max shows about 13.
const rowsBeforeLayout = 20
const rowSize = 68

export const GardenList = (
  h: H,
  palette: Palette,
  homes: ReadonlyArray<GardenHome>,
  scroll: Scroll,
  header: Content,
  place: ListPlace,
) => {
  const items = gardenItems(homes)
  return VirtualList(h, {
    props: { keys: items.map((item) => item.key), itemSize: rowSize, initialCount: rowsBeforeLayout },
    view: (list) =>
      list
        .list(scroll)
        .children(
          header,
          ...list.items.map((index) =>
            list.item({ element: GardenItemView(h, palette, items[index]!, place), index }),
          ),
        ),
  })
}

const checkMark: Record<SeedDetail['checks'][number]['state'], string> = {
  open: '○',
  reported: '◐',
  confirmed: '●',
  rejected: '✕',
  unknown: '?',
}

const MoveForm = (h: H, palette: Palette, move: MoveDraft, seed: GardenSeed, live: boolean) => {
  const spec = verbSpecs[move.verb]
  return h.view
    .prop('testID', 'move-form')
    .style({ gap: 8 })
    .children(
      h.text.style({ fontSize: 15, fontWeight: '600', color: palette.text }).children(spec.prompt),
      Field(h, palette, {
        label: spec.prompt,
        placeholder: '',
        value: move.text,
        disabled: move.sending,
        lines: 3,
        onInput: (value) => AppMessage.UpdatedMoveText({ value }),
      }),
      seed.claimed && seed.tender
        ? Line(
            h,
            palette.muted,
            `${seed.tender} tends this seed; ${spec.label.toLowerCase()} moves it anyway.`,
          )
        : null,
      move.error ? Alert(h, palette, move.error) : null,
      h.view.style({ flexDirection: 'row', alignItems: 'center', gap: 16 }).children(
        QuietButton(h, palette, 'Cancel', AppMessage.PressedCancelMove(), move.sending),
        PrimaryButton(
          h,
          palette,
          move.sending ? `${spec.label}ing…` : spec.label,
          AppMessage.PressedConfirmMove(),
          move.sending || !live || move.text.trim() === '',
        )
          .prop('testID', 'move-confirm')
          .style({ flex: 1 }),
      ),
    )
}

const SubHeading = (h: H, palette: Palette, text: string) =>
  h.text
    .prop('accessibilityRole', 'header')
    .style({ marginTop: 8, fontSize: 13, fontWeight: '600', letterSpacing: 0.5, color: palette.muted })
    .children(text.toUpperCase())

export const SeedScreen = (
  h: H,
  palette: Palette,
  context: MarkdownContext,
  open: OpenSeed,
  age: (since: number, now: number) => string,
) => {
  const { page } = open
  if (page.status === 'loading')
    return Line(h, palette.muted, 'Loading…').style({ textAlign: 'center', paddingTop: 32 })
  if (page.status === 'failed') {
    return h.view
      .style({ gap: 16, paddingTop: 24 })
      .children(
        Alert(h, palette, page.message),
        PrimaryButton(h, palette, 'Try again', AppMessage.PressedReloadSeed(), false),
      )
  }
  const { detail } = page
  const { seed } = detail
  const seeded = { pairingId: open.pairing.id, seedId: seed.id }
  const status = [
    statusLabel[seed.status],
    seed.claimed && seed.tender ? `tended by ${seed.tender}` : '',
    seed.status === 'planted' && seed.waitsFor.length > 0 ? `waits for ${seed.waitsFor.join(', ')}` : '',
    where(open.pairing),
  ]
    .filter(Boolean)
    .join(' · ')
  const attnDocContext: AttnDocContext = {
    palette,
    dark: open.dark,
    pairingId: open.pairing.id,
    profileId: open.pairing.profileId,
    live: open.live,
    canToggleTodo: detail.bodyDocSha256 !== null,
    seeds: open.gardenSeeds,
    diagram: context.diagram,
    mention: context.mention,
    mentions: context.mentions,
    press: context.press,
    toggleOpen: (blockId, defaultCollapsed) => open.toggledBlocks[blockId] ?? !defaultCollapsed,
    optimisticTodo: (blockId) => (open.todoToggle.blockId === blockId ? open.todoToggle.checked : null),
    togglingTodo: open.todoToggle.blockId !== null,
  }
  const bodyTooLargeNotice = (tooLarge: { readonly bytes: number; readonly limit: number }) =>
    Alert(
      h,
      palette,
      `This seed's body holds ${Math.ceil(tooLarge.bytes / 1024)} KiB, more than the ${Math.floor(tooLarge.limit / 1024)} KiB one phone message carries. Read it on your computer.`,
    )
  return h.view
    .prop('testID', 'seed-screen')
    .style({ gap: 12, paddingTop: 4 })
    .children(
      h.text
        .prop('accessibilityRole', 'header')
        .style({ fontSize: 22, fontWeight: '700', color: palette.text })
        .children(seed.title),
      PlainId(h, { kind: 'seed', id: seed.id }, Line(h, palette.muted, `${seed.slug} · ${seed.id}`)),
      h.text.style({ fontSize: 14, fontWeight: '600', color: palette.text }).children(status),
      seed.reason ? h.text.style({ fontSize: 15, color: palette.text }).children(seed.reason) : null,
      open.live
        ? null
        : Line(
            h,
            palette.muted,
            `${open.pairing.homeName} is not connected; this is the last copy the phone read.`,
          ),
      SeedWaitCard(h, palette, open.pairing.id, seed, open.live, open.waitRequest, open.now, age),
      open.move
        ? MoveForm(h, palette, open.move, seed, open.live)
        : h.view
            .style({ flexDirection: 'row', flexWrap: 'wrap', gap: 16 })
            .children(
              ...verbsFor(seed).map((verb) =>
                QuietButton(
                  h,
                  palette,
                  verbSpecs[verb].label,
                  AppMessage.PressedMove({ verb }),
                  !open.live,
                ).key(verb),
              ),
            ),
      seed.progress ? Line(h, palette.muted, progressText(seed.progress)) : null,
      Section(
        h,
        palette,
        'Seeds',
        detail.children.map((child) =>
          SeedEntry(h, palette, child.id, child, seedLine(child, null), open.live, open.pairing.id),
        ),
      ),
      open.review,
      open.todoToggle.error ? Alert(h, palette, open.todoToggle.error) : null,
      detail.bodyDocJson !== null
        ? AttnDoc(h, attnDocContext, detail)
        : detail.bodyDocTooLarge
          ? bodyTooLargeNotice(detail.bodyDocTooLarge)
          : detail.bodyTooLarge
            ? bodyTooLargeNotice(detail.bodyTooLarge)
            : Markdown(h, context, detail.body),
      detail.checks.length > 0
        ? h.view.style({ gap: 6 }).children(
            SubHeading(h, palette, `Checks · ${detail.checks.length}`),
            ...detail.checks.map((check) =>
              h.view
                .key(check.id)
                .style({ flexDirection: 'row', gap: 8 })
                .children(
                  h.text
                    .prop('accessibilityLabel', check.state)
                    .style({
                      fontSize: 15,
                      color: check.state === 'rejected' ? palette.error : palette.muted,
                    })
                    .children(checkMark[check.state]),
                  h.text
                    .style({ flex: 1, fontSize: 15, color: palette.text })
                    .children(h.text.style({ fontWeight: '600' }).children(check.id), ` ${check.text}`),
                ),
            ),
          )
        : null,
      SubHeading(
        h,
        palette,
        detail.log.length < detail.logTotal
          ? `Log · newest ${detail.log.length} of ${detail.logTotal}`
          : `Log · ${detail.logTotal}`,
      ),
      Field(h, palette, {
        label: 'Note',
        placeholder: 'Add a note…',
        value: open.note.text,
        disabled: open.note.sending,
        lines: 2,
        onInput: (value) => AppMessage.UpdatedSeedNote({ ...seeded, value }),
      }),
      open.note.error ? Alert(h, palette, open.note.error) : null,
      PrimaryButton(
        h,
        palette,
        open.note.sending ? 'Adding…' : 'Add note',
        AppMessage.PressedAddNote(seeded),
        open.note.sending || !open.live || open.note.text.trim() === '',
      ).prop('testID', 'note-send'),
      ...detail.log.map((entry) =>
        h.view
          .key(entry.id)
          .prop('testID', 'log-entry')
          .style({ gap: 4, paddingVertical: 8, borderTopWidth: 1, borderTopColor: palette.line })
          .children(
            Line(h, palette.muted, [entry.kind, entry.author, age(entry.createdAt, open.now)].join(' · ')),
            Markdown(h, context, entry.body),
          ),
      ),
    )
}

const waitTrouble = (wait: SeedWait): string | null =>
  wait.resumeBlocked !== null
    ? `Resume blocked: ${wait.resumeBlocked}`
    : wait.atRisk !== null
      ? `Wake at risk: ${wait.atRisk}`
      : null

const waitBadge = (wait: SeedWait, live: boolean): string =>
  !live
    ? 'offline'
    : wait.resumeBlocked !== null
      ? 'resume blocked'
      : wait.atRisk !== null
        ? 'at risk'
        : 'waiting'

const WaitControls = (
  h: H,
  palette: Palette,
  pairingId: string,
  seedId: string,
  wait: SeedWait,
  live: boolean,
  request: WaitRequest | undefined,
) => {
  if (!live) return null
  const seeded = { pairingId, seedId }
  const bar = h.view.style({
    flexDirection: 'row',
    flexWrap: 'wrap',
    alignItems: 'center',
    gap: 16,
    marginTop: 6,
  })
  if (request?.status === 'sending')
    return bar.children(Line(h, palette.muted, request.action === 'wake_now' ? 'Waking…' : 'Canceling…'))
  if (request?.status === 'confirming_cancel')
    return bar.children(
      Line(h, palette.muted, 'End the wait without waking anyone?'),
      QuietButton(h, palette, 'Keep waiting', AppMessage.PressedKeepWaiting(seeded)),
      QuietButton(h, palette, 'Cancel wait', AppMessage.PressedConfirmCancelWait(seeded)),
    )
  return bar.children(
    wait.resumeBlocked === null
      ? QuietButton(h, palette, 'Wake now', AppMessage.PressedWakeNow(seeded))
      : null,
    QuietButton(h, palette, 'Cancel', AppMessage.PressedCancelWait(seeded)),
  )
}

const Lines = (h: H, group: string, color: string, texts: ReadonlyArray<string | null | false>) =>
  texts.flatMap((text, index) => (text ? [Line(h, color, text).key(`${group}/${index}`)] : []))

const SeedWaitCard = (
  h: H,
  palette: Palette,
  pairingId: string,
  seed: GardenSeed,
  live: boolean,
  request: WaitRequest | undefined,
  now: number,
  age: (since: number, now: number) => string,
) => {
  const { wait } = seed
  if (!wait) return null
  const card = h.view.prop('testID', 'seed-wait').style({
    backgroundColor: palette.surface,
    borderRadius: 12,
    paddingVertical: 12,
    paddingHorizontal: 14,
    gap: 2,
  })
  if (wait.ended) {
    const endedAge = age(wait.ended.at, now)
    return card.children(
      h.view
        .style({
          flexDirection: 'row',
          alignItems: 'center',
          justifyContent: 'space-between',
          marginBottom: 4,
        })
        .children(
          Badge(h, palette, 'ended', palette.muted, false),
          h.text
            .style({ fontSize: 12, color: palette.muted })
            .children(endedAge === 'now' ? 'just now' : `${endedAge} ago`),
        ),
      Line(h, palette.muted, [endedText[wait.ended.cause], wait.ended.detail].filter(Boolean).join(': ')),
      Line(h, palette.muted, wait.ended.woke ? `Woke ${wait.ended.woke}` : 'Woke nobody'),
    )
  }
  const risky = wait.atRisk !== null || wait.resumeBlocked !== null
  return card.children(
    h.view
      .style({
        flexDirection: 'row',
        alignItems: 'center',
        justifyContent: 'space-between',
        marginBottom: 4,
      })
      .children(
        Badge(
          h,
          palette,
          waitBadge(wait, live),
          live && risky ? palette.error : palette.muted,
          live && risky,
        ),
        h.text.style({ fontSize: 12, color: palette.muted }).children(untilText(wait.deadline, now)),
      ),
    wait.note ? Line(h, palette.text, wait.note) : null,
    ...Lines(h, 'condition', palette.muted, wait.conditions.map(conditionText)),
    Line(h, palette.muted, wakesText(seed, wait)),
    ...Lines(h, 'trouble', palette.error, [waitTrouble(wait)]),
    wait.resumeBlocked !== null ? Line(h, palette.muted, 'Resume or hand over on your computer.') : null,
    ...Lines(h, 'refused', palette.error, [request?.status === 'refused' && request.message]),
    WaitControls(h, palette, pairingId, seed.id, wait, live, request),
  )
}

const unnamedSeed = ({ pairing, seed, wait }: WaitRow): Reference | null =>
  seed.title && waiterName(seed, wait) !== seed.id
    ? null
    : { pairingId: pairing.id, target: { kind: 'seed', id: seed.id } }

export const OpenWaitEntry = (
  h: H,
  palette: Palette,
  row: WaitRow,
  request: WaitRequest | undefined,
  now: number,
  place: ListPlace,
) => {
  const press = AppMessage.PressedSeed({ pairingId: row.pairing.id, seedId: row.seed.id })
  const isOpen = opensBeside(press, place)
  const { seed, wait } = row
  const risky = wait.atRisk !== null || wait.resumeBlocked !== null
  const unnamed = unnamedSeed(row)
  const entry = Pressable(h, {
    onPress: press,
    onLongPress: holdOf(unnamed),
    props: { pressedStyle: { opacity: 0.7 } },
  })
  return h.view
    .key(row.key)
    .prop('testID', 'wait-entry')
    .style({
      paddingVertical: 12,
      paddingHorizontal: 14,
      borderBottomWidth: 1,
      borderBottomColor: palette.line,
      ...(isOpen ? { backgroundColor: palette.line } : {}),
    })
    .children(
      (unnamed === null ? entry : copyAction(entry, unnamed.target))
        .prop('accessibilityRole', 'button')
        .prop('accessibilityState', isOpen ? { selected: true } : {})
        .style({ flexDirection: 'row', alignItems: 'flex-start', gap: 12 })
        .children(
          Main(h).children(
            Title(h, palette, row.live ? palette.text : palette.offline, seed.title || seed.slug, false),
            Line(h, palette.muted, [waiterName(seed, wait), where(row.pairing)].filter(Boolean).join(' · ')),
            wait.note ? Line(h, palette.text, wait.note) : null,
            ...Lines(h, 'condition', palette.muted, wait.conditions.map(conditionText)),
            Line(h, palette.muted, wakesText(seed, wait)),
            ...Lines(h, 'trouble', palette.error, [waitTrouble(wait)]),
            wait.resumeBlocked !== null
              ? Line(h, palette.muted, 'Resume or hand over on your computer.')
              : null,
            ...Lines(h, 'refused', palette.error, [request?.status === 'refused' && request.message]),
          ),
          Side(h).children(
            Badge(
              h,
              palette,
              waitBadge(wait, row.live),
              row.live && risky ? palette.error : palette.muted,
              row.live && risky,
            ),
            h.text.style({ fontSize: 12, color: palette.muted }).children(untilText(wait.deadline, now)),
          ),
        ),
      WaitControls(h, palette, row.pairing.id, seed.id, wait, row.live, request),
    )
}

export const EndedWaitEntry = (
  h: H,
  palette: Palette,
  row: WaitRow,
  now: number,
  ago: (since: number, now: number) => string,
  place: ListPlace,
) => {
  const { seed, wait } = row
  const press = AppMessage.PressedSeed({ pairingId: row.pairing.id, seedId: seed.id })
  const ended = wait.ended!
  return Row(h, palette, row.key, press, 'wait-entry', opensBeside(press, place), unnamedSeed(row)).children(
    Main(h).children(
      Title(h, palette, palette.muted, seed.title || seed.slug, false),
      Line(h, palette.muted, [waiterName(seed, wait), where(row.pairing)].filter(Boolean).join(' · ')),
      Line(h, palette.muted, [endedText[ended.cause], ended.detail].filter(Boolean).join(': ')),
      Line(h, palette.muted, ended.woke ? `Woke ${ended.woke}` : 'Woke nobody'),
    ),
    Side(h).children(
      Badge(h, palette, 'ended', palette.muted, false),
      h.text.style({ fontSize: 12, color: palette.muted }).children(ago(ended.at, now)),
    ),
  )
}

const GardenBody = (
  h: H,
  owner: OwnerModel,
  palette: Palette,
  scroll: Scroll,
  notes: Content,
  place: ListPlace,
) => {
  if (!owner.loaded) return scroll.children(notes)
  if (owner.homes.length === 0) return scroll.children(notes, PairHint(h, owner, palette))
  return GardenList(
    h,
    palette,
    owner.homes.map((home) => ({
      pairing: home.pairing,
      seeds: home.garden,
      status: home.status,
      reason: home.reason,
      tooOld: home.api > 0 && home.api < homeGardenApi,
    })),
    scroll,
    notes,
    place,
  )
}

export const Garden = Native.component({
  name: 'Garden',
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
    return Page(
      h,
      owner,
      { title: 'Garden' },
      GardenBody(h, owner, palette, pageScroll(h), PushNotes(h, owner, palette), h.props.place),
    )
  },
})

export class MoveSeed extends Command.Service<MoveSeed>()('attn/MoveSeed', {
  args: {
    key: Schema.String,
    pairingId: Schema.String,
    seedId: Schema.String,
    verb: Verb,
    text: Schema.String,
  },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ key, pairingId, seedId, verb, text }) =>
        seedResultMessage<AppMessage>(
          SeedResult(pairingId, { cmd: 'seed_move', seed_id: seedId, verb, text }),
          () => AppMessage.SucceededMoveSeed({ key }),
          (message) => AppMessage.FailedMoveSeed({ key, message }),
        ).pipe(Effect.provideService(Phone, phone))
    }),
  )
}

export class ToggleSeedTodo extends Command.Service<ToggleSeedTodo>()('attn/ToggleSeedTodo', {
  args: {
    pairingId: Schema.String,
    seedId: Schema.String,
    blockId: Schema.String,
    checked: Schema.Boolean,
    bodyDocSha256: Schema.String,
  },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, seedId, blockId, checked, bodyDocSha256 }) =>
        phone
          .request(pairingId, {
            cmd: 'seed_block_toggle',
            seed_id: seedId,
            block_id: blockId,
            checked,
            body_doc_sha256: bodyDocSha256,
          })
          .pipe(
            Effect.match({
              onSuccess: (reply) =>
                reply.event !== 'seed_result'
                  ? AppMessage.FailedToggleSeedTodo({
                      pairingId,
                      seedId,
                      blockId,
                      message: replyFailure(reply.event),
                    })
                  : reply.error
                    ? AppMessage.FailedToggleSeedTodo({
                        pairingId,
                        seedId,
                        blockId,
                        message: reply.error,
                      })
                    : AppMessage.SucceededToggleSeedTodo({
                        pairingId,
                        seedId,
                        blockId,
                        checked,
                        baseSha: bodyDocSha256,
                        bodyDocSha256: reply.body_doc_sha256 ?? null,
                      }),
              onFailure: ({ message }) =>
                AppMessage.FailedToggleSeedTodo({ pairingId, seedId, blockId, message }),
            }),
          )
    }),
  )
}

export class GetSeed extends Command.Service<GetSeed>()('attn/GetSeed', {
  args: { pairingId: Schema.String, seedId: Schema.String },
  success: AppMessage,
  mode: 'switch',
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, seedId }) =>
        Effect.gen(function* () {
          const reply = yield* phone.request(pairingId, { cmd: 'seed_get', seed_id: seedId })
          if (reply.event !== 'seed_detail') {
            return AppMessage.FailedGetSeed({
              pairingId,
              seedId,
              message: reply.event === 'seed_error' ? reply.message : replyFailure(reply.event),
            })
          }
          const detail = fromHomeGatewayDetail(reply)
          if (reply.body_doc_too_large_bytes !== undefined && reply.body_doc_sha256 !== undefined) {
            const loaded = yield* loadChunkedSeedBody({
              seedId,
              bodySha256: reply.body_doc_sha256,
              size: reply.body_doc_too_large_bytes,
              format: 'attndoc',
              request: (command) =>
                phone.request(pairingId, command).pipe(Effect.mapError((error) => error.message)),
              unexpectedReply: replyFailure,
            })
            return AppMessage.SucceededGetSeed({
              pairingId,
              seedId,
              detail: {
                ...detail,
                bodyDocJson: loaded.body,
                bodyDocSha256: loaded.bodySha256,
                bodyDocTooLarge: null,
              },
            })
          }
          if (
            reply.body_doc_json === undefined &&
            reply.body_too_large_bytes !== undefined &&
            reply.body_sha256 !== undefined
          ) {
            const loaded = yield* loadChunkedSeedBody({
              seedId,
              bodySha256: reply.body_sha256,
              size: reply.body_too_large_bytes,
              request: (command) =>
                phone.request(pairingId, command).pipe(Effect.mapError((error) => error.message)),
              unexpectedReply: replyFailure,
            })
            return AppMessage.SucceededGetSeed({
              pairingId,
              seedId,
              detail: { ...detail, body: loaded.body, bodyTooLarge: null },
            })
          }
          return AppMessage.SucceededGetSeed({ pairingId, seedId, detail })
        }).pipe(
          Effect.catch((error) =>
            Effect.succeed(
              AppMessage.FailedGetSeed({
                pairingId,
                seedId,
                message: typeof error === 'string' ? error : error.message,
              }),
            ),
          ),
        )
    }),
  )
}

const backLabel = (owner: OwnerModel, under: AppRoute | null): string => {
  if (under?._tag === 'Ask') return '‹ Ask'
  if (under?._tag === 'Queue') return '‹ Queue'
  if (under?._tag !== 'Seed') return '‹ Garden'
  const shown = owner.homes
    .find((home) => home.pairing.id === under.params.pairingId)
    ?.garden?.find((seed) => seed.id === under.params.seedId)
  return `‹ ${shown?.title ?? 'Back'}`
}

const Seen = Schema.Struct({
  change: Schema.Finite,
  online: Schema.Boolean,
  listed: Schema.NullOr(Schema.String),
})
type Seen = typeof Seen.Type

const seenOf = (owner: OwnerModel, pairingId: string, seedId: string): Seen => {
  const home = owner.homes.find((candidate) => candidate.pairing.id === pairingId)
  const listed = home?.garden?.find((seed) => seed.id === seedId)
  return {
    change: owner.seedChanges[seedKey(pairingId, seedId)] ?? 0,
    online: home?.status === 'online',
    listed: listed ? JSON.stringify(listed) : null,
  }
}

const changedSince = (seen: Seen, now: Seen, page: SeedPage) =>
  now.change !== seen.change ||
  (now.online && !seen.online) ||
  (page.status === 'loaded' &&
    now.listed !== seen.listed &&
    (now.listed === null ? seen.listed !== null : now.listed !== JSON.stringify(page.detail.seed)))

const sameSeen = (seen: Seen | null, now: Seen) =>
  seen !== null && seen.change === now.change && seen.online === now.online && seen.listed === now.listed

const emptyTodoToggle: TodoToggleState = { blockId: null, checked: false, error: '' }

const applyTodoChecked = (bodyDocJson: string, blockId: string, checked: boolean) => {
  const parsed = parseAttnDocTolerant(bodyDocJson)
  if (!parsed.ok) return null
  try {
    const next = applyBlockOps(parsed.doc, [
      { op: 'set_attr', block_id: blockId, key: 'checked', value: checked },
    ])
    const json = marshalAttnDocCanonical(next.doc)
    return { json, sha256: bytesToHex(sha256(new TextEncoder().encode(json))) }
  } catch {
    return null
  }
}

const visualsOfPage = (page: SeedPage, pairingId: string): SeedVisuals => {
  if (page.status !== 'loaded') return { markdowns: [], diagrams: [], mentioned: [], ages: true }
  const { detail } = page
  const logMarkdowns = detail.log.map((entry) => entry.body)
  const parsedDoc = parsedSeedAttnDoc(detail)
  const mentioned = mentionedIn(
    pairingId,
    joinedIds([parsedDoc?.ids ?? idsInText(detail.body), ...logMarkdowns.map(idsInText)]),
  )
  if (parsedDoc !== null) {
    return {
      markdowns: logMarkdowns,
      diagrams: [...parsedDoc.diagrams],
      mentioned,
      ages: true,
    }
  }
  return {
    markdowns: [detail.body, ...logMarkdowns],
    diagrams: [],
    mentioned,
    ages: true,
  }
}

export const Seed = Native.component({
  name: 'Seed',
  props: Schema.Struct({ pairingId: Schema.String, seedId: Schema.String, under: Schema.NullOr(AppRoute) }),
  model: Schema.Struct({
    page: SeedPage,
    move: Schema.NullOr(MoveDraft),
    toggledBlocks: Schema.Record(Schema.String, Schema.Boolean),
    todoToggle: TodoToggleState,
    zoom: Schema.NullOr(Zoom),
    zoomWidth: Schema.NullOr(Schema.Finite),
    seen: Schema.NullOr(Seen),
    under: Schema.NullOr(AppRoute),
  }),
  message: AppMessage,
  reads: {
    owner: {
      owner: Owner,
      onChange: () => AppMessage.ChangedOwner(),
      report: (model, { pairingId }) => visualsOfPage(model.page, pairingId),
    },
  },
}).make({
  init: ($) =>
    $.set({
      page: { status: 'loading' },
      move: null,
      toggledBlocks: {},
      todoToggle: emptyTodoToggle,
      zoom: null,
      zoomWidth: null,
      seen: null,
      under: $.props.under,
    }).run(GetSeed.make({ pairingId: $.props.pairingId, seedId: $.props.seedId }), mounted),
  update: ($, message) => {
    const zoom = zoomAfter(message)
    if (zoom) return $.evolve(zoom)
    const { pairingId, seedId } = $.props
    const open = { pairingId, seedId }
    const key = seedKey(pairingId, seedId)
    switch (message._tag) {
      case 'Mounted':
      case 'ChangedOwner': {
        const now = seenOf($.reads.owner, pairingId, seedId)
        const seen = $.model.seen
        if (sameSeen(seen, now)) return $.model
        const refetch = seen !== null && changedSince(seen, now, $.model.page)
        return refetch ? $.evolve({ seen: now }).run(GetSeed.make(open)) : $.evolve({ seen: now })
      }
      case 'SucceededGetSeed':
        return message.seedId === seedId && message.pairingId === pairingId
          ? $.evolve({
              page: { status: 'loaded', detail: message.detail },
              todoToggle: (current) => (current.blockId === null ? emptyTodoToggle : current),
            })
          : $.model
      case 'FailedGetSeed':
        return $.model.page.status === 'loaded'
          ? $.model
          : $.evolve({ page: { status: 'failed', message: message.message } })
      case 'PressedReloadSeed':
        return $.evolve({ page: { status: 'loading' } }).run(GetSeed.make(open))
      case 'PressedToggleAttnDocBlock': {
        const wasOpen = $.model.toggledBlocks[message.blockId] ?? !message.defaultCollapsed
        return $.evolve({
          toggledBlocks: (blocks) => ({ ...blocks, [message.blockId]: !wasOpen }),
        })
      }
      case 'PressedToggleSeedTodo': {
        if ($.model.page.status !== 'loaded' || $.model.todoToggle.blockId !== null) return $.model
        const { detail } = $.model.page
        const home = $.reads.owner.homes.find((candidate) => candidate.pairing.id === pairingId)
        if (
          !home ||
          home.status !== 'online' ||
          detail.bodyDocJson === null ||
          detail.bodyDocSha256 === null
        ) {
          return $.model
        }
        return $.evolve({
          todoToggle: { blockId: message.blockId, checked: message.checked, error: '' },
        }).run(
          ToggleSeedTodo.make({
            pairingId,
            seedId,
            blockId: message.blockId,
            checked: message.checked,
            bodyDocSha256: detail.bodyDocSha256,
          }),
        )
      }
      case 'SucceededToggleSeedTodo': {
        if (message.pairingId !== pairingId || message.seedId !== seedId) return $.model
        if ($.model.page.status !== 'loaded') {
          return $.evolve({ todoToggle: emptyTodoToggle })
        }
        const { detail } = $.model.page
        const bodyDocJson = detail.bodyDocJson
        if (bodyDocJson === null || detail.bodyDocSha256 !== message.baseSha) {
          return $.evolve({ todoToggle: emptyTodoToggle })
        }
        const updated = applyTodoChecked(bodyDocJson, message.blockId, message.checked)
        return $.evolve({
          page: updated
            ? {
                status: 'loaded',
                detail: {
                  ...detail,
                  bodyDocJson: updated.json,
                  bodyDocSha256: message.bodyDocSha256 ?? updated.sha256,
                },
              }
            : $.model.page,
          todoToggle: emptyTodoToggle,
        })
      }
      case 'FailedToggleSeedTodo':
        return message.pairingId === pairingId && message.seedId === seedId
          ? $.evolve({
              todoToggle: { blockId: null, checked: false, error: `Not updated: ${message.message}` },
            })
          : $.model
      case 'PressedMove':
        return $.evolve({ move: { verb: message.verb, text: '', sending: false, error: '' } })
      case 'UpdatedMoveText':
        return $.evolve({
          move: (move) => (move && !move.sending ? { ...move, text: message.value, error: '' } : move),
        })
      case 'PressedCancelMove':
        return $.evolve({ move: (move) => (move?.sending ? move : null) })
      case 'PressedConfirmMove': {
        const move = $.model.move
        if (!move || move.sending || move.text.trim() === '') return $.model
        return $.evolve({ move: { ...move, sending: true, error: '' } }).run(
          MoveSeed.make({ key, ...open, verb: move.verb, text: move.text.trim() }),
        )
      }
      case 'SucceededMoveSeed':
        return message.key === key ? $.evolve({ move: null }).run(GetSeed.make(open)) : $.model
      case 'FailedMoveSeed':
        return message.key === key
          ? $.evolve({
              move: (move) =>
                move ? { ...move, sending: false, error: `Not moved: ${message.message}` } : move,
            })
          : $.model
      default: {
        const go = navigationOf(message)
        return go ? $.run(go) : isOwnerMessage(message) ? $.send(Owner, message) : $.model
      }
    }
  },
  subscriptions: ({ model }) => [model.zoom !== null && zoomWidths],
  view: (h, model) => {
    const owner = h.reads.owner
    const palette = paletteOf(owner)
    const { pairingId } = h.props
    const home = owner.homes.find((candidate) => candidate.pairing.id === pairingId)
    return h.view.style({ flex: 1 }).children(
      Page(
        h,
        owner,
        { back: backLabel(owner, model.under) },
        keepsPlace(pageScroll(h), `seed/${pairingId}/${h.props.seedId}`).children(
          PushNotes(h, owner, palette),
          home
            ? SeedScreen(
                h,
                palette,
                plainContext(
                  palette,
                  diagramShown(owner),
                  mentionsShown(owner, pairingId),
                  wordsShown(owner, pairingId),
                  pressLink({ pairingId, seedId: h.props.seedId }),
                ),
                {
                  pairing: home.pairing,
                  live: home.status === 'online',
                  dark: owner.dark,
                  gardenSeeds: home.garden ?? [],
                  page: model.page,
                  note: owner.seedNotes[seedKey(pairingId, h.props.seedId)] ?? emptyNote,
                  move: model.move,
                  toggledBlocks: model.toggledBlocks,
                  todoToggle: model.todoToggle,
                  waitRequest: owner.waitRequests[waitKey(pairingId, h.props.seedId)],
                  now: owner.now,
                  review: ReviewButton(h, owner, { pairingId, seedId: h.props.seedId }),
                },
                waitedFor,
              )
            : Line(h, palette.muted, 'This seed is gone.'),
        ),
      ),
      ZoomView(h, owner, model.zoom, model.zoomWidth),
    )
  },
})
