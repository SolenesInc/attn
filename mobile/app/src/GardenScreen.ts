import {
  gardenSections,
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
  waiterName,
  wakesText,
  type WaitRequest,
  type WaitRow,
} from 'attn-phone-core/garden/wait'
import type { Pairing } from 'attn-phone-core/pairing'
import type { LinkStatus } from 'attn-phone-core/queue'
import { Markdown, type MarkdownContext } from './Markdown'
import { AppMessage, type MoveDraft, type NoteDraft, type SeedPage } from './model'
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
  where,
  type H,
  type Palette,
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
  readonly page: SeedPage
  readonly note: NoteDraft
  readonly move: MoveDraft | null
  readonly now: number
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
) =>
  Row(h, palette, key, AppMessage.PressedSeed({ pairingId, seedId: seed.id }), 'seed-entry')
    .prop('accessibilityLabel', seed.title)
    .children(
      Main(h).children(
        Title(h, palette, current ? palette.text : palette.offline, seed.title, false),
        line ? Line(h, palette.muted, line) : null,
      ),
      Side(h).children(
        Badge(h, palette, statusLabel[seed.status], palette.muted, false),
        seed.checks
          ? h.text
              .style({ fontSize: 12, color: palette.muted })
              .children(`✓${seed.checks.confirmed}/${seed.checks.total}`)
          : null,
      ),
      Chevron(h, palette),
    )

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

const HomeNotice = (h: H, palette: Palette, home: GardenHome) =>
  home.tooOld
    ? Line(
        h,
        palette.muted,
        `attn on ${where(home.pairing)} is too old to show the Garden. Update it to the latest attn.`,
      ).key(`old/${home.pairing.id}`)
    : isCurrent(home)
      ? null
      : Line(
          h,
          home.status === 'online' || home.status === 'connecting' ? palette.muted : palette.error,
          unavailableText(home),
        ).key(`away/${home.pairing.id}`)

export const GardenList = (h: H, palette: Palette, homes: ReadonlyArray<GardenHome>) => {
  const many = homes.length > 1
  const rows = (pick: (sections: ReturnType<typeof gardenSections>) => ReadonlyArray<GardenSeed>) =>
    homes.flatMap((home) => {
      const seeds = home.seeds ?? []
      const current = isCurrent(home)
      const titles = new Map(seeds.map((seed) => [seed.id, seed.title]))
      return pick(gardenSections(seeds)).map((seed) =>
        SeedEntry(
          h,
          palette,
          `${home.pairing.id}/${seed.id}`,
          seed,
          [
            seedLine(seed, seed.plotId ? (titles.get(seed.plotId) ?? null) : null),
            many || !current ? where(home.pairing) : '',
            current ? '' : staleLabel[home.status],
          ]
            .filter(Boolean)
            .join(' · '),
          current,
          home.pairing.id,
        ),
      )
    })
  const shown = homes.some((home) => (home.seeds ?? []).length > 0)
  const known = homes.every((home) => home.seeds !== null || home.tooOld)
  return h.view.style({ gap: 6, paddingTop: 8 }).children(
    ...homes.map((home) => HomeNotice(h, palette, home)),
    shown || !known
      ? null
      : h.text
          .style({ fontSize: 15, color: palette.muted, textAlign: 'center', paddingVertical: 32 })
          .children('Nothing is planted.'),
    Section(
      h,
      palette,
      'Plots',
      rows((s) => s.plots),
    ),
    Section(
      h,
      palette,
      'Growing',
      rows((s) => s.growing),
    ),
    Section(
      h,
      palette,
      'Ready',
      rows((s) => s.ready),
    ),
    Section(
      h,
      palette,
      'Blocked',
      rows((s) => s.blocked),
    ),
    Section(
      h,
      palette,
      'Parked',
      rows((s) => s.parked),
    ),
    Section(
      h,
      palette,
      'Closed today',
      rows((s) => s.closed),
    ),
  )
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
  const status = [
    statusLabel[seed.status],
    seed.claimed && seed.tender ? `tended by ${seed.tender}` : '',
    seed.status === 'planted' && seed.waitsFor.length > 0 ? `waits for ${seed.waitsFor.join(', ')}` : '',
    where(open.pairing),
  ]
    .filter(Boolean)
    .join(' · ')
  return h.view
    .prop('testID', 'seed-screen')
    .style({ gap: 12, paddingTop: 4 })
    .children(
      h.text
        .prop('accessibilityRole', 'header')
        .style({ fontSize: 22, fontWeight: '700', color: palette.text })
        .children(seed.title),
      Line(h, palette.muted, `${seed.slug} · ${seed.id}`),
      h.text.style({ fontSize: 14, fontWeight: '600', color: palette.text }).children(status),
      seed.reason ? h.text.style({ fontSize: 15, color: palette.text }).children(seed.reason) : null,
      open.live
        ? null
        : Line(
            h,
            palette.muted,
            `${open.pairing.homeName} is not connected; this is the last copy the phone read.`,
          ),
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
      detail.bodyTooLarge
        ? Alert(
            h,
            palette,
            `This seed's body holds ${Math.ceil(detail.bodyTooLarge.bytes / 1024)} KiB, more than the ${Math.floor(detail.bodyTooLarge.limit / 1024)} KiB one phone message carries. Read it on your computer.`,
          )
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
        onInput: (value) => AppMessage.UpdatedSeedNote({ value }),
      }),
      open.note.error ? Alert(h, palette, open.note.error) : null,
      PrimaryButton(
        h,
        palette,
        open.note.sending ? 'Adding…' : 'Add note',
        AppMessage.PressedAddNote(),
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

const WaitControls = (h: H, palette: Palette, row: WaitRow, request: WaitRequest | undefined) => {
  if (!row.live) return null
  const seeded = { pairingId: row.pairing.id, seedId: row.seed.id }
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
    row.wait.resumeBlocked === null
      ? QuietButton(h, palette, 'Wake now', AppMessage.PressedWakeNow(seeded))
      : null,
    QuietButton(h, palette, 'Cancel', AppMessage.PressedCancelWait(seeded)),
  )
}

const Lines = (h: H, color: string, texts: ReadonlyArray<string | null | false>) =>
  texts.flatMap((text, index) => (text ? [Line(h, color, text).key(String(index))] : []))

export const OpenWaitEntry = (
  h: H,
  palette: Palette,
  row: WaitRow,
  request: WaitRequest | undefined,
  now: number,
) => {
  const { seed, wait } = row
  const risky = wait.atRisk !== null || wait.resumeBlocked !== null
  return Row(h, palette, row.key, undefined, 'wait-entry').children(
    Main(h).children(
      Title(h, palette, row.live ? palette.text : palette.offline, seed.title || seed.slug, false),
      Line(h, palette.muted, [waiterName(seed, wait), where(row.pairing)].filter(Boolean).join(' · ')),
      wait.note ? Line(h, palette.text, wait.note) : null,
      ...Lines(h, palette.muted, wait.conditions.map(conditionText)),
      Line(h, palette.muted, wakesText(seed, wait)),
      ...Lines(h, palette.error, [
        wait.atRisk && `Wake at risk: ${wait.atRisk}`,
        wait.resumeBlocked && `Resume blocked: ${wait.resumeBlocked}`,
        request?.status === 'refused' && request.message,
      ]),
      WaitControls(h, palette, row, request),
    ),
    Side(h).children(
      Badge(
        h,
        palette,
        !row.live ? 'offline' : risky ? 'at risk' : 'waiting',
        risky ? palette.error : palette.muted,
        risky,
      ),
      h.text.style({ fontSize: 12, color: palette.muted }).children(untilText(wait.deadline, now)),
    ),
  )
}

export const EndedWaitEntry = (
  h: H,
  palette: Palette,
  row: WaitRow,
  now: number,
  ago: (since: number, now: number) => string,
) => {
  const { seed, wait } = row
  const ended = wait.ended!
  return Row(h, palette, row.key, undefined, 'wait-entry').children(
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
