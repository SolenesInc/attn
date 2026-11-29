import { Appearance, AppState, Pressable, SafeArea } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Command from '@effect/ui/Command'
import * as Component from '@effect/ui/Component'
import * as Subscription from '@effect/ui/Subscription'
import * as UiSchema from '@effect/ui/UiSchema'
import { Pairing, linkTarget, type LinkTarget } from 'attn-phone-core/pairing'
import { homeForgetApi, type LinkEvent } from 'attn-phone-core/link'
import { pairingId as pairingIdOf } from 'attn-phone-core/pairing'
import {
  CrewMemberBetweenSessions,
  Home,
  QueueSession,
  buildQueue,
  crewRowKey,
  fromHomeGatewayCrewMemberBetweenSessions,
  fromHomeGatewaySession,
  waitingAgents,
  type BetweenSessionsRow,
  type HomeRow,
  type SessionLaunch,
  type SessionRow,
} from 'attn-phone-core/queue'
import { Clock, Effect, Layer, Schema, Stream } from 'effect'
import { Phone, type PushEvent } from './Phone'
import { PushToken, pushHomeKey, type PushHome } from './push'

const PairingFlow = Schema.Literals(['idle', 'scanning', 'pairing', 'failed'])

const Forget = Schema.Union([
  Schema.Struct({ status: Schema.Literal('revoking') }),
  Schema.Struct({ status: Schema.Literal('unrevoked'), message: Schema.String }),
])
type Forget = typeof Forget.Type

export const CrewStart = Schema.Union([
  Schema.Struct({ status: Schema.Literal('starting') }),
  Schema.Struct({ status: Schema.Literal('refused'), message: Schema.String }),
])
export type CrewStart = typeof CrewStart.Type

export const AppModel = Schema.Struct({
  screen: Schema.Literals(['queue', 'pairings']),
  dark: Schema.Boolean,
  loaded: Schema.Boolean,
  unreadablePairings: Schema.String,
  foreground: Schema.Boolean,
  homes: Schema.Array(Home),
  crewStarts: Schema.Record(Schema.String, CrewStart),
  forgets: Schema.Record(Schema.String, Forget),
  pairingFlow: PairingFlow,
  pairingMessage: Schema.String,
  typedCode: Schema.String,
  now: Schema.Finite,
  pushToken: Schema.NullOr(PushToken),
  pushNote: Schema.String,
  pushRefusals: Schema.Record(Schema.String, Schema.String),
})
export type AppModel = typeof AppModel.Type

export const AppMessage = UiSchema.TaggedEnum({
  SucceededLoadPairings: { pairings: Schema.Array(Pairing) },
  FailedLoadPairings: { message: Schema.String },
  SucceededSavePairings: {},
  FailedSavePairings: { message: Schema.String },
  ChangedAppState: { state: Schema.String },
  ChangedColorScheme: { scheme: Schema.String },
  Ticked: { now: Schema.Finite },
  WelcomedByHome: {
    pairingId: Schema.String,
    api: Schema.Finite,
    homeName: Schema.String,
    profileName: Schema.String,
  },
  ReceivedSessions: {
    pairingId: Schema.String,
    sessions: Schema.Array(QueueSession),
    crewBetweenSessions: Schema.optionalKey(Schema.Array(CrewMemberBetweenSessions)),
  },
  WentOffline: { pairingId: Schema.String },
  LostHome: { pairingId: Schema.String, reason: Schema.String },
  ClosedByHome: { pairingId: Schema.String, reason: Schema.String, revoked: Schema.Boolean },
  PressedScan: {},
  ScannedCode: { code: Schema.String },
  CancelledScan: {},
  UpdatedTypedCode: { value: Schema.String },
  SubmittedTypedCode: {},
  SucceededPair: { pairing: Pairing },
  FailedPair: { message: Schema.String },
  PressedQueueTab: {},
  PressedPairingsTab: {},
  PressedForget: { pairingId: Schema.String },
  PressedForgetAnyway: { pairingId: Schema.String },
  PressedKeepPairing: { pairingId: Schema.String },
  SucceededRevokePairing: { pairingId: Schema.String },
  FailedRevokePairing: { pairingId: Schema.String, message: Schema.String },
  PressedMemberBetweenSessions: { pairingId: Schema.String, crewMember: Schema.String },
  SucceededStartCrewMember: { key: Schema.String },
  FailedStartCrewMember: { key: Schema.String, message: Schema.String },
  ReceivedPushToken: { pushToken: PushToken },
  RefusedPush: { message: Schema.String },
  RegisteredPush: { homeKey: Schema.String },
  FailedPush: { homeKey: Schema.String, message: Schema.String },
  TappedNotification: { pairingId: Schema.String, sessionId: Schema.String, askId: Schema.String },
})
export type AppMessage = typeof AppMessage.Type

export class LoadPairings extends Command.Service<LoadPairings>()('attn/LoadPairings', {
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return () =>
        phone.loadPairings.pipe(
          Effect.match({
            onSuccess: (pairings) => AppMessage.SucceededLoadPairings({ pairings }),
            onFailure: ({ message }) => AppMessage.FailedLoadPairings({ message }),
          }),
        )
    }),
  )
}

export class SavePairings extends Command.Service<SavePairings>()('attn/SavePairings', {
  args: { pairings: Schema.Array(Pairing) },
  success: AppMessage,
  mode: 'queue',
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairings }) =>
        phone.savePairings(pairings).pipe(
          Effect.match({
            onSuccess: () => AppMessage.SucceededSavePairings(),
            onFailure: ({ message }) => AppMessage.FailedSavePairings({ message }),
          }),
        )
    }),
  )
}

export class ScanCode extends Command.Service<ScanCode>()('attn/ScanCode', { success: AppMessage }) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return () =>
        phone.scan.pipe(
          Effect.match({
            onSuccess: (code) =>
              code === null ? AppMessage.CancelledScan() : AppMessage.ScannedCode({ code }),
            onFailure: ({ message }) =>
              AppMessage.FailedPair({ message: `The camera could not scan: ${message}` }),
          }),
        )
    }),
  )
}

export class PairWithCode extends Command.Service<PairWithCode>()('attn/PairWithCode', {
  args: { code: Schema.String },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ code }) =>
        phone.pair(code).pipe(
          Effect.match({
            onSuccess: (pairing) => AppMessage.SucceededPair({ pairing }),
            onFailure: ({ message }) => AppMessage.FailedPair({ message }),
          }),
        )
    }),
  )
}

export class StartCrewMember extends Command.Service<StartCrewMember>()('attn/StartCrewMember', {
  args: { key: Schema.String, pairingId: Schema.String, crewMember: Schema.String },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ key, pairingId, crewMember }) =>
        phone.request(pairingId, { cmd: 'crew_start', crew_member: crewMember }).pipe(
          Effect.match({
            onSuccess: (reply) =>
              reply.event !== 'crew_start_result'
                ? AppMessage.FailedStartCrewMember({ key, message: `the home answered ${reply.event}` })
                : reply.error
                  ? AppMessage.FailedStartCrewMember({ key, message: reply.error })
                  : AppMessage.SucceededStartCrewMember({ key }),
            onFailure: ({ message }) => AppMessage.FailedStartCrewMember({ key, message }),
          }),
        )
    }),
  )
}

export class RevokePairing extends Command.Service<RevokePairing>()('attn/RevokePairing', {
  args: { pairingId: Schema.String },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId }) =>
        phone.request(pairingId, { cmd: 'pairing_revoke' }).pipe(
          Effect.match({
            onSuccess: (reply) =>
              reply.event !== 'pairing_revoke_result'
                ? AppMessage.FailedRevokePairing({ pairingId, message: `the home answered ${reply.event}` })
                : reply.error
                  ? AppMessage.FailedRevokePairing({ pairingId, message: reply.error })
                  : AppMessage.SucceededRevokePairing({ pairingId }),
            onFailure: ({ message }) => AppMessage.FailedRevokePairing({ pairingId, message }),
          }),
        )
    }),
  )
}

export class RegisterPush extends Command.Service<RegisterPush>()('attn/RegisterPush', {
  args: { cloud: Schema.String, homeId: Schema.String, pushToken: PushToken },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ cloud, homeId, pushToken }) =>
        phone.registerPush({ cloud, homeId }, pushToken).pipe(
          Effect.match({
            onSuccess: () => AppMessage.RegisteredPush({ homeKey: pushHomeKey({ cloud, homeId }) }),
            onFailure: ({ message }) =>
              AppMessage.FailedPush({ homeKey: pushHomeKey({ cloud, homeId }), message }),
          }),
        )
    }),
  )
}

const registerWith = (homes: ReadonlyArray<PushHome>, pushToken: PushToken) =>
  [
    ...new Map(
      homes.map(({ cloud, homeId }) => [pushHomeKey({ cloud, homeId }), { cloud, homeId }]),
    ).values(),
  ].map(({ cloud, homeId }) => RegisterPush.make({ cloud, homeId, pushToken }))

const newHome = (pairing: Pairing): Home => ({
  pairing,
  api: 0,
  link: 0,
  status: 'connecting',
  reason: '',
  revoked: false,
  sessions: [],
  crewBetweenSessions: [],
  listed: false,
  asks: [],
  garden: null,
})

const updateHome = (homes: ReadonlyArray<Home>, pairingId: string, change: (home: Home) => Home) =>
  homes.map((home) => (home.pairing.id === pairingId ? change(home) : home))

const save = (homes: ReadonlyArray<Home>) =>
  SavePairings.make({ pairings: homes.map((home) => home.pairing) })

const withForget = (forgets: AppModel['forgets'], pairingId: string, forget: Forget | null) => {
  const { [pairingId]: _, ...others } = forgets
  return forget === null ? others : { ...others, [pairingId]: forget }
}

const withoutPrefix = <V>(record: Readonly<Record<string, V>>, prefix: string): Record<string, V> =>
  Object.fromEntries(Object.entries(record).filter(([key]) => !key.startsWith(prefix)))

const forgotten = (model: AppModel, pairingId: string) => ({
  homes: model.homes.filter((home) => home.pairing.id !== pairingId),
  forgets: withForget(model.forgets, pairingId, null),
  crewStarts: withoutPrefix(model.crewStarts, crewRowKey(pairingId, '')),
})

const keepsNotifying = (home: Home) =>
  `Its notifications keep arriving until you revoke this phone in attn → Settings → Phones on ${home.pairing.homeName}.`

const whyUnrevoked = (home: Home) =>
  home.status === 'online'
    ? `attn on ${home.pairing.homeName} is too old to revoke this phone from here. ${keepsNotifying(home)}`
    : `${home.pairing.homeName} is not connected, so it cannot revoke this phone now. ${keepsNotifying(home)}`

const startsStillBetweenSessions = (
  starts: AppModel['crewStarts'],
  pairingId: string,
  betweenSessions: ReadonlyArray<CrewMemberBetweenSessions>,
): AppModel['crewStarts'] => {
  const prefix = crewRowKey(pairingId, '')
  const still = new Set(betweenSessions.map((member) => crewRowKey(pairingId, member.crewMember)))
  return Object.fromEntries(
    Object.entries(starts).filter(([key]) => !key.startsWith(prefix) || still.has(key)),
  )
}

const withoutKey = <V>(record: Readonly<Record<string, V>>, key: string): Record<string, V> =>
  Object.fromEntries(Object.entries(record).filter(([other]) => other !== key))

const linkMessage = (pairingId: string, event: LinkEvent): AppMessage | null => {
  switch (event._tag) {
    case 'Welcomed':
      return AppMessage.WelcomedByHome({
        pairingId,
        api: event.api,
        homeName: event.homeName,
        profileName: event.profileName,
      })
    case 'Sessions':
      return AppMessage.ReceivedSessions({
        pairingId,
        sessions: event.sessions.map(fromHomeGatewaySession),
        crewBetweenSessions: event.crewBetweenSessions.map(fromHomeGatewayCrewMemberBetweenSessions),
      })
    case 'HomeOffline':
      return AppMessage.WentOffline({ pairingId })
    case 'Lost':
      return AppMessage.LostHome({ pairingId, reason: event.reason })
    case 'Closed':
      return AppMessage.ClosedByHome({ pairingId, reason: event.reason, revoked: event.revoked })
    default:
      return null
  }
}

export const linkTo = (target: LinkTarget) =>
  Subscription.make(
    'link',
    [
      target.id,
      target.cloud,
      target.homeId,
      target.homeNoisePub,
      target.homeName,
      target.profileId,
      target.pairedAt,
    ],
    () =>
      Stream.unwrap(
        Effect.gen(function* () {
          const phone = yield* Phone
          return phone.link(target)
        }),
      ).pipe(
        Stream.map((event) => linkMessage(target.id, event)),
        Stream.filter((message): message is AppMessage => message !== null),
      ),
  )

const pushMessage = (event: PushEvent): AppMessage =>
  event._tag === 'Token'
    ? AppMessage.ReceivedPushToken({ pushToken: event.token })
    : AppMessage.RefusedPush({ message: event.message })

export const pushTokens = Subscription.make(
  'push-tokens',
  Stream.unwrap(Effect.map(Phone, (phone) => phone.pushTokens)).pipe(Stream.map(pushMessage)),
)

export const notificationTaps = Subscription.make(
  'notification-taps',
  Stream.unwrap(Effect.map(Phone, (phone) => phone.notificationTaps)).pipe(
    Stream.map(({ homeId, profileId, sessionId, askId }) =>
      AppMessage.TappedNotification({ pairingId: pairingIdOf(homeId, profileId), sessionId, askId }),
    ),
  ),
)

const clock = Subscription.make(
  'clock',
  Stream.tick('30 seconds').pipe(
    Stream.mapEffect(() => Clock.currentTimeMillis),
    Stream.map((now) => AppMessage.Ticked({ now })),
  ),
)

const showsAges = (model: AppModel) =>
  model.homes.some((home) => home.sessions.some((s) => s.waitingSince !== null))

const light = {
  page: '#f6f6f4',
  surface: '#ffffff',
  text: '#1c1c1a',
  muted: '#6d6d68',
  line: '#e4e4df',
  accent: '#2f6fe4',
  waiting: '#d9822b',
  approval: '#c94a3b',
  working: '#3f9d5d',
  offline: '#9a9a94',
  error: '#c0392b',
}
type Palette = typeof light
const dark: Palette = {
  page: '#121211',
  surface: '#1c1c1b',
  text: '#ecece8',
  muted: '#9a9a94',
  line: '#2c2c2a',
  accent: '#6b9cff',
  waiting: '#f0a050',
  approval: '#ef7766',
  working: '#6cc58a',
  offline: '#6d6d68',
  error: '#ef7766',
}

const stateLabel: Record<QueueSession['state'], string> = {
  waiting: 'waiting',
  needs_approval: 'needs approval',
  working: 'working',
  idle: 'idle',
  scheduled: 'scheduled',
  launching: 'launching',
  recoverable: 'recoverable',
  unknown: 'unknown',
}

export const waitedFor = (since: number, now: number): string => {
  const minutes = Math.max(0, Math.floor((now - since) / 60_000))
  if (minutes < 1) return 'now'
  if (minutes < 60) return `${minutes}m`
  const hours = Math.floor(minutes / 60)
  return hours < 24 ? `${hours}h` : `${Math.floor(hours / 24)}d`
}

const where = (pairing: Pairing, host: string | null) =>
  [pairing.homeName, pairing.profileName, host].filter(Boolean).join(' · ')

const launchFailed = (session: QueueSession) => session.launch !== null && session.launch.error !== null

const homeStatusLabel: Record<HomeRow['status'], string> = {
  connecting: 'connecting…',
  home_offline: 'offline',
  unreachable: 'unreachable',
  closed: 'not allowed',
}

const AppDef = Native.component({
  name: 'App',
  model: AppModel,
  message: AppMessage,
})

type H = Native.H<AppMessage>

const Badge = (h: H, palette: Palette, text: string, color: string, outlined: boolean) =>
  h.text
    .style({
      fontSize: 12,
      fontWeight: '600',
      paddingHorizontal: 8,
      paddingVertical: 2,
      borderRadius: 999,
      borderWidth: 1,
      borderColor: outlined ? color : palette.line,
      color,
      overflow: 'hidden',
    })
    .children(text)

const Row = (h: H, palette: Palette, key: string, onPress: AppMessage | undefined) =>
  (onPress === undefined
    ? h.view
    : Pressable(h, { onPress, props: { pressedStyle: { backgroundColor: palette.line } } })
  )
    .key(key)
    .prop('testID', 'queue-entry')
    .prop('accessibilityRole', onPress === undefined ? 'none' : 'button')
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      gap: 12,
      paddingVertical: 12,
      paddingHorizontal: 14,
      borderBottomWidth: 1,
      borderBottomColor: palette.line,
    })

const Title = (h: H, palette: Palette, color: string, text: string, chief: boolean) =>
  h.text
    .style({ fontSize: 16, fontWeight: '600', color })
    .prop('numberOfLines', 1)
    .children(
      text,
      chief && text.toLowerCase() !== 'chief'
        ? h.text.style({ fontSize: 11, fontWeight: '600', color: palette.muted }).children('  Chief')
        : null,
    )

const Line = (h: H, color: string, text: string) => h.text.style({ fontSize: 13, color }).children(text)

const Main = (h: H) => h.view.style({ flex: 1, minWidth: 0 })

const Side = (h: H) => h.view.style({ alignItems: 'flex-end', gap: 2 })

const LaunchLine = (h: H, palette: Palette, launch: SessionLaunch | null) =>
  launch === null
    ? null
    : launch.error === null
      ? Line(h, palette.muted, launch.step)
      : Line(h, palette.error, `${launch.step} failed: ${launch.error}`)

const SessionEntry = (h: H, palette: Palette, row: SessionRow, now: number, title?: string) => {
  const { session } = row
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
  return Row(h, palette, row.key, undefined).children(
    Main(h).children(
      Title(
        h,
        palette,
        row.live ? palette.text : palette.offline,
        title ?? (session.title || session.id),
        session.chief,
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
        ? h.text.style({ fontSize: 12, color: palette.muted }).children(waitedFor(session.waitingSince, now))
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
      Title(h, palette, row.live ? palette.muted : palette.offline, row.member.name, row.member.chief),
      Line(h, palette.muted, where(row.pairing, null)),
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

const QuietButton = (h: H, palette: Palette, label: string, onPress: AppMessage, disabled = false) =>
  Pressable(h, { onPress, props: { disabled, pressedStyle: { opacity: 0.5 }, hitSlop: 8 } })
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .prop('accessibilityState', { disabled })
    .children(
      h.text
        .style({ fontSize: 14, color: disabled ? palette.muted : palette.accent, fontWeight: '600' })
        .children(label),
    )

const ForgetWarning = (h: H, palette: Palette, forget: Forget | undefined) =>
  forget?.status === 'unrevoked'
    ? Line(h, palette.error, forget.message).prop('accessibilityRole', 'alert')
    : null

const ForgetButtons = (h: H, palette: Palette, pairingId: string, forget: Forget | undefined) =>
  forget?.status === 'unrevoked'
    ? h.view
        .style({ flexDirection: 'row', gap: 16 })
        .children(
          QuietButton(h, palette, 'Keep', AppMessage.PressedKeepPairing({ pairingId })),
          QuietButton(h, palette, 'Forget anyway', AppMessage.PressedForgetAnyway({ pairingId })),
        )
    : QuietButton(
        h,
        palette,
        forget?.status === 'revoking' ? 'Forgetting…' : 'Forget',
        AppMessage.PressedForget({ pairingId }),
        forget?.status === 'revoking',
      )

const HomeEntry = (h: H, palette: Palette, row: HomeRow, forget: Forget | undefined) =>
  Row(h, palette, row.key, undefined).children(
    Main(h).children(
      Title(h, palette, palette.offline, where(row.pairing, null), false),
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

const Section = (h: H, palette: Palette, title: string, rows: ReadonlyArray<ReturnType<typeof Row>>) =>
  rows.length === 0
    ? null
    : h.view.key(title).children(
        h.text
          .prop('accessibilityRole', 'header')
          .style({
            marginTop: 18,
            marginBottom: 6,
            marginHorizontal: 4,
            fontSize: 13,
            fontWeight: '600',
            letterSpacing: 0.5,
            color: palette.muted,
          })
          .children(`${title.toUpperCase()} · ${rows.length}`),
        h.view
          .style({ backgroundColor: palette.surface, borderRadius: 12, overflow: 'hidden' })
          .children(...rows),
      )

const PrimaryButton = (h: H, palette: Palette, label: string, onPress: AppMessage, disabled: boolean) =>
  Pressable(h, { onPress, props: { disabled, pressedStyle: { opacity: 0.7 } } })
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .style({
      backgroundColor: palette.accent,
      opacity: disabled ? 0.5 : 1,
      borderRadius: 12,
      paddingVertical: 14,
      alignItems: 'center',
    })
    .children(h.text.style({ color: 'white', fontSize: 16, fontWeight: '600' }).children(label))

const Empty = (h: H, palette: Palette, ...lines: ReadonlyArray<string>) =>
  h.view.style({ paddingVertical: 48, paddingHorizontal: 8, gap: 8 }).children(
    ...lines.map((line, index) =>
      h.text
        .key(String(index))
        .style({
          textAlign: 'center',
          fontSize: index === 0 ? 16 : 14,
          color: index === 0 ? palette.text : palette.muted,
        })
        .children(line),
    ),
  )

const Unreadable = (h: H, model: AppModel, palette: Palette) =>
  model.unreadablePairings === ''
    ? null
    : h.text
        .prop('accessibilityRole', 'alert')
        .style({ fontSize: 14, color: palette.error, marginHorizontal: 4, marginTop: 12 })
        .children(model.unreadablePairings)

const QueueScreen = (h: H, model: AppModel, palette: Palette) => {
  if (!model.loaded) return h.view
  if (model.homes.length === 0) {
    return h.view.children(
      Unreadable(h, model, palette),
      Empty(
        h,
        palette,
        'Pair this phone with attn to see your agents here.',
        'On your computer, open attn → Settings → Phones and choose Pair.',
      ),
      PrimaryButton(h, palette, 'Pair a home', AppMessage.PressedPairingsTab(), false),
    )
  }
  const queue = buildQueue(model.homes)
  const sessions = (rows: ReadonlyArray<SessionRow>) =>
    rows.map((row) => SessionEntry(h, palette, row, model.now))
  const entries =
    queue.crew.length + queue.waiting.length + queue.working.length + queue.rest.length + queue.offline.length
  const nothing = entries === 0 && model.homes.every((home) => home.listed)
  return h.view.children(
    nothing ? Empty(h, palette, 'No agents yet.') : null,
    Section(
      h,
      palette,
      'Crew',
      queue.crew.map((row) =>
        row.kind === 'betweenSessions'
          ? BetweenSessionsEntry(h, palette, row, model.crewStarts[row.key])
          : SessionEntry(
              h,
              palette,
              row,
              model.now,
              row.session.crewMemberName ?? row.session.title ?? row.session.id,
            ),
      ),
    ),
    Section(h, palette, 'Your turn', sessions(queue.waiting)),
    Section(h, palette, 'Working', sessions(queue.working)),
    Section(h, palette, 'Other agents', sessions(queue.rest)),
    Section(
      h,
      palette,
      'Offline',
      queue.offline.map((row) =>
        row.kind === 'home'
          ? HomeEntry(h, palette, row, model.forgets[row.pairing.id])
          : SessionEntry(h, palette, row, model.now),
      ),
    ),
  )
}

const PushNotes = (h: H, model: AppModel, palette: Palette) => {
  const refused = model.homes.flatMap(({ pairing }, index, homes) => {
    const key = pushHomeKey(pairing)
    const message = model.pushRefusals[key]
    const first = homes.findIndex((home) => pushHomeKey(home.pairing) === key)
    return message && first === index ? [`${pairing.homeName}: ${message}`] : []
  })
  const notes = [...(model.pushNote ? [model.pushNote] : []), ...refused]
  return notes.length === 0
    ? null
    : h.view
        .style({ gap: 6, marginHorizontal: 4, marginTop: 12 })
        .children(
          ...notes.map((note) =>
            h.text
              .prop('accessibilityRole', 'alert')
              .style({ fontSize: 14, color: palette.error })
              .children(note),
          ),
        )
}

const homeStatusText = (home: Home): string =>
  home.status === 'online' ? 'online' : home.status === 'connecting' ? 'connecting…' : home.reason

const PairingsScreen = (h: H, model: AppModel, palette: Palette) => {
  const pairing = model.pairingFlow === 'pairing'
  return h.view.style({ gap: 16, paddingTop: 12 }).children(
    Unreadable(h, model, palette),
    model.homes.length === 0
      ? null
      : h.view.style({ backgroundColor: palette.surface, borderRadius: 12, overflow: 'hidden' }).children(
          ...model.homes.map((home) =>
            h.view
              .key(home.pairing.id)
              .prop('testID', 'pairing-row')
              .style({
                flexDirection: 'row',
                alignItems: 'center',
                gap: 12,
                paddingVertical: 12,
                paddingHorizontal: 14,
                borderBottomWidth: 1,
                borderBottomColor: palette.line,
              })
              .children(
                Main(h).children(
                  Title(h, palette, palette.text, where(home.pairing, null), false),
                  Line(h, palette.muted, homeStatusText(home)),
                  ForgetWarning(h, palette, model.forgets[home.pairing.id]),
                ),
                ForgetButtons(h, palette, home.pairing.id, model.forgets[home.pairing.id]),
              ),
          ),
        ),
    model.homes.length === 0
      ? null
      : h.text
          .style({ fontSize: 13, color: palette.muted, marginHorizontal: 4 })
          .children(
            'Forget revokes this phone on its home, which stops the home’s notifications, then removes the pairing from this phone.',
          ),
    PrimaryButton(
      h,
      palette,
      pairing ? 'Pairing…' : 'Scan a pairing code',
      AppMessage.PressedScan(),
      pairing,
    ),
    h.view.style({ gap: 8 }).children(
      h.text
        .style({ fontSize: 13, color: palette.muted, marginHorizontal: 4 })
        .children('Or paste the code’s text'),
      h.input
        .value(model.typedCode)
        .placeholder('Pairing code')
        .prop('multiline', true)
        .prop('autoCorrect', false)
        .prop('autoCapitalize', 'none')
        .prop('accessibilityLabel', 'Pairing code')
        .prop('placeholderTextColor', palette.muted)
        .style({
          minHeight: 72,
          borderWidth: 1,
          borderColor: palette.line,
          borderRadius: 12,
          padding: 12,
          fontSize: 14,
          color: palette.text,
          backgroundColor: palette.surface,
        })
        .on('input', ({ value }) => AppMessage.UpdatedTypedCode({ value })),
      PrimaryButton(
        h,
        palette,
        pairing ? 'Pairing…' : 'Pair',
        AppMessage.SubmittedTypedCode(),
        pairing || model.typedCode.trim() === '',
      ),
    ),
    model.pairingMessage
      ? h.text
          .prop('accessibilityRole', model.pairingFlow === 'failed' ? 'alert' : 'text')
          .style({
            fontSize: 14,
            color: model.pairingFlow === 'failed' ? palette.error : palette.muted,
            marginHorizontal: 4,
          })
          .children(model.pairingMessage)
      : null,
  )
}

const Tab = (h: H, palette: Palette, label: string, on: boolean, onPress: AppMessage) =>
  Pressable(h, { onPress })
    .prop('accessibilityRole', 'tab')
    .prop('accessibilityLabel', label)
    .prop('accessibilityState', { selected: on })
    .style({ flex: 1, paddingVertical: 12, alignItems: 'center' })
    .children(
      h.text
        .style({ fontSize: 15, fontWeight: '600', color: on ? palette.accent : palette.muted })
        .children(label),
    )

export const AppNoDeps = AppDef.make({
  init: ($) =>
    $.set({
      screen: 'queue',
      dark: false,
      loaded: false,
      unreadablePairings: '',
      foreground: true,
      homes: [],
      crewStarts: {},
      forgets: {},
      pairingFlow: 'idle',
      pairingMessage: '',
      typedCode: '',
      now: 0,
      pushToken: null,
      pushNote: '',
      pushRefusals: {},
    }).run(LoadPairings.make()),
  update: {
    SucceededLoadPairings: ($, { pairings }) => $.evolve({ loaded: true, homes: pairings.map(newHome) }),
    FailedLoadPairings: ($, { message }) =>
      $.evolve({ loaded: true, unreadablePairings: `attn could not read this phone’s pairings: ${message}` }),
    SucceededSavePairings: ($) => $.model,
    FailedSavePairings: ($, { message }) =>
      $.evolve({ pairingFlow: 'failed', pairingMessage: `Could not save this phone’s pairings: ${message}` }),
    ChangedAppState: ($, { state }) => {
      const foreground = state === 'active'
      return foreground === $.model.foreground
        ? $.model
        : $.evolve({
            foreground,
            homes: (homes) =>
              foreground
                ? homes.map((home) => ({
                    ...home,
                    status: 'connecting' as const,
                    reason: '',
                    revoked: false,
                    listed: false,
                  }))
                : homes,
          })
    },
    ChangedColorScheme: ($, { scheme }) => $.evolve({ dark: scheme === 'dark' }),
    Ticked: ($, { now }) => $.evolve({ now }),
    WelcomedByHome: ($, { pairingId, api, homeName, profileName }) => {
      const renamed = $.model.homes.some(
        (home) =>
          home.pairing.id === pairingId &&
          (home.pairing.homeName !== homeName || home.pairing.profileName !== profileName),
      )
      const homes = updateHome($.model.homes, pairingId, (home) => ({
        ...home,
        api,
        status: 'online',
        reason: '',
        revoked: false,
        pairing: { ...home.pairing, homeName, profileName },
      }))
      const home = homes.find((candidate) => candidate.pairing.id === pairingId)
      return $.evolve({ homes, forgets: (forgets) => withForget(forgets, pairingId, null) }).run(
        ...(renamed ? [save(homes)] : []),
        ...(home && $.model.pushToken ? registerWith([home.pairing], $.model.pushToken) : []),
      )
    },
    ReceivedSessions: ($, { pairingId, sessions, crewBetweenSessions = [] }) =>
      $.evolve({
        homes: (homes) =>
          updateHome(homes, pairingId, (home) => ({
            ...home,
            status: 'online',
            reason: '',
            revoked: false,
            sessions,
            crewBetweenSessions,
            listed: true,
          })),
        crewStarts: (starts) => startsStillBetweenSessions(starts, pairingId, crewBetweenSessions),
      }),
    WentOffline: ($, { pairingId }) =>
      $.evolve({
        homes: (homes) =>
          updateHome(homes, pairingId, (home) => ({
            ...home,
            status: 'home_offline',
            reason: `${home.pairing.homeName} is offline`,
            revoked: false,
          })),
      }),
    LostHome: ($, { pairingId, reason }) =>
      $.evolve({
        homes: (homes) =>
          updateHome(homes, pairingId, (home) => ({
            ...home,
            status: 'unreachable',
            reason,
            revoked: false,
          })),
      }),
    ClosedByHome: ($, { pairingId, reason, revoked }) =>
      $.evolve({
        homes: (homes) =>
          updateHome(homes, pairingId, (home) => ({ ...home, status: 'closed', reason, revoked })),
        forgets: (forgets) => withForget(forgets, pairingId, null),
      }),
    PressedScan: ($) => $.evolve({ pairingFlow: 'scanning', pairingMessage: '' }).run(ScanCode.make()),
    ScannedCode: ($, { code }) => $.evolve({ pairingFlow: 'pairing' }).run(PairWithCode.make({ code })),
    CancelledScan: ($) => $.evolve({ pairingFlow: 'idle' }),
    UpdatedTypedCode: ($, { value }) => $.evolve({ typedCode: value }),
    SubmittedTypedCode: ($) =>
      $.model.pairingFlow === 'pairing' || $.model.typedCode.trim() === ''
        ? $.model
        : $.evolve({ pairingFlow: 'pairing', pairingMessage: '' }).run(
            PairWithCode.make({ code: $.model.typedCode.trim() }),
          ),
    SucceededPair: ($, { pairing }) => {
      const homes = [...$.model.homes.filter((home) => home.pairing.id !== pairing.id), newHome(pairing)]
      return $.evolve({
        homes,
        forgets: (forgets) => withForget(forgets, pairing.id, null),
        pairingFlow: 'idle',
        pairingMessage: `Paired with ${pairing.homeName} · ${pairing.profileName}`,
        typedCode: '',
        screen: 'queue',
      }).run(save(homes))
    },
    FailedPair: ($, { message }) => $.evolve({ pairingFlow: 'failed', pairingMessage: message }),
    PressedQueueTab: ($) => $.evolve({ screen: 'queue' }),
    PressedPairingsTab: ($) => $.evolve({ screen: 'pairings' }),
    PressedForget: ($, { pairingId }) => {
      const home = $.model.homes.find((candidate) => candidate.pairing.id === pairingId)
      if (!home || (home.status === 'closed' && home.revoked)) {
        const fields = forgotten($.model, pairingId)
        return $.evolve(fields).run(save(fields.homes))
      }
      if ($.model.forgets[pairingId]?.status === 'revoking') return $.model
      return home.status === 'online' && home.api >= homeForgetApi
        ? $.evolve({
            forgets: (forgets) => withForget(forgets, pairingId, { status: 'revoking' }),
          }).run(RevokePairing.make({ pairingId }))
        : $.evolve({
            forgets: (forgets) =>
              withForget(forgets, pairingId, { status: 'unrevoked', message: whyUnrevoked(home) }),
          })
    },
    PressedForgetAnyway: ($, { pairingId }) => {
      const fields = forgotten($.model, pairingId)
      return $.evolve(fields).run(save(fields.homes))
    },
    PressedKeepPairing: ($, { pairingId }) =>
      $.evolve({ forgets: (forgets) => withForget(forgets, pairingId, null) }),
    SucceededRevokePairing: ($, { pairingId }) => {
      const fields = forgotten($.model, pairingId)
      return $.evolve(fields).run(save(fields.homes))
    },
    FailedRevokePairing: ($, { pairingId, message }) => {
      const home = $.model.homes.find((candidate) => candidate.pairing.id === pairingId)
      return home && $.model.forgets[pairingId]
        ? $.evolve({
            forgets: (forgets) =>
              withForget(forgets, pairingId, {
                status: 'unrevoked',
                message: `${home.pairing.homeName} did not revoke this phone: ${message}. ${keepsNotifying(home)}`,
              }),
          })
        : $.model
    },
    PressedMemberBetweenSessions: ($, { pairingId, crewMember }) => {
      const key = crewRowKey(pairingId, crewMember)
      return $.model.crewStarts[key]?.status === 'starting'
        ? $.model
        : $.evolve({ crewStarts: (starts) => ({ ...starts, [key]: { status: 'starting' as const } }) }).run(
            StartCrewMember.make({ key, pairingId, crewMember }),
          )
    },
    SucceededStartCrewMember: ($, { key }) => $.evolve({ crewStarts: (starts) => withoutKey(starts, key) }),
    FailedStartCrewMember: ($, { key, message }) =>
      $.evolve({ crewStarts: (starts) => ({ ...starts, [key]: { status: 'refused' as const, message } }) }),
    ReceivedPushToken: ($, { pushToken }) =>
      $.evolve({ pushToken, pushNote: '' }).run(
        ...registerWith(
          $.model.homes.filter((home) => home.status === 'online').map((home) => home.pairing),
          pushToken,
        ),
      ),
    RefusedPush: ($, { message }) => $.evolve({ pushNote: message }),
    RegisteredPush: ($, { homeKey }) =>
      $.evolve({ pushRefusals: (refusals) => withoutKey(refusals, homeKey) }),
    FailedPush: ($, { homeKey, message }) =>
      $.evolve({ pushRefusals: (refusals) => ({ ...refusals, [homeKey]: message }) }),
    TappedNotification: ($) => $.evolve({ screen: 'queue' }),
  },
  subscriptions: ({ model }) => [
    AppState.onChange((state) => AppMessage.ChangedAppState({ state })),
    Appearance.onChange((scheme) => AppMessage.ChangedColorScheme({ scheme })),
    ...(model.foreground ? model.homes.map((home) => linkTo(linkTarget(home.pairing))) : []),
    model.foreground && showsAges(model) && clock,
    pushTokens,
    notificationTaps,
  ],
  view: (h, model) => {
    const palette = model.dark ? dark : light
    const waiting = waitingAgents(buildQueue(model.homes))
    return SafeArea(h)
      .style({ flex: 1, backgroundColor: palette.page })
      .children(
        h.view
          .style({
            flexDirection: 'row',
            alignItems: 'baseline',
            justifyContent: 'space-between',
            paddingTop: 12,
            paddingHorizontal: 16,
            paddingBottom: 8,
          })
          .children(
            h.text
              .prop('accessibilityRole', 'header')
              .style({ fontSize: 28, fontWeight: '700', color: palette.text })
              .children(model.screen === 'queue' ? 'Queue' : 'Pairings'),
            model.screen === 'queue' && waiting > 0
              ? h.text
                  .style({ fontSize: 16, fontWeight: '600', color: palette.waiting })
                  .children(`${waiting} waiting`)
              : null,
          ),
        h.scroll
          .style({ flex: 1 })
          .prop('contentContainerStyle', { paddingHorizontal: 16, paddingBottom: 16 })
          .prop('keyboardShouldPersistTaps', 'handled')
          .children(
            PushNotes(h, model, palette),
            model.screen === 'queue' ? QueueScreen(h, model, palette) : PairingsScreen(h, model, palette),
          ),
        h.view
          .style({
            flexDirection: 'row',
            borderTopWidth: 1,
            borderTopColor: palette.line,
            backgroundColor: palette.surface,
          })
          .children(
            Tab(h, palette, 'Queue', model.screen === 'queue', AppMessage.PressedQueueTab()),
            Tab(h, palette, 'Pairings', model.screen === 'pairings', AppMessage.PressedPairingsTab()),
          ),
      )
  },
})

export const App = AppNoDeps.pipe(
  Component.provide(
    Layer.mergeAll(
      LoadPairings.layer,
      SavePairings.layer,
      ScanCode.layer,
      PairWithCode.layer,
      StartCrewMember.layer,
      RevokePairing.layer,
      RegisterPush.layer,
    ).pipe(Layer.provideMerge(Phone.layer)),
  ),
)
