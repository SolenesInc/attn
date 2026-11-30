import {
  Appearance,
  AppState,
  BackHandler,
  Dimensions,
  Keyboard,
  KeyboardAvoidingView,
  Linking,
  Modal,
  Pressable,
  SafeArea,
  StatusBar,
} from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Command from '@effect/ui/Command'
import * as Component from '@effect/ui/Component'
import * as Mount from '@effect/ui/Mount'
import * as Subscription from '@effect/ui/Subscription'
import {
  answersInOneTap,
  askFrom,
  askKey,
  draftAnswers,
  emptyAnswer,
  emptyDraft,
  fromHomeGatewayAsk,
  recommendedAnswers,
  type Answer,
  type Draft,
  type PhoneAsk,
} from 'attn-phone-core/asks/ask'
import { keepParsed, visualsOf } from 'attn-phone-core/asks/markdown'
import { createSeedMentionIndex } from 'attn-phone-core/asks/seedMentions'
import {
  fromHomeGatewayDetail,
  fromHomeGatewaySeed,
  Verb,
  type GardenSeed,
  type SeedDetail,
} from 'attn-phone-core/garden/seed'
import {
  WaitAction,
  endedWaitShownMs,
  waitKey,
  waitSections,
  type WaitRequest,
} from 'attn-phone-core/garden/wait'
import { homeForgetApi, homeGardenApi, homeTerminalApi, type LinkEvent } from 'attn-phone-core/link'
import { Pairing, linkTarget, pairingId as pairingIdOf, type LinkTarget } from 'attn-phone-core/pairing'
import {
  buildQueue,
  crewRowKey,
  fromHomeGatewayCrewMemberBetweenSessions,
  fromHomeGatewaySession,
  hasChief,
  waitingAgents,
  type BetweenSessionsRow,
  type CrewMemberBetweenSessions,
  type Home,
  type HomeRow,
  type QueueSession,
  type SessionLaunch,
  type SessionRow,
} from 'attn-phone-core/queue'
import { terminalKeys, type TerminalKey } from 'attn-phone-core/terminal/keys'
import { Clock, Effect, Layer, Schema, Stream } from 'effect'
import { AskEntry, AskScreen, type AskRow } from './AskScreen'
import { EndedWaitEntry, GardenList, OpenWaitEntry, SeedScreen } from './GardenScreen'
import { plainContext, type ImageShown, type MarkdownContext } from './Markdown'
import {
  AppMessage,
  AppModel,
  SeedMention,
  type CrewStart,
  type DiagramState,
  type Forget,
  type ImageState,
  type NoteDraft,
  type Composer,
  type OpenSeedId,
  type OpenSession,
} from './model'
import { ImageRefusedError, Phone, type PushEvent } from './Phone'
import { SwipeBack } from './SwipeBack'
import { PushToken, pushHomeKey, type PushHome } from './push'
import {
  Badge,
  Empty,
  Line,
  Main,
  PrimaryButton,
  QuietButton,
  Row,
  Section,
  Side,
  Title,
  dark,
  light,
  waitedFor,
  where,
  type Content,
  type H,
  type Palette,
  type Scroll,
} from './ui'
import { TerminalIsland, TerminalWebView, pressKey, type IslandEvent } from './terminal/Island'
import { readRendered, rendererPage, webView, zoomPage } from './WebView'

export { AppMessage, AppModel, CrewStart } from './model'
export { waitedFor } from './ui'

const replyFailure = (event: string) => `the home answered ${event}`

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
                ? AppMessage.FailedStartCrewMember({ key, message: replyFailure(reply.event) })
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
                ? AppMessage.FailedRevokePairing({ pairingId, message: replyFailure(reply.event) })
                : reply.error
                  ? AppMessage.FailedRevokePairing({ pairingId, message: reply.error })
                  : AppMessage.SucceededRevokePairing({ pairingId }),
            onFailure: ({ message }) => AppMessage.FailedRevokePairing({ pairingId, message }),
          }),
        )
    }),
  )
}

export class SendAnswer extends Command.Service<SendAnswer>()('attn/SendAnswer', {
  args: {
    pairingId: Schema.String,
    askId: Schema.String,
    answers: Schema.Array(Schema.Unknown),
    note: Schema.String,
    toChief: Schema.Boolean,
  },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, askId, answers, note, toChief }) =>
        phone
          .request(pairingId, {
            cmd: 'ask_answer',
            ask_id: askId,
            answers,
            note,
            ...(toChief ? { to_chief: true } : {}),
          })
          .pipe(
            Effect.match({
              onSuccess: (reply) =>
                reply.event !== 'ask_answer_result'
                  ? AppMessage.FailedSendAnswer({ pairingId, askId, message: replyFailure(reply.event) })
                  : reply.error
                    ? AppMessage.FailedSendAnswer({ pairingId, askId, message: reply.error })
                    : AppMessage.SucceededSendAnswer({ pairingId, askId }),
              onFailure: ({ message }) => AppMessage.FailedSendAnswer({ pairingId, askId, message }),
            }),
          )
    }),
  )
}

export class GetAskSeedMentions extends Command.Service<GetAskSeedMentions>()('attn/GetAskSeedMentions', {
  args: { pairingId: Schema.String, askId: Schema.String, version: Schema.Finite },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, askId, version }) =>
        phone.request(pairingId, { cmd: 'ask_seed_mentions', ask_id: askId }).pipe(
          Effect.match({
            onSuccess: (reply) =>
              reply.event !== 'ask_seed_mentions_result'
                ? AppMessage.FailedGetAskSeedMentions({
                    pairingId,
                    askId,
                    version,
                    message: replyFailure(reply.event),
                  })
                : reply.error
                  ? AppMessage.FailedGetAskSeedMentions({ pairingId, askId, version, message: reply.error })
                  : AppMessage.SucceededGetAskSeedMentions({
                      pairingId,
                      askId,
                      version,
                      mentions: reply.mentions,
                    }),
            onFailure: ({ message }) =>
              AppMessage.FailedGetAskSeedMentions({ pairingId, askId, version, message }),
          }),
        )
    }),
  )
}

const imagesOf = (pairingId: string) => `${pairingId}\n`

export const imageKey = (pairingId: string, askId: string, src: string) =>
  `${imagesOf(pairingId)}${askId}\n${src}`

export class LoadImage extends Command.Service<LoadImage>()('attn/LoadImage', {
  args: { pairingId: Schema.String, askId: Schema.String, src: Schema.String },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, askId, src }) => {
        const key = imageKey(pairingId, askId, src)
        return phone.fetchImage(pairingId, askId, src).pipe(
          Effect.match({
            onSuccess: (url) => AppMessage.SucceededLoadImage({ key, url }),
            onFailure: (error) =>
              error instanceof ImageRefusedError
                ? AppMessage.FailedLoadImage({ key, message: error.message, retry: false })
                : AppMessage.FailedLoadImage({
                    key,
                    message: `Could not load ${src}: ${error.message}`,
                    retry: true,
                  }),
          }),
        )
      }
    }),
  )
}

export class CopyText extends Command.Service<CopyText>()('attn/CopyText', {
  args: { text: Schema.String },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ text }) =>
        phone.copy(text).pipe(
          Effect.match({
            onSuccess: () => AppMessage.SucceededCopyText({ text }),
            onFailure: ({ message }) => AppMessage.FailedCopyText({ text, message }),
          }),
        )
    }),
  )
}

export class GetSeed extends Command.Service<GetSeed>()('attn/GetSeed', {
  args: { pairingId: Schema.String, seedId: Schema.String },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, seedId }) =>
        phone.request(pairingId, { cmd: 'seed_get', seed_id: seedId }).pipe(
          Effect.match({
            onSuccess: (reply) =>
              reply.event === 'seed_detail'
                ? AppMessage.SucceededGetSeed({ pairingId, seedId, detail: fromHomeGatewayDetail(reply) })
                : AppMessage.FailedGetSeed({
                    pairingId,
                    seedId,
                    message: reply.event === 'seed_error' ? reply.message : replyFailure(reply.event),
                  }),
            onFailure: ({ message }) => AppMessage.FailedGetSeed({ pairingId, seedId, message }),
          }),
        )
    }),
  )
}

const SeedResult = Effect.fnUntraced(function* (
  pairingId: string,
  command: { readonly cmd: string; readonly [field: string]: unknown },
) {
  const phone = yield* Phone
  const reply = yield* phone.request(pairingId, command)
  if (reply.event !== 'seed_result') return replyFailure(reply.event)
  return reply.error ?? null
})

const seedResultMessage = (
  result: Effect.Effect<string | null, { readonly message: string }, Phone>,
  onSuccess: () => AppMessage,
  onFailure: (message: string) => AppMessage,
) =>
  result.pipe(
    Effect.match({
      onSuccess: (failure) => (failure === null ? onSuccess() : onFailure(failure)),
      onFailure: ({ message }) => onFailure(message),
    }),
  )

export class AddNote extends Command.Service<AddNote>()('attn/AddNote', {
  args: { key: Schema.String, pairingId: Schema.String, seedId: Schema.String, body: Schema.String },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ key, pairingId, seedId, body }) =>
        seedResultMessage(
          SeedResult(pairingId, { cmd: 'seed_note', seed_id: seedId, body }),
          () => AppMessage.SucceededAddNote({ key, text: body }),
          (message) => AppMessage.FailedAddNote({ key, message }),
        ).pipe(Effect.provideService(Phone, phone))
    }),
  )
}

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
        seedResultMessage(
          SeedResult(pairingId, { cmd: 'seed_move', seed_id: seedId, verb, text }),
          () => AppMessage.SucceededMoveSeed({ key }),
          (message) => AppMessage.FailedMoveSeed({ key, message }),
        ).pipe(Effect.provideService(Phone, phone))
    }),
  )
}

export class EndWait extends Command.Service<EndWait>()('attn/EndWait', {
  args: { key: Schema.String, pairingId: Schema.String, seedId: Schema.String, action: WaitAction },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ key, pairingId, seedId, action }) =>
        seedResultMessage(
          SeedResult(pairingId, { cmd: 'seed_wait_end', seed_id: seedId, action }),
          () => AppMessage.SucceededEndWait({ key }),
          (message) => AppMessage.FailedEndWait({ key, message }),
        ).pipe(Effect.provideService(Phone, phone))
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

type AppCommand =
  | ReturnType<typeof SavePairings.make>
  | ReturnType<typeof GetSeed.make>
  | ReturnType<typeof GetAskSeedMentions.make>
  | ReturnType<typeof LoadImage.make>
  | ReturnType<typeof SendAnswer.make>
  | ReturnType<typeof EndWait.make>

type Out = { readonly model: AppModel; readonly commands?: ReadonlyArray<AppCommand> }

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

const withKey = <V>(
  record: Readonly<Record<string, V>>,
  key: string,
  value: NoInfer<V> | null,
): Record<string, V> => {
  const { [key]: _, ...others } = record
  return value === null ? others : { ...others, [key]: value }
}

export class SendPrompt extends Command.Service<SendPrompt>()('attn/SendPrompt', {
  args: { key: Schema.String, pairingId: Schema.String, sessionId: Schema.String, text: Schema.String },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ key, pairingId, sessionId, text }) =>
        phone.request(pairingId, { cmd: 'submit_prompt', session_id: sessionId, text }).pipe(
          Effect.match({
            onSuccess: (reply) =>
              reply.event !== 'submit_result'
                ? AppMessage.FailedPrompt({ key, message: replyFailure(reply.event) })
                : reply.delivered
                  ? AppMessage.DeliveredPrompt({ key, text })
                  : AppMessage.FailedPrompt({ key, message: reply.message || 'Not sent.' }),
            onFailure: ({ message }) => AppMessage.FailedPrompt({ key, message }),
          }),
        )
    }),
  )
}

export class SendKey extends Command.Service<SendKey>()('attn/SendKey', {
  args: { key: Schema.Literals(terminalKeys) },
}) {
  static readonly layer = this.toLayer(
    Effect.succeed(({ key }: { readonly key: TerminalKey }) => Effect.sync(() => pressKey(key))),
  )
}

const hideKeyboard = Keyboard.Dismiss.make().pipe(Command.asNoop)

const sessionShown = (openSession: OpenSession) => ({
  screen: 'session' as const,
  openSession,
  terminalStatus: '',
  openAsk: null,
  seedTrail: [],
  zoom: null,
})

const emptyComposer: Composer = { text: '', sending: false, note: '' }

const composerKey = (open: OpenSession) => `${open.pairingId}/${open.sessionId}`

const withComposer = (
  composers: AppModel['composers'],
  key: string,
  change: (composer: Composer) => Composer,
): AppModel['composers'] => {
  const next = change(composers[key] ?? emptyComposer)
  return withKey(composers, key, next.text === '' && !next.sending && next.note === '' ? null : next)
}

const notConnected = (homeName: string) => `Not sent: ${homeName} is not connected.`

const withoutPrefix = <V>(record: Readonly<Record<string, V>>, prefix: string): Record<string, V> =>
  Object.fromEntries(Object.entries(record).filter(([key]) => !key.startsWith(prefix)))

const forgotten = (model: AppModel, pairingId: string) => {
  const homes = model.homes.filter((home) => home.pairing.id !== pairingId)
  const pushHomes = new Set(homes.map((home) => pushHomeKey(home.pairing)))
  return {
    homes,
    pushRefusals: Object.fromEntries(
      Object.entries(model.pushRefusals).filter(([key]) => pushHomes.has(key)),
    ),
    forgets: withKey(model.forgets, pairingId, null),
    crewStarts: withoutPrefix(model.crewStarts, crewRowKey(pairingId, '')),
    images: withoutPrefix(model.images, imagesOf(pairingId)),
    waitRequests: withoutPrefix(model.waitRequests, waitKey(pairingId, '')),
    seedNotes: withoutPrefix(model.seedNotes, seedKey(pairingId, '')),
    composers: withoutPrefix(model.composers, composerKey({ pairingId, sessionId: '' })),
    drafts: withoutPrefix(model.drafts, askKey(pairingId, '')),
    answering: withoutPrefix(model.answering, askKey(pairingId, '')),
  }
}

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

const askRowsOf = (home: Home): ReadonlyArray<AskRow> =>
  home.asks.map((ask) => ({
    key: askKey(home.pairing.id, ask.id),
    ask,
    pairing: home.pairing,
    from: askFrom(ask, home.sessions.find((session) => session.id === ask.sessionId)?.title),
    live: home.status === 'online',
    toChief: ask.stranded && hasChief(home),
  }))

export const askRows = (homes: ReadonlyArray<Home>): ReadonlyArray<AskRow> =>
  homes
    .flatMap(askRowsOf)
    .filter((row) => row.ask.reply === null)
    .toSorted((a, b) => a.ask.createdAt - b.ask.createdAt || a.key.localeCompare(b.key))

const openAskRowOf = (model: AppModel): AskRow | undefined => {
  const open = model.openAsk
  const home = open ? model.homes.find((candidate) => candidate.pairing.id === open.pairingId) : undefined
  return home && open ? askRowsOf(home).find((row) => row.ask.id === open.askId) : undefined
}

const openAskOf = (model: AppModel): PhoneAsk | undefined => openAskRowOf(model)?.ask

const openAskKey = (model: AppModel): string | null =>
  model.openAsk ? askKey(model.openAsk.pairingId, model.openAsk.askId) : null

const draftOf = (model: AppModel): Draft => {
  const key = openAskKey(model)
  return (key && model.drafts[key]) || emptyDraft
}

const answeringOpenAsk = (model: AppModel) => {
  const key = openAskKey(model)
  return key ? model.answering[key] : undefined
}

const withDraft = (model: AppModel, change: (draft: Draft) => Draft): AppModel => {
  const key = openAskKey(model)
  if (!key || answeringOpenAsk(model)?.status === 'sending') return model
  return {
    ...model,
    drafts: { ...model.drafts, [key]: change(draftOf(model)) },
    answering: withKey(model.answering, key, null),
  }
}

const withAnswer = (model: AppModel, key: string, change: (answer: Answer) => Answer): AppModel =>
  withDraft(model, (draft) => ({
    ...draft,
    answers: { ...draft.answers, [key]: change(draft.answers[key] ?? emptyAnswer(key)) },
  }))

const sendDraft = (model: AppModel): Out => {
  const row = openAskRowOf(model)
  const key = openAskKey(model)
  if (!row || !key || answeringOpenAsk(model)?.status === 'sending') return { model }
  const draft = draftOf(model)
  return {
    model: { ...model, answering: { ...model.answering, [key]: { status: 'sending' } } },
    commands: [
      SendAnswer.make({
        pairingId: row.pairing.id,
        askId: row.ask.id,
        answers: draftAnswers(row.ask, draft),
        note: draft.note.trim(),
        toChief: row.toChief,
      }),
    ],
  }
}

const askMarkdowns = (ask: PhoneAsk): ReadonlyArray<string> =>
  ask.parts.flatMap((part) => [part.markdown ?? '', part.question?.context ?? ''].filter(Boolean))

const openSeedOf = (model: AppModel): OpenSeedId | undefined => model.seedTrail.at(-1)

export const seedKey = (pairingId: string, seedId: string) => `${pairingId}/${seedId}`

const openSeedKey = (model: AppModel): string | null => {
  const open = openSeedOf(model)
  return open ? seedKey(open.pairingId, open.seedId) : null
}

const seedMarkdowns = (model: AppModel): ReadonlyArray<string> =>
  model.screen === 'seed' && model.seedPage.status === 'loaded'
    ? [model.seedPage.detail.body, ...model.seedPage.detail.log.map((entry) => entry.body)]
    : []

const emptyNote: NoteDraft = { text: '', sending: false, error: '' }

const withNote = (model: AppModel, key: string, change: (note: NoteDraft) => NoteDraft): AppModel => {
  const next = change(model.seedNotes[key] ?? emptyNote)
  return {
    ...model,
    seedNotes: withKey(
      model.seedNotes,
      key,
      next.text === '' && !next.sending && next.error === '' ? null : next,
    ),
  }
}

const showSeed = (model: AppModel, trail: ReadonlyArray<OpenSeedId>): Out => {
  const top = trail.at(-1)
  return {
    model: {
      ...model,
      screen: top ? 'seed' : 'garden',
      seedTrail: trail,
      seedPage: { status: 'loading' },
      seedMove: null,
    },
    commands: top ? [GetSeed.make(top)] : [],
  }
}

const refreshMentions = (model: AppModel): Out => {
  const open = model.openAsk
  const home = model.homes.find((entry) => entry.pairing.id === open?.pairingId)
  if (!open || !home || home.api < 9 || home.status !== 'online') return { model }
  const version = model.mentionVersion + 1
  return {
    model: { ...model, mentionVersion: version, mentions: [], mentionError: '' },
    commands: [GetAskSeedMentions.make({ ...open, version })],
  }
}

const wantDiagrams = (diagrams: AppModel['diagrams'], wanted: Iterable<string>): AppModel['diagrams'] => {
  const kept: Record<string, DiagramState> = {}
  for (const code of wanted) kept[code] = diagrams[code] ?? { status: 'loading' }
  return kept
}

const shownMarkdowns = (homes: ReadonlyArray<Home>, model: AppModel) => [
  ...homes.flatMap((home) => home.asks.flatMap(askMarkdowns)),
  ...seedMarkdowns(model),
]

const loadSeed = (model: AppModel, detail: SeedDetail): AppModel => {
  const shown: AppModel = { ...model, seedPage: { status: 'loaded', detail } }
  const markdowns = shownMarkdowns(shown.homes, shown)
  keepParsed(markdowns)
  return { ...shown, diagrams: wantDiagrams(shown.diagrams, visualsOf(markdowns).diagrams) }
}

const requestsStillWaiting = (
  requests: AppModel['waitRequests'],
  pairingId: string,
  seeds: ReadonlyArray<GardenSeed>,
): AppModel['waitRequests'] => {
  const prefix = waitKey(pairingId, '')
  const stillOpen = new Set(
    seeds.flatMap((seed) => (seed.wait && seed.wait.ended === null ? [waitKey(pairingId, seed.id)] : [])),
  )
  return Object.fromEntries(
    Object.entries(requests).filter(([key]) => !key.startsWith(prefix) || stillOpen.has(key)),
  )
}

const receiveGarden = (model: AppModel, pairingId: string, seeds: ReadonlyArray<GardenSeed>): Out => {
  const received: AppModel = {
    ...model,
    homes: updateHome(model.homes, pairingId, (home) => ({ ...home, garden: seeds })),
    waitRequests: requestsStillWaiting(model.waitRequests, pairingId, seeds),
  }
  const open = openSeedOf(model)
  const page = model.seedPage
  if (model.screen !== 'seed' || open?.pairingId !== pairingId || page.status !== 'loaded')
    return { model: received }
  const listed = seeds.find((seed) => seed.id === open.seedId)
  const wasListed = model.homes
    .find((home) => home.pairing.id === pairingId)
    ?.garden?.some((seed) => seed.id === open.seedId)
  const changed = listed ? JSON.stringify(listed) !== JSON.stringify(page.detail.seed) : wasListed === true
  return { model: received, commands: changed ? [GetSeed.make(open)] : [] }
}

const receiveAsks = (model: AppModel, pairingId: string, asks: ReadonlyArray<PhoneAsk>): Out => {
  const homes = updateHome(model.homes, pairingId, (home) => ({ ...home, asks }))
  const markdowns = shownMarkdowns(homes, model)
  keepParsed(markdowns)
  const listed = new Set(homes.flatMap((home) => home.asks.map((ask) => askKey(home.pairing.id, ask.id))))
  const ofListed = <V>(record: Readonly<Record<string, V>>) =>
    Object.fromEntries(Object.entries(record).filter(([key]) => listed.has(key)))
  const images: Record<string, ImageState> = {}
  const loads: Array<{ pairingId: string; askId: string; src: string }> = []
  for (const home of homes) {
    for (const ask of home.asks) {
      for (const src of visualsOf(askMarkdowns(ask)).images) {
        const key = imageKey(home.pairing.id, ask.id, src)
        const shown = model.images[key]
        const needed = !shown || (shown.status === 'failed' && shown.retry)
        if (home.pairing.id === pairingId && ask.reply === null && needed) {
          loads.push({ pairingId, askId: ask.id, src })
          images[key] = { status: 'loading' }
        } else if (shown) images[key] = shown
      }
    }
  }
  return {
    model: {
      ...model,
      homes,
      images,
      diagrams: wantDiagrams(model.diagrams, visualsOf(markdowns).diagrams),
      drafts: ofListed(model.drafts),
      answering: ofListed(model.answering),
    },
    commands: loads.map((load) => LoadImage.make(load)),
  }
}

const withWaitRequest = (model: AppModel, key: string, request: WaitRequest | null): AppModel => ({
  ...model,
  waitRequests: withKey(model.waitRequests, key, request),
})

const sendWaitEnd = (model: AppModel, pairingId: string, seedId: string, action: WaitAction): Out => {
  const key = waitKey(pairingId, seedId)
  return model.waitRequests[key]?.status === 'sending'
    ? { model }
    : {
        model: withWaitRequest(model, key, { status: 'sending', action }),
        commands: [EndWait.make({ key, pairingId, seedId, action })],
      }
}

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
    case 'Asks':
      return AppMessage.ReceivedAsks({ pairingId, asks: event.asks.map(fromHomeGatewayAsk) })
    case 'Garden':
      return AppMessage.ReceivedGarden({ pairingId, seeds: event.seeds.map(fromHomeGatewaySeed) })
    case 'SeedChanged':
      return AppMessage.ChangedSeed({ pairingId, seedId: event.seedId })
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

export const swipeBackWidths = Subscription.make(
  'swipe-back-widths',
  Stream.unwrap(
    Effect.map(Native.Device, (device) =>
      device.os === 'ios'
        ? Stream.concat(Stream.fromEffect(Dimensions.get), Dimensions.changes)
        : Stream.empty,
    ),
  ).pipe(Stream.map(({ window }) => AppMessage.MeasuredSwipeBack({ width: window.width }))),
)

const clock = Subscription.make(
  'clock',
  Stream.tick('30 seconds').pipe(
    Stream.mapEffect(() => Clock.currentTimeMillis),
    Stream.map((now) => AppMessage.Ticked({ now })),
  ),
)

const openAsk = (model: AppModel, pairingId: string, askId: string): Out =>
  refreshMentions({
    ...model,
    screen: 'ask',
    openAsk: { pairingId, askId },
    seedTrail: [],
    copied: null,
    followsOpen: false,
    mentions: [],
    mentionError: '',
  })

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

const ticks = (model: AppModel) =>
  model.screen === 'seed' ||
  model.homes.some(
    (home) =>
      home.asks.length > 0 ||
      home.sessions.some((session) => session.waitingSince !== null) ||
      (home.garden ?? []).some(
        (seed) =>
          seed.wait !== null &&
          (seed.wait.ended === null || model.now - seed.wait.ended.at < endedWaitShownMs),
      ),
  )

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

const waitedAgo = (since: number, now: number) => {
  const waited = waitedFor(since, now)
  return waited === 'now' ? 'just now' : `${waited} ago`
}

const launchFailed = (session: QueueSession) => session.launch !== null && session.launch.error !== null

const homeStatusLabel: Record<HomeRow['status'], string> = {
  connecting: 'connecting…',
  home_offline: 'offline',
  unreachable: 'unreachable',
  closed: 'not allowed',
}

const AppDef = Native.component({ name: 'App', model: AppModel, message: AppMessage })

const launchText = (launch: SessionLaunch) =>
  launch.error === null ? launch.step : `${launch.step} failed: ${launch.error}`

const LaunchLine = (h: H, palette: Palette, launch: SessionLaunch | null) =>
  launch === null ? null : Line(h, launch.error === null ? palette.muted : palette.error, launchText(launch))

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
  return Row(
    h,
    palette,
    row.key,
    AppMessage.PressedSession({ pairingId: row.pairing.id, sessionId: session.id }),
  ).children(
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

const Unreadable = (h: H, model: AppModel, palette: Palette) =>
  model.unreadablePairings === ''
    ? null
    : h.text
        .prop('accessibilityRole', 'alert')
        .style({ fontSize: 14, color: palette.error, marginHorizontal: 4, marginTop: 12 })
        .children(model.unreadablePairings)

const PairHint = (h: H, model: AppModel, palette: Palette) =>
  h.view.children(
    Unreadable(h, model, palette),
    Empty(
      h,
      palette,
      'Pair this phone with attn to see your agents here.',
      'On your computer, open attn → Settings → Phones and choose Pair.',
    ),
    PrimaryButton(h, palette, 'Pair a home', AppMessage.PressedPairingsTab(), false),
  )

const waitsOf = (model: AppModel) =>
  waitSections(
    model.homes.map((home) => ({
      pairing: home.pairing,
      live: home.status === 'online',
      garden: home.garden,
    })),
    model.now,
  )

const QueueScreen = (h: H, model: AppModel, palette: Palette) => {
  if (!model.loaded) return h.view
  if (model.homes.length === 0) return PairHint(h, model, palette)
  const queue = buildQueue(model.homes)
  const asks = askRows(model.homes)
  const waits = waitsOf(model)
  const sessions = (rows: ReadonlyArray<SessionRow>) =>
    rows.map((row) => SessionEntry(h, palette, row, model.now))
  const entries =
    queue.crew.length +
    asks.length +
    queue.waiting.length +
    queue.working.length +
    queue.rest.length +
    waits.open.length +
    waits.ended.length +
    queue.offline.length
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
    Section(
      h,
      palette,
      'Asks',
      asks.map((row) => AskEntry(h, palette, row, waitedFor(row.ask.createdAt, model.now))),
    ),
    Section(h, palette, 'Your turn', sessions(queue.waiting)),
    Section(h, palette, 'Working', sessions(queue.working)),
    Section(h, palette, 'Other agents', sessions(queue.rest)),
    Section(
      h,
      palette,
      'Waiting',
      waits.open.map((row) => OpenWaitEntry(h, palette, row, model.waitRequests[row.key], model.now)),
    ),
    Section(
      h,
      palette,
      'Ended today',
      waits.ended.map((row) => EndedWaitEntry(h, palette, row, model.now, waitedAgo)),
    ),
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
                  Title(h, palette, palette.text, where(home.pairing), false),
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

const imageShown = (model: AppModel, src: string): ImageShown => {
  const open = model.openAsk
  const key = open ? imageKey(open.pairingId, open.askId, src) : ''
  const shown = model.images[key]
  if (!shown || shown.status === 'loading') return { status: 'loading' }
  return shown.status === 'loaded' ? { ...shown, key } : { status: 'failed', message: shown.message }
}

const diagramShown =
  (model: AppModel) =>
  (code: string): DiagramState =>
    model.diagrams[code] ?? { status: 'loading' }

const askContext = (model: AppModel, palette: Palette, row: AskRow): MarkdownContext => ({
  palette,
  image: (src) => imageShown(model, src),
  diagram: diagramShown(model),
  mentions: createSeedMentionIndex(model.mentions),
  openMention: (seedId) => AppMessage.PressedSeed({ pairingId: row.pairing.id, seedId }),
  files: new Map(row.ask.files.map((file) => [file.text, file])),
  commands: {
    place: (address) =>
      (address ? row.ask.commands.find((command) => command.text === address) : undefined) ?? row.ask.runsAt,
    copied: (text) => (model.copied?.text === text ? { failure: model.copied.failure } : null),
  },
})

const OpenAskScreen = (h: H, model: AppModel, palette: Palette) => {
  const row = openAskRowOf(model)
  const answering = answeringOpenAsk(model)
  return AskScreen(
    h,
    palette,
    row ? askContext(model, palette, row) : plainContext(palette, diagramShown(model)),
    {
      row,
      draft: draftOf(model),
      sending: answering?.status === 'sending',
      error: answering?.status === 'failed' ? answering.message : model.mentionError,
      followsOpen: model.followsOpen,
    },
    model.now,
    waitedFor,
  )
}

const GardenTab = (h: H, model: AppModel, palette: Palette, scroll: Scroll, notes: Content) => {
  if (!model.loaded) return scroll.children(notes)
  if (model.homes.length === 0) return scroll.children(notes, PairHint(h, model, palette))
  return GardenList(
    h,
    palette,
    model.homes.map((home) => ({
      pairing: home.pairing,
      seeds: home.garden,
      status: home.status,
      reason: home.reason,
      tooOld: home.api > 0 && home.api < homeGardenApi,
    })),
    scroll,
    notes,
  )
}

const OpenSeedScreen = (h: H, model: AppModel, palette: Palette) => {
  const open = openSeedOf(model)
  const home = model.homes.find((candidate) => candidate.pairing.id === open?.pairingId)
  if (!open || !home) return Line(h, palette.muted, 'This seed is gone.')
  return SeedScreen(
    h,
    palette,
    plainContext(palette, diagramShown(model)),
    {
      pairing: home.pairing,
      live: home.status === 'online',
      page: model.seedPage,
      note: model.seedNotes[seedKey(open.pairingId, open.seedId)] ?? emptyNote,
      move: model.seedMove,
      now: model.now,
    },
    waitedFor,
  )
}

const screenTitle = {
  queue: 'Queue',
  pairings: 'Pairings',
  session: 'Session',
  ask: 'Ask',
  garden: 'Garden',
  seed: 'Seed',
} as const

const backLabel = (model: AppModel): string | null => {
  if (model.screen === 'ask') return '‹ Queue'
  if (model.screen !== 'seed') return null
  const parent = model.seedTrail.at(-2)
  if (!parent) return model.openAsk ? '‹ Ask' : '‹ Garden'
  const shown = model.homes
    .find((home) => home.pairing.id === parent.pairingId)
    ?.garden?.find((seed) => seed.id === parent.seedId)
  return `‹ ${shown?.title ?? 'Back'}`
}

const waitingCount = (model: AppModel) => waitingAgents(buildQueue(model.homes)) + askRows(model.homes).length

const openHome = (model: AppModel) =>
  model.homes.find((home) => home.pairing.id === model.openSession?.pairingId)

const unlistedSessionText = (model: AppModel, home: Home | undefined): string => {
  if (!home) return model.loaded ? 'This session is gone.' : 'Connecting…'
  if (home.listed) return 'This session is gone.'
  return home.status === 'connecting' || home.status === 'online'
    ? `Connecting to ${home.pairing.homeName}…`
    : home.reason
}

const keyLabels: Record<TerminalKey, string> = {
  Esc: 'Esc',
  Up: '↑',
  Down: '↓',
  Enter: '⏎',
  '1': '1',
  '2': '2',
  '3': '3',
  Tab: 'Tab',
  CtrlC: '^C',
  ShiftTab: '⇧Tab',
}

const islandMessage =
  (homeName: string) =>
  (event: IslandEvent): AppMessage => {
    switch (event._tag) {
      case 'Status':
        return AppMessage.ChangedTerminalStatus({ text: event.text })
      case 'Tapped':
        return AppMessage.TappedTerminal()
      case 'NotSent':
        return AppMessage.ChangedTerminalStatus({ text: notConnected(homeName) })
    }
  }

const barLooks = {
  key: { box: { flex: 1, minWidth: 0 }, text: { fontFamily: 'monospace' } },
  hide: { box: { flexGrow: 0, flexShrink: 0, paddingHorizontal: 10 }, text: { fontWeight: '600' } },
} as const

const BarButton = (
  h: H,
  palette: Palette,
  look: keyof typeof barLooks,
  label: string,
  onPress: AppMessage,
  disabled: boolean,
) =>
  Pressable(h, { onPress, props: { disabled, pressedStyle: { backgroundColor: palette.line } } })
    .key(label)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .prop('accessibilityState', { disabled })
    .style({
      ...barLooks[look].box,
      paddingVertical: 10,
      alignItems: 'center',
      borderRadius: 8,
      backgroundColor: palette.surface,
      opacity: disabled ? 0.4 : 1,
    })
    .children(
      h.text
        .prop('numberOfLines', 1)
        .prop('adjustsFontSizeToFit', true)
        .style({ ...barLooks[look].text, fontSize: 14, color: palette.text })
        .children(label),
    )

const SessionPlaceholder = (h: H, palette: Palette, text: string) =>
  h.view
    .style({ flex: 1, justifyContent: 'center', padding: 24 })
    .children(h.text.style({ fontSize: 15, color: palette.muted, textAlign: 'center' }).children(text))

const SessionScreen = (h: H, model: AppModel, palette: Palette) => {
  const open = model.openSession
  const home = openHome(model)
  const session = home?.sessions.find((candidate) => candidate.id === open?.sessionId)
  const back = QuietButton(h, palette, '‹ Queue', AppMessage.PressedBack())
  const live = home?.status === 'online' && session?.offline === false
  const connecting = home?.status === 'connecting' && session?.offline === false
  const header = (title: ReturnType<typeof Main> | null) =>
    h.view
      .style({
        flexDirection: 'row',
        alignItems: 'center',
        gap: 12,
        paddingHorizontal: 12,
        paddingVertical: 8,
        borderBottomWidth: 1,
        borderBottomColor: palette.line,
      })
      .children(back, title)
  if (!open || !home || !session) {
    return h.view
      .style({ flex: 1 })
      .children(header(null), SessionPlaceholder(h, palette, unlistedSessionText(model, home)))
  }
  const composer = model.composers[composerKey(open)] ?? emptyComposer
  const tooOld = home.api > 0 && home.api < homeTerminalApi
  const showsTerminal = !tooOld && session.terminalId !== null
  const terminal = tooOld
    ? SessionPlaceholder(
        h,
        palette,
        `attn on ${home.pairing.homeName} is too old to open terminals from a phone. Update it to the latest attn.`,
      )
    : session.terminalId === null
      ? SessionPlaceholder(
          h,
          palette,
          session.launch ? launchText(session.launch) : 'This session has no terminal.',
        )
      : TerminalWebView(open.pairingId, session.terminalId)
          .key(`${open.pairingId}/${session.terminalId}`)
          .prop('testID', 'terminal')
          .style({ flex: 1, backgroundColor: '#1e1e1e' })
          .onMount(
            TerminalIsland({
              pairingId: open.pairingId,
              terminalId: session.terminalId,
              scrollToBottom: session.scrollToBottom,
            }).pipe(Mount.map(islandMessage(home.pairing.homeName))),
          )
  return KeyboardAvoidingView(h, {
    view: (avoiding) =>
      avoiding.root(h.view.style({ flex: 1 })).children(
        header(
          Main(h).children(
            Title(
              h,
              palette,
              palette.text,
              session.crewMemberName ?? (session.title || session.id),
              session.chief,
            ),
            Line(
              h,
              palette.muted,
              `${live ? (launchFailed(session) ? 'failed' : stateLabel[session.state]) : connecting ? 'connecting…' : 'offline'} · ${where(home.pairing, session.host)}`,
            ),
          ),
        ),
        terminal,
        live || connecting
          ? null
          : h.text
              .prop('testID', 'home-offline')
              .style({ fontSize: 13, color: palette.error, paddingHorizontal: 12, paddingTop: 6 })
              .children(
                `${home.reason || `${home.pairing.homeName} is not connected`}. Keys and Send work again when it is back.`,
              ),
        model.terminalStatus
          ? h.text
              .prop('testID', 'terminal-status')
              .style({ fontSize: 13, color: palette.muted, paddingHorizontal: 12, paddingTop: 6 })
              .children(model.terminalStatus)
          : null,
        h.view
          .style({ flexDirection: 'row', gap: 4, paddingHorizontal: 6, paddingTop: 6 })
          .children(
            model.keyboardHeight > 0
              ? BarButton(h, palette, 'hide', 'Hide', AppMessage.PressedHideKeyboard(), false)
              : null,
            ...terminalKeys.map((key) =>
              BarButton(
                h,
                palette,
                'key',
                keyLabels[key],
                AppMessage.PressedKey({ key }),
                !(live && showsTerminal),
              ),
            ),
          ),
        composer.note
          ? h.text
              .prop('accessibilityRole', 'alert')
              .style({ fontSize: 13, color: palette.error, paddingHorizontal: 12, paddingTop: 6 })
              .children(composer.note)
          : null,
        h.view.style({ flexDirection: 'row', alignItems: 'flex-end', gap: 8, padding: 8 }).children(
          h.input
            .value(composer.text)
            .placeholder('Reply to the agent…')
            .prop('multiline', true)
            .prop('accessibilityLabel', 'Reply to the agent')
            .prop('placeholderTextColor', palette.muted)
            .style({
              flex: 1,
              maxHeight: 120,
              borderWidth: 1,
              borderColor: palette.line,
              borderRadius: 12,
              paddingHorizontal: 12,
              paddingVertical: 8,
              fontSize: 15,
              color: palette.text,
              backgroundColor: palette.surface,
            })
            .on('input', ({ value }) => AppMessage.ChangedComposer({ value })),
          Pressable(h, {
            onPress: AppMessage.SubmittedComposer(),
            props: { disabled: composer.sending || !(live && showsTerminal), pressedStyle: { opacity: 0.7 } },
          })
            .prop('accessibilityRole', 'button')
            .prop('accessibilityLabel', composer.sending ? 'Sending…' : 'Send')
            .prop('accessibilityState', { disabled: composer.sending || !(live && showsTerminal) })
            .style({
              backgroundColor: palette.accent,
              opacity: composer.sending || !(live && showsTerminal) ? 0.5 : 1,
              borderRadius: 12,
              paddingVertical: 10,
              paddingHorizontal: 16,
            })
            .children(
              h.text
                .style({ color: 'white', fontSize: 15, fontWeight: '600' })
                .children(composer.sending ? 'Sending…' : 'Send'),
            ),
        ),
      ),
  })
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

// Past the tallest bottom inset: the 34 pt home indicator on a Face ID iPhone,
// 48 dp of Android's three-button navigation.
const bottomInsetReach = 200

const TabBarSurfacePastBottomEdge = (h: H, palette: Palette) =>
  h.view.style({
    position: 'absolute',
    top: '100%',
    left: 0,
    right: 0,
    height: bottomInsetReach,
    backgroundColor: palette.surface,
  })

const ZoomView = (h: H, model: AppModel, palette: Palette) =>
  model.zoom === null
    ? null
    : Modal(h, { onRequestClose: AppMessage.PressedCloseZoom(), animationType: 'fade' }).children(
        SwipeBack(h, model.swipeBackWidth, 'zoom', SafeArea(h))
          .prop('testID', 'zoom')
          .style({ flex: 1, backgroundColor: palette.page })
          .children(
            h.view
              .style({
                flexDirection: 'row',
                justifyContent: 'flex-end',
                paddingHorizontal: 16,
                paddingVertical: 12,
              })
              .children(QuietButton(h, palette, 'Done', AppMessage.PressedCloseZoom())),
            webView
              .prop(
                'html',
                zoomPage(model.zoom.kind === 'image' ? model.zoom : { svg: model.zoom.svg }, palette.page),
              )
              .style({ flex: 1, backgroundColor: palette.page }),
          ),
      )

const DiagramRenderers = (h: H, model: AppModel) => {
  const loading = Object.entries(model.diagrams).filter(([, shown]) => shown.status === 'loading')
  return loading.length === 0
    ? null
    : h.view
        .prop('pointerEvents', 'none')
        .style({ position: 'absolute', left: 0, right: 0, top: 0, height: 1, opacity: 0 })
        .children(
          ...loading.slice(0, 1).map(([code]) =>
            webView
              .key(code)
              .prop('testID', 'diagram-renderer')
              .prop('html', rendererPage(code, model.dark))
              .style({ width: '100%', height: 1 })
              .on('message', ({ data }: { readonly data: string }) => {
                const rendered = readRendered(data)
                return 'svg' in rendered
                  ? AppMessage.RenderedDiagram({ code, ...rendered })
                  : AppMessage.FailedDiagram({ code, message: rendered.error })
              }),
          ),
        )
}

const ScreenView = (h: H, model: AppModel, palette: Palette) => {
  const scroll = h.scroll
    .style({ flex: 1 })
    .prop('contentContainerStyle', { paddingHorizontal: 16, paddingBottom: 24 })
    .prop('keyboardShouldPersistTaps', 'handled')
  const notes = PushNotes(h, model, palette)
  switch (model.screen) {
    case 'queue':
      return scroll.children(notes, QueueScreen(h, model, palette))
    case 'ask':
      return scroll.children(notes, OpenAskScreen(h, model, palette))
    case 'garden':
      return GardenTab(h, model, palette, scroll, notes)
    case 'seed':
      return scroll.children(notes, OpenSeedScreen(h, model, palette))
    case 'pairings':
      return scroll.children(notes, PairingsScreen(h, model, palette))
  }
}

export const initialModel: AppModel = {
  screen: 'queue',
  openSession: null,
  composers: {},
  terminalStatus: '',
  keyboardHeight: 0,
  swipeBackWidth: null,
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
  openAsk: null,
  drafts: {},
  answering: {},
  followsOpen: false,
  mentionVersion: 0,
  mentions: [],
  mentionError: '',
  images: {},
  diagrams: {},
  zoom: null,
  copied: null,
  seedTrail: [],
  seedPage: { status: 'loading' },
  seedNotes: {},
  seedMove: null,
  waitRequests: {},
  pushToken: null,
  pushNote: '',
  pushRefusals: {},
}

export const AppNoDeps = AppDef.make({
  init: ($) => $.set(initialModel).run(LoadPairings.make()),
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
      const open = openSeedOf($.model)
      const home = homes.find((candidate) => candidate.pairing.id === pairingId)
      return $.evolve({ homes, forgets: (forgets) => withKey(forgets, pairingId, null) }).run(
        ...(renamed ? [save(homes)] : []),
        ...(home && $.model.pushToken ? registerWith([home.pairing], $.model.pushToken) : []),
        ...($.model.screen === 'seed' && open?.pairingId === pairingId ? [GetSeed.make(open)] : []),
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
    ReceivedAsks: ($, { pairingId, asks }) => {
      const out = receiveAsks($.model, pairingId, asks)
      return $.set(out.model).run(...(out.commands ?? []))
    },
    ReceivedGarden: ($, { pairingId, seeds }) => {
      const received = receiveGarden($.model, pairingId, seeds)
      const out =
        $.model.screen === 'ask' && $.model.openAsk?.pairingId === pairingId
          ? refreshMentions(received.model)
          : received
      return $.set(out.model).run(...(out.commands ?? []))
    },
    ChangedSeed: ($, { pairingId, seedId }) => {
      if ($.model.screen === 'ask' && $.model.openAsk?.pairingId === pairingId) {
        const out = refreshMentions($.model)
        return $.set(out.model).run(...(out.commands ?? []))
      }
      return $.model.screen === 'seed' && openSeedKey($.model) === seedKey(pairingId, seedId)
        ? $.set($.model).run(GetSeed.make({ pairingId, seedId }))
        : $.model
    },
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
        forgets: (forgets) => withKey(forgets, pairingId, null),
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
        forgets: (forgets) => withKey(forgets, pairing.id, null),
        pairingFlow: 'idle',
        pairingMessage: `Paired with ${pairing.homeName} · ${pairing.profileName}`,
        typedCode: '',
        screen: 'queue',
      }).run(save(homes))
    },
    FailedPair: ($, { message }) => $.evolve({ pairingFlow: 'failed', pairingMessage: message }),
    PressedQueueTab: ($) => $.evolve({ screen: 'queue', openAsk: null, zoom: null }),
    PressedGardenTab: ($) =>
      $.evolve({ screen: 'garden', seedTrail: [], seedMove: null, openAsk: null, zoom: null }),
    PressedPairingsTab: ($) => $.evolve({ screen: 'pairings' }),
    StartedSwipeBack: ($) => $.model,
    MeasuredSwipeBack: ($, { width }) => $.evolve({ swipeBackWidth: width }),
    PressedBack: ($) => {
      const model = $.model
      if (model.zoom !== null) return $.evolve({ zoom: null })
      if (model.screen === 'seed') {
        const out =
          model.seedTrail.length === 1 && model.openAsk
            ? refreshMentions({ ...model, screen: 'ask', seedTrail: [] })
            : showSeed(model, model.seedTrail.slice(0, -1))
        return $.set(out.model).run(...(out.commands ?? []))
      }
      if (model.screen === 'session')
        return $.evolve({ screen: 'queue', openSession: null }).run(hideKeyboard)
      return $.evolve({ screen: 'queue', openAsk: null })
    },
    PressedForget: ($, { pairingId }) => {
      const home = $.model.homes.find((candidate) => candidate.pairing.id === pairingId)
      if (!home || (home.status === 'closed' && home.revoked)) {
        const fields = forgotten($.model, pairingId)
        return $.evolve(fields).run(save(fields.homes))
      }
      if ($.model.forgets[pairingId]?.status === 'revoking') return $.model
      return home.status === 'online' && home.api >= homeForgetApi
        ? $.evolve({ forgets: (forgets) => withKey(forgets, pairingId, { status: 'revoking' }) }).run(
            RevokePairing.make({ pairingId }),
          )
        : $.evolve({
            forgets: (forgets) =>
              withKey(forgets, pairingId, { status: 'unrevoked', message: whyUnrevoked(home) }),
          })
    },
    PressedForgetAnyway: ($, { pairingId }) => {
      const fields = forgotten($.model, pairingId)
      return $.evolve(fields).run(save(fields.homes))
    },
    PressedKeepPairing: ($, { pairingId }) =>
      $.evolve({ forgets: (forgets) => withKey(forgets, pairingId, null) }),
    SucceededRevokePairing: ($, { pairingId }) => {
      const fields = forgotten($.model, pairingId)
      return $.evolve(fields).run(save(fields.homes))
    },
    FailedRevokePairing: ($, { pairingId, message }) => {
      const home = $.model.homes.find((candidate) => candidate.pairing.id === pairingId)
      return home && $.model.forgets[pairingId]
        ? $.evolve({
            forgets: (forgets) =>
              withKey(forgets, pairingId, {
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
    SucceededStartCrewMember: ($, { key }) =>
      $.evolve({ crewStarts: (starts) => withKey(starts, key, null) }),
    FailedStartCrewMember: ($, { key, message }) =>
      $.evolve({ crewStarts: (starts) => ({ ...starts, [key]: { status: 'refused' as const, message } }) }),
    PressedAsk: ($, { pairingId, askId }) => {
      const out = openAsk($.model, pairingId, askId)
      return $.set(out.model).run(...(out.commands ?? []))
    },
    PressedFollows: ($) => $.evolve({ followsOpen: (open) => !open }),
    PressedChoice: ($, { key, label }) => {
      const ask = openAskOf($.model)
      const question = ask?.parts.find((part) => part.question?.key === key)?.question
      if (!ask || !question || answeringOpenAsk($.model)?.status === 'sending') return $.model
      const picked = withAnswer($.model, key, (answer) =>
        question.kind === 'one'
          ? { ...answer, picked: [label], other: '' }
          : {
              ...answer,
              picked: answer.picked.includes(label)
                ? answer.picked.filter((value) => value !== label)
                : [...answer.picked, label],
            },
      )
      if (!answersInOneTap(ask)) return picked
      const out = sendDraft(picked)
      return $.set(out.model).run(...(out.commands ?? []))
    },
    UpdatedOther: ($, { key, value }) => {
      const question = openAskOf($.model)?.parts.find((part) => part.question?.key === key)?.question
      return withAnswer($.model, key, (answer) =>
        question?.kind === 'one' && value.trim() !== ''
          ? { ...answer, other: value, picked: [] }
          : { ...answer, other: value },
      )
    },
    UpdatedText: ($, { key, value }) => withAnswer($.model, key, (answer) => ({ ...answer, text: value })),
    UpdatedAnswerNote: ($, { value }) => withDraft($.model, (draft) => ({ ...draft, note: value })),
    PressedAcceptRecommended: ($) => {
      const ask = openAskOf($.model)
      if (!ask || answeringOpenAsk($.model)?.status === 'sending') return $.model
      return withDraft($.model, (draft) => ({
        ...draft,
        answers: {
          ...draft.answers,
          ...Object.fromEntries(recommendedAnswers(ask).map((answer) => [answer.key, answer])),
        },
      }))
    },
    PressedSend: ($) => {
      const out = sendDraft($.model)
      return $.set(out.model).run(...(out.commands ?? []))
    },
    SucceededSendAnswer: ($, { pairingId, askId }) => {
      const key = askKey(pairingId, askId)
      const stillOpen = $.model.openAsk?.pairingId === pairingId && $.model.openAsk.askId === askId
      return $.evolve({
        answering: (answering) => withKey(answering, key, null),
        drafts: (drafts) => withKey(drafts, key, null),
        screen: (screen) => (stillOpen ? 'queue' : screen),
        openAsk: (open) => (stillOpen ? null : open),
      })
    },
    FailedSendAnswer: ($, { pairingId, askId, message }) =>
      $.evolve({
        answering: (answering) => ({
          ...answering,
          [askKey(pairingId, askId)]: { status: 'failed' as const, message: `Not sent: ${message}` },
        }),
      }),
    SucceededGetAskSeedMentions: ($, { pairingId, askId, version, mentions }) =>
      $.model.openAsk?.pairingId === pairingId &&
      $.model.openAsk.askId === askId &&
      $.model.mentionVersion === version
        ? $.evolve({ mentions, mentionError: '' })
        : $.model,
    FailedGetAskSeedMentions: ($, { pairingId, askId, version, message }) =>
      $.model.openAsk?.pairingId === pairingId &&
      $.model.openAsk.askId === askId &&
      $.model.mentionVersion === version
        ? $.evolve({ mentions: [], mentionError: message })
        : $.model,
    SucceededLoadImage: ($, { key, url }) =>
      $.model.images[key]
        ? $.evolve({
            images: (images) => ({
              ...images,
              [key]: { status: 'loaded' as const, url, width: 0, height: 0 },
            }),
          })
        : $.model,
    FailedLoadImage: ($, { key, message, retry }) =>
      $.model.images[key]
        ? $.evolve({
            images: (images) => ({ ...images, [key]: { status: 'failed' as const, message, retry } }),
          })
        : $.model,
    LoadedImageView: ($, { key, width, height }) => {
      const shown = $.model.images[key]
      return shown?.status === 'loaded' && (shown.width !== width || shown.height !== height)
        ? $.evolve({ images: (images) => ({ ...images, [key]: { ...shown, width, height } }) })
        : $.model
    },
    RenderedDiagram: ($, { code, svg, width, height }) =>
      $.model.diagrams[code]
        ? $.evolve({
            diagrams: (diagrams) => ({
              ...diagrams,
              [code]: { status: 'rendered' as const, svg, width, height },
            }),
          })
        : $.model,
    FailedDiagram: ($, { code, message }) =>
      $.model.diagrams[code]
        ? $.evolve({
            diagrams: (diagrams) => ({ ...diagrams, [code]: { status: 'failed' as const, message } }),
          })
        : $.model,
    PressedCopy: ($, { text }) => $.evolve({ copied: null }).run(CopyText.make({ text })),
    SucceededCopyText: ($, { text }) => $.evolve({ copied: { text, failure: null } }),
    FailedCopyText: ($, { text, message }) => $.evolve({ copied: { text, failure: message } }),
    PressedLink: ($, { url }) => $.set($.model).run(Linking.Open.make({ url }).pipe(Command.asNoop)),
    PressedImage: ($, { url, alt }) => $.evolve({ zoom: { kind: 'image' as const, url, alt } }),
    PressedDiagram: ($, { svg }) => $.evolve({ zoom: { kind: 'diagram' as const, svg } }),
    PressedCloseZoom: ($) => $.evolve({ zoom: null }),
    PressedSeed: ($, { pairingId, seedId }) => {
      const out = showSeed($.model, [
        ...($.model.screen === 'ask' ? [] : $.model.seedTrail),
        { pairingId, seedId },
      ])
      return $.set(out.model).run(...(out.commands ?? []))
    },
    SucceededGetSeed: ($, { pairingId, seedId, detail }) =>
      openSeedKey($.model) === seedKey(pairingId, seedId) ? loadSeed($.model, detail) : $.model,
    FailedGetSeed: ($, { pairingId, seedId, message }) =>
      openSeedKey($.model) === seedKey(pairingId, seedId) && $.model.seedPage.status !== 'loaded'
        ? $.evolve({ seedPage: { status: 'failed' as const, message } })
        : $.model,
    PressedReloadSeed: ($) => {
      const out = showSeed($.model, $.model.seedTrail)
      return $.set(out.model).run(...(out.commands ?? []))
    },
    UpdatedSeedNote: ($, { value }) => {
      const key = openSeedKey($.model)
      return key ? withNote($.model, key, (note) => ({ ...note, text: value, error: '' })) : $.model
    },
    PressedAddNote: ($) => {
      const open = openSeedOf($.model)
      const key = openSeedKey($.model)
      if (!open || !key) return $.model
      const note = $.model.seedNotes[key] ?? emptyNote
      if (note.sending || note.text.trim() === '') return $.model
      return $.set(withNote($.model, key, () => ({ ...note, sending: true, error: '' }))).run(
        AddNote.make({ key, ...open, body: note.text.trim() }),
      )
    },
    SucceededAddNote: ($, { key, text }) => {
      const open = openSeedOf($.model)
      const noted = withNote($.model, key, (note) =>
        note.text.trim() === text ? emptyNote : { ...note, sending: false },
      )
      return open && openSeedKey($.model) === key ? $.set(noted).run(GetSeed.make(open)) : noted
    },
    FailedAddNote: ($, { key, message }) =>
      withNote($.model, key, (note) => ({ ...note, sending: false, error: `Not added: ${message}` })),
    PressedMove: ($, { verb }) => $.evolve({ seedMove: { verb, text: '', sending: false, error: '' } }),
    UpdatedMoveText: ($, { value }) =>
      $.evolve({ seedMove: (move) => (move && !move.sending ? { ...move, text: value, error: '' } : move) }),
    PressedCancelMove: ($) => $.evolve({ seedMove: (move) => (move?.sending ? move : null) }),
    PressedConfirmMove: ($) => {
      const open = openSeedOf($.model)
      const key = openSeedKey($.model)
      const move = $.model.seedMove
      if (!open || !key || !move || move.sending || move.text.trim() === '') return $.model
      return $.evolve({ seedMove: { ...move, sending: true, error: '' } }).run(
        MoveSeed.make({ key, ...open, verb: move.verb, text: move.text.trim() }),
      )
    },
    SucceededMoveSeed: ($, { key }) => {
      const open = openSeedOf($.model)
      return open && openSeedKey($.model) === key
        ? $.evolve({ seedMove: null }).run(GetSeed.make(open))
        : $.model
    },
    FailedMoveSeed: ($, { key, message }) =>
      openSeedKey($.model) === key
        ? $.evolve({
            seedMove: (move) => (move ? { ...move, sending: false, error: `Not moved: ${message}` } : move),
          })
        : $.model,
    PressedWakeNow: ($, { pairingId, seedId }) => {
      const out = sendWaitEnd($.model, pairingId, seedId, 'wake_now')
      return $.set(out.model).run(...(out.commands ?? []))
    },
    PressedCancelWait: ($, { pairingId, seedId }) =>
      $.model.waitRequests[waitKey(pairingId, seedId)]?.status === 'sending'
        ? $.model
        : withWaitRequest($.model, waitKey(pairingId, seedId), { status: 'confirming_cancel' }),
    PressedKeepWaiting: ($, { pairingId, seedId }) =>
      withWaitRequest($.model, waitKey(pairingId, seedId), null),
    PressedConfirmCancelWait: ($, { pairingId, seedId }) => {
      const out = sendWaitEnd($.model, pairingId, seedId, 'cancel')
      return $.set(out.model).run(...(out.commands ?? []))
    },
    SucceededEndWait: ($, { key }) => withWaitRequest($.model, key, null),
    FailedEndWait: ($, { key, message }) => withWaitRequest($.model, key, { status: 'refused', message }),
    ReceivedPushToken: ($, { pushToken }) =>
      $.evolve({ pushToken, pushNote: '' }).run(
        ...registerWith(
          $.model.homes.filter((home) => home.status === 'online').map((home) => home.pairing),
          pushToken,
        ),
      ),
    RefusedPush: ($, { message }) => $.evolve({ pushNote: message }),
    RegisteredPush: ($, { homeKey }) =>
      $.evolve({ pushRefusals: (refusals) => withKey(refusals, homeKey, null) }),
    FailedPush: ($, { homeKey, message }) =>
      $.evolve({ pushRefusals: (refusals) => ({ ...refusals, [homeKey]: message }) }),
    TappedNotification: ($, { pairingId, sessionId, askId }) => {
      if (askId === '')
        return sessionId === ''
          ? $.evolve({ screen: 'queue', openSession: null, openAsk: null, seedTrail: [], zoom: null })
          : $.evolve(sessionShown({ pairingId, sessionId }))
      const out = openAsk({ ...$.model, openSession: null, zoom: null }, pairingId, askId)
      return $.set(out.model).run(...(out.commands ?? []))
    },
    PressedSession: ($, { pairingId, sessionId }) => $.evolve(sessionShown({ pairingId, sessionId })),
    ChangedComposer: ($, { value }) => {
      const open = $.model.openSession
      return open === null
        ? $.model
        : $.evolve({
            composers: (composers) =>
              withComposer(composers, composerKey(open), (composer) => ({ ...composer, text: value })),
          })
    },
    SubmittedComposer: ($) => {
      const open = $.model.openSession
      if (open === null) return $.model
      const key = composerKey(open)
      const composer = $.model.composers[key] ?? emptyComposer
      if (composer.sending || composer.text.trim() === '') return $.model
      return $.evolve({
        composers: (composers) =>
          withComposer(composers, key, () => ({ ...composer, sending: true, note: '' })),
      }).run(SendPrompt.make({ key, ...open, text: composer.text }))
    },
    DeliveredPrompt: ($, { key, text }) =>
      $.evolve({
        composers: (composers) =>
          withComposer(composers, key, (composer) =>
            composer.text === text ? emptyComposer : { ...composer, sending: false, note: '' },
          ),
      }),
    FailedPrompt: ($, { key, message }) =>
      $.evolve({
        composers: (composers) =>
          withComposer(composers, key, (composer) => ({ ...composer, sending: false, note: message })),
      }),
    PressedKey: ($, { key }) => $.run(SendKey.make({ key })),
    PressedHideKeyboard: ($) => $.run(hideKeyboard),
    TappedTerminal: ($) => ($.model.keyboardHeight > 0 ? $.run(hideKeyboard) : $.model),
    ChangedKeyboard: ($, { height }) => $.evolve({ keyboardHeight: height }),
    ChangedTerminalStatus: ($, { text }) => $.evolve({ terminalStatus: text }),
  },
  subscriptions: ({ model }) => [
    AppState.onChange((state) => AppMessage.ChangedAppState({ state })),
    Appearance.onChange((scheme) => AppMessage.ChangedColorScheme({ scheme })),
    StatusBar.configure({ style: model.dark ? 'light-content' : 'dark-content' }),
    (model.screen === 'session' ||
      model.screen === 'ask' ||
      model.screen === 'seed' ||
      model.zoom !== null) &&
      BackHandler.onPress(AppMessage.PressedBack()),
    model.screen === 'session' &&
      Keyboard.onChange((keyboard) => AppMessage.ChangedKeyboard({ height: keyboard?.height ?? 0 })),
    ...(model.foreground ? model.homes.map((home) => linkTo(linkTarget(home.pairing))) : []),
    model.foreground && ticks(model) && clock,
    pushTokens,
    notificationTaps,
    swipeBackWidths,
  ],
  view: (h, model) => {
    const palette = model.dark ? dark : light
    if (model.screen === 'session') {
      const key = `session/${model.openSession?.pairingId}/${model.openSession?.sessionId}`
      return SafeArea(h)
        .style({ flex: 1, backgroundColor: palette.page })
        .children(
          SwipeBack(
            h,
            model.swipeBackWidth,
            key,
            h.view
              .key(key)
              .style({ flex: 1, backgroundColor: palette.page })
              .children(SessionScreen(h, model, palette)),
          ),
        )
    }
    const back = backLabel(model)
    const waiting = waitingCount(model)
    const key =
      model.screen === 'ask'
        ? `ask/${openAskKey(model)}`
        : model.screen === 'seed'
          ? `seed/${openSeedKey(model)}`
          : model.screen
    const page = h.view
      .key(key)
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
            back
              ? Pressable(h, {
                  onPress: AppMessage.PressedBack(),
                  props: { hitSlop: 8, pressedStyle: { opacity: 0.5 } },
                })
                  .prop('accessibilityRole', 'button')
                  .prop('accessibilityLabel', back)
                  .children(
                    h.text.style({ fontSize: 17, fontWeight: '600', color: palette.accent }).children(back),
                  )
              : h.text
                  .prop('accessibilityRole', 'header')
                  .style({ fontSize: 28, fontWeight: '700', color: palette.text })
                  .children(screenTitle[model.screen]),
            model.screen === 'queue' && waiting > 0
              ? h.text
                  .style({ fontSize: 16, fontWeight: '600', color: palette.waiting })
                  .children(`${waiting} waiting`)
              : null,
          ),
        ScreenView(h, model, palette),
      )
    return SafeArea(h)
      .style({ flex: 1, backgroundColor: palette.page })
      .children(
        SwipeBack(h, back ? model.swipeBackWidth : null, key, page),
        h.view
          .style({
            flexDirection: 'row',
            borderTopWidth: 1,
            borderTopColor: palette.line,
            backgroundColor: palette.surface,
          })
          .children(
            TabBarSurfacePastBottomEdge(h, palette),
            Tab(
              h,
              palette,
              'Queue',
              model.screen === 'queue' || model.screen === 'ask',
              AppMessage.PressedQueueTab(),
            ),
            Tab(
              h,
              palette,
              'Garden',
              model.screen === 'garden' || model.screen === 'seed',
              AppMessage.PressedGardenTab(),
            ),
            Tab(h, palette, 'Pairings', model.screen === 'pairings', AppMessage.PressedPairingsTab()),
          ),
        ZoomView(h, model, palette),
        DiagramRenderers(h, model),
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
      SendPrompt.layer,
      SendKey.layer,
      SendAnswer.layer,
      GetAskSeedMentions.layer,
      LoadImage.layer,
      CopyText.layer,
      GetSeed.layer,
      AddNote.layer,
      MoveSeed.layer,
      EndWait.layer,
    ).pipe(Layer.provideMerge(Phone.layer)),
  ),
)

export type { ImageState, SeedMention }
