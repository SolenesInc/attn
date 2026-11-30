import {
  AppState,
  Appearance,
  BackHandler,
  Dimensions,
  Keyboard,
  Linking,
  StatusBar,
} from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Command from '@effect/ui/Command'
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
import {
  fromHomeGatewayDetail,
  fromHomeGatewaySeed,
  type GardenSeed,
  type SeedDetail,
} from 'attn-phone-core/garden/seed'
import { WaitAction, waitKey, endedWaitShownMs, type WaitRequest } from 'attn-phone-core/garden/wait'
import { homeForgetApi, type LinkEvent } from 'attn-phone-core/link'
import { Pairing, linkTarget, pairingId as pairingIdOf, type LinkTarget } from 'attn-phone-core/pairing'
import {
  crewRowKey,
  fromHomeGatewayCrewMemberBetweenSessions,
  fromHomeGatewaySession,
  hasChief,
  type CrewMemberBetweenSessions,
  type Home,
} from 'attn-phone-core/queue'
import { Clock, Effect, Schema, Stream } from 'effect'
import type { AskRow } from './AskScreen'
import {
  OwnerMessage,
  OwnerModel,
  ownerTags,
  type Composer,
  type DiagramState,
  type ImageState,
  type NoteDraft,
  type OpenSeedId,
  type OpenSession,
} from './model'
import { ImageRefusedError, Phone, type PushEvent } from './Phone'
import { PushToken, pushHomeKey, type PushHome } from './push'

const replyFailure = (event: string) => `the home answered ${event}`

export class LoadPairings extends Command.Service<LoadPairings>()('attn/LoadPairings', {
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return () =>
        phone.loadPairings.pipe(
          Effect.match({
            onSuccess: (pairings) => OwnerMessage.SucceededLoadPairings({ pairings }),
            onFailure: ({ message }) => OwnerMessage.FailedLoadPairings({ message }),
          }),
        )
    }),
  )
}

export class SavePairings extends Command.Service<SavePairings>()('attn/SavePairings', {
  args: { pairings: Schema.Array(Pairing) },
  success: OwnerMessage,
  mode: 'queue',
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairings }) =>
        phone.savePairings(pairings).pipe(
          Effect.match({
            onSuccess: () => OwnerMessage.SucceededSavePairings(),
            onFailure: ({ message }) => OwnerMessage.FailedSavePairings({ message }),
          }),
        )
    }),
  )
}

export class ScanCode extends Command.Service<ScanCode>()('attn/ScanCode', { success: OwnerMessage }) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return () =>
        phone.scan.pipe(
          Effect.match({
            onSuccess: (code) =>
              code === null ? OwnerMessage.CancelledScan() : OwnerMessage.ScannedCode({ code }),
            onFailure: ({ message }) =>
              OwnerMessage.FailedPair({ message: `The camera could not scan: ${message}` }),
          }),
        )
    }),
  )
}

export class PairWithCode extends Command.Service<PairWithCode>()('attn/PairWithCode', {
  args: { code: Schema.String },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ code }) =>
        phone.pair(code).pipe(
          Effect.match({
            onSuccess: (pairing) => OwnerMessage.SucceededPair({ pairing }),
            onFailure: ({ message }) => OwnerMessage.FailedPair({ message }),
          }),
        )
    }),
  )
}

export class StartCrewMember extends Command.Service<StartCrewMember>()('attn/StartCrewMember', {
  args: { key: Schema.String, pairingId: Schema.String, crewMember: Schema.String },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ key, pairingId, crewMember }) =>
        phone.request(pairingId, { cmd: 'crew_start', crew_member: crewMember }).pipe(
          Effect.match({
            onSuccess: (reply) =>
              reply.event !== 'crew_start_result'
                ? OwnerMessage.FailedStartCrewMember({ key, message: replyFailure(reply.event) })
                : reply.error
                  ? OwnerMessage.FailedStartCrewMember({ key, message: reply.error })
                  : OwnerMessage.SucceededStartCrewMember({ key }),
            onFailure: ({ message }) => OwnerMessage.FailedStartCrewMember({ key, message }),
          }),
        )
    }),
  )
}

export class RevokePairing extends Command.Service<RevokePairing>()('attn/RevokePairing', {
  args: { pairingId: Schema.String },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId }) =>
        phone.request(pairingId, { cmd: 'pairing_revoke' }).pipe(
          Effect.match({
            onSuccess: (reply) =>
              reply.event !== 'pairing_revoke_result'
                ? OwnerMessage.FailedRevokePairing({ pairingId, message: replyFailure(reply.event) })
                : reply.error
                  ? OwnerMessage.FailedRevokePairing({ pairingId, message: reply.error })
                  : OwnerMessage.SucceededRevokePairing({ pairingId }),
            onFailure: ({ message }) => OwnerMessage.FailedRevokePairing({ pairingId, message }),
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
  success: OwnerMessage,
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
                  ? OwnerMessage.FailedSendAnswer({ pairingId, askId, message: replyFailure(reply.event) })
                  : reply.error
                    ? OwnerMessage.FailedSendAnswer({ pairingId, askId, message: reply.error })
                    : OwnerMessage.SucceededSendAnswer({ pairingId, askId }),
              onFailure: ({ message }) => OwnerMessage.FailedSendAnswer({ pairingId, askId, message }),
            }),
          )
    }),
  )
}

export class GetAskSeedMentions extends Command.Service<GetAskSeedMentions>()('attn/GetAskSeedMentions', {
  args: { pairingId: Schema.String, askId: Schema.String, version: Schema.Finite },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, askId, version }) =>
        phone.request(pairingId, { cmd: 'ask_seed_mentions', ask_id: askId }).pipe(
          Effect.match({
            onSuccess: (reply) =>
              reply.event !== 'ask_seed_mentions_result'
                ? OwnerMessage.FailedGetAskSeedMentions({
                    pairingId,
                    askId,
                    version,
                    message: replyFailure(reply.event),
                  })
                : reply.error
                  ? OwnerMessage.FailedGetAskSeedMentions({ pairingId, askId, version, message: reply.error })
                  : OwnerMessage.SucceededGetAskSeedMentions({
                      pairingId,
                      askId,
                      version,
                      mentions: reply.mentions,
                    }),
            onFailure: ({ message }) =>
              OwnerMessage.FailedGetAskSeedMentions({ pairingId, askId, version, message }),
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
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, askId, src }) => {
        const key = imageKey(pairingId, askId, src)
        return phone.fetchImage(pairingId, askId, src).pipe(
          Effect.match({
            onSuccess: (url) => OwnerMessage.SucceededLoadImage({ key, url }),
            onFailure: (error) =>
              error instanceof ImageRefusedError
                ? OwnerMessage.FailedLoadImage({ key, message: error.message, retry: false })
                : OwnerMessage.FailedLoadImage({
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

export class GetSeed extends Command.Service<GetSeed>()('attn/GetSeed', {
  args: { pairingId: Schema.String, seedId: Schema.String },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, seedId }) =>
        phone.request(pairingId, { cmd: 'seed_get', seed_id: seedId }).pipe(
          Effect.match({
            onSuccess: (reply) =>
              reply.event === 'seed_detail'
                ? OwnerMessage.SucceededGetSeed({ pairingId, seedId, detail: fromHomeGatewayDetail(reply) })
                : OwnerMessage.FailedGetSeed({
                    pairingId,
                    seedId,
                    message: reply.event === 'seed_error' ? reply.message : replyFailure(reply.event),
                  }),
            onFailure: ({ message }) => OwnerMessage.FailedGetSeed({ pairingId, seedId, message }),
          }),
        )
    }),
  )
}

export const SeedResult = Effect.fnUntraced(function* (
  pairingId: string,
  command: { readonly cmd: string; readonly [field: string]: unknown },
) {
  const phone = yield* Phone
  const reply = yield* phone.request(pairingId, command)
  if (reply.event !== 'seed_result') return replyFailure(reply.event)
  return reply.error ?? null
})

export const seedResultMessage = <M>(
  result: Effect.Effect<string | null, { readonly message: string }, Phone>,
  onSuccess: () => M,
  onFailure: (message: string) => M,
) =>
  result.pipe(
    Effect.match({
      onSuccess: (failure) => (failure === null ? onSuccess() : onFailure(failure)),
      onFailure: ({ message }) => onFailure(message),
    }),
  )

export class AddNote extends Command.Service<AddNote>()('attn/AddNote', {
  args: { key: Schema.String, pairingId: Schema.String, seedId: Schema.String, body: Schema.String },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ key, pairingId, seedId, body }) =>
        seedResultMessage<OwnerMessage>(
          SeedResult(pairingId, { cmd: 'seed_note', seed_id: seedId, body }),
          () => OwnerMessage.SucceededAddNote({ key, text: body }),
          (message) => OwnerMessage.FailedAddNote({ key, message }),
        ).pipe(Effect.provideService(Phone, phone))
    }),
  )
}

export class EndWait extends Command.Service<EndWait>()('attn/EndWait', {
  args: { key: Schema.String, pairingId: Schema.String, seedId: Schema.String, action: WaitAction },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ key, pairingId, seedId, action }) =>
        seedResultMessage<OwnerMessage>(
          SeedResult(pairingId, { cmd: 'seed_wait_end', seed_id: seedId, action }),
          () => OwnerMessage.SucceededEndWait({ key }),
          (message) => OwnerMessage.FailedEndWait({ key, message }),
        ).pipe(Effect.provideService(Phone, phone))
    }),
  )
}

export class RegisterPush extends Command.Service<RegisterPush>()('attn/RegisterPush', {
  args: { cloud: Schema.String, homeId: Schema.String, pushToken: PushToken },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ cloud, homeId, pushToken }) =>
        phone.registerPush({ cloud, homeId }, pushToken).pipe(
          Effect.match({
            onSuccess: () => OwnerMessage.RegisteredPush({ homeKey: pushHomeKey({ cloud, homeId }) }),
            onFailure: ({ message }) =>
              OwnerMessage.FailedPush({ homeKey: pushHomeKey({ cloud, homeId }), message }),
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

type Out = { readonly model: OwnerModel; readonly commands?: ReadonlyArray<AppCommand> }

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
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ key, pairingId, sessionId, text }) =>
        phone.request(pairingId, { cmd: 'submit_prompt', session_id: sessionId, text }).pipe(
          Effect.match({
            onSuccess: (reply) =>
              reply.event !== 'submit_result'
                ? OwnerMessage.FailedPrompt({ key, message: replyFailure(reply.event) })
                : reply.delivered
                  ? OwnerMessage.DeliveredPrompt({ key, text })
                  : OwnerMessage.FailedPrompt({ key, message: reply.message || 'Not sent.' }),
            onFailure: ({ message }) => OwnerMessage.FailedPrompt({ key, message }),
          }),
        )
    }),
  )
}

export const hideKeyboard = Keyboard.Dismiss.make().pipe(Command.asNoop)

const sessionShown = (openSession: OpenSession) => ({
  screen: 'session' as const,
  openSession,
  openAsk: null,
  seedTrail: [],
})

export const emptyComposer: Composer = { text: '', sending: false, note: '' }

export const composerKey = (open: OpenSession) => `${open.pairingId}/${open.sessionId}`

const withComposer = (
  composers: OwnerModel['composers'],
  key: string,
  change: (composer: Composer) => Composer,
): OwnerModel['composers'] => {
  const next = change(composers[key] ?? emptyComposer)
  return withKey(composers, key, next.text === '' && !next.sending && next.note === '' ? null : next)
}

export const notConnected = (homeName: string) => `Not sent: ${homeName} is not connected.`

const withoutPrefix = <V>(record: Readonly<Record<string, V>>, prefix: string): Record<string, V> =>
  Object.fromEntries(Object.entries(record).filter(([key]) => !key.startsWith(prefix)))

const forgotten = (model: OwnerModel, pairingId: string) => {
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
  starts: OwnerModel['crewStarts'],
  pairingId: string,
  betweenSessions: ReadonlyArray<CrewMemberBetweenSessions>,
): OwnerModel['crewStarts'] => {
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

export const openAskRowOf = (model: OwnerModel): AskRow | undefined => {
  const open = model.openAsk
  const home = open ? model.homes.find((candidate) => candidate.pairing.id === open.pairingId) : undefined
  return home && open ? askRowsOf(home).find((row) => row.ask.id === open.askId) : undefined
}

const openAskOf = (model: OwnerModel): PhoneAsk | undefined => openAskRowOf(model)?.ask

export const openAskKey = (model: OwnerModel): string | null =>
  model.openAsk ? askKey(model.openAsk.pairingId, model.openAsk.askId) : null

export const draftOf = (model: OwnerModel): Draft => {
  const key = openAskKey(model)
  return (key && model.drafts[key]) || emptyDraft
}

export const answeringOpenAsk = (model: OwnerModel) => {
  const key = openAskKey(model)
  return key ? model.answering[key] : undefined
}

const withDraft = (model: OwnerModel, change: (draft: Draft) => Draft): OwnerModel => {
  const key = openAskKey(model)
  if (!key || answeringOpenAsk(model)?.status === 'sending') return model
  return {
    ...model,
    drafts: { ...model.drafts, [key]: change(draftOf(model)) },
    answering: withKey(model.answering, key, null),
  }
}

const withAnswer = (model: OwnerModel, key: string, change: (answer: Answer) => Answer): OwnerModel =>
  withDraft(model, (draft) => ({
    ...draft,
    answers: { ...draft.answers, [key]: change(draft.answers[key] ?? emptyAnswer(key)) },
  }))

const sendDraft = (model: OwnerModel): Out => {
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

export const openSeedOf = (model: OwnerModel): OpenSeedId | undefined => model.seedTrail.at(-1)

export const seedKey = (pairingId: string, seedId: string) => `${pairingId}/${seedId}`

export const openSeedKey = (model: OwnerModel): string | null => {
  const open = openSeedOf(model)
  return open ? seedKey(open.pairingId, open.seedId) : null
}

const seedMarkdowns = (model: OwnerModel): ReadonlyArray<string> =>
  model.screen === 'seed' && model.seedPage.status === 'loaded'
    ? [model.seedPage.detail.body, ...model.seedPage.detail.log.map((entry) => entry.body)]
    : []

export const emptyNote: NoteDraft = { text: '', sending: false, error: '' }

const withNote = (model: OwnerModel, key: string, change: (note: NoteDraft) => NoteDraft): OwnerModel => {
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

const showSeed = (model: OwnerModel, trail: ReadonlyArray<OpenSeedId>): Out => {
  const top = trail.at(-1)
  return {
    model: {
      ...model,
      screen: top ? 'seed' : 'garden',
      seedTrail: trail,
      seedPage: { status: 'loading' },
    },
    commands: top ? [GetSeed.make(top)] : [],
  }
}

const refreshMentions = (model: OwnerModel): Out => {
  const open = model.openAsk
  const home = model.homes.find((entry) => entry.pairing.id === open?.pairingId)
  if (!open || !home || home.api < 9 || home.status !== 'online') return { model }
  const version = model.mentionVersion + 1
  return {
    model: { ...model, mentionVersion: version, mentions: [], mentionError: '' },
    commands: [GetAskSeedMentions.make({ ...open, version })],
  }
}

const wantDiagrams = (diagrams: OwnerModel['diagrams'], wanted: Iterable<string>): OwnerModel['diagrams'] => {
  const kept: Record<string, DiagramState> = {}
  for (const code of wanted) kept[code] = diagrams[code] ?? { status: 'loading' }
  return kept
}

const shownMarkdowns = (homes: ReadonlyArray<Home>, model: OwnerModel) => [
  ...homes.flatMap((home) => home.asks.flatMap(askMarkdowns)),
  ...seedMarkdowns(model),
]

const loadSeed = (model: OwnerModel, detail: SeedDetail): OwnerModel => {
  const shown: OwnerModel = { ...model, seedPage: { status: 'loaded', detail } }
  const markdowns = shownMarkdowns(shown.homes, shown)
  keepParsed(markdowns)
  return { ...shown, diagrams: wantDiagrams(shown.diagrams, visualsOf(markdowns).diagrams) }
}

const requestsStillWaiting = (
  requests: OwnerModel['waitRequests'],
  pairingId: string,
  seeds: ReadonlyArray<GardenSeed>,
): OwnerModel['waitRequests'] => {
  const prefix = waitKey(pairingId, '')
  const stillOpen = new Set(
    seeds.flatMap((seed) => (seed.wait && seed.wait.ended === null ? [waitKey(pairingId, seed.id)] : [])),
  )
  return Object.fromEntries(
    Object.entries(requests).filter(([key]) => !key.startsWith(prefix) || stillOpen.has(key)),
  )
}

const receiveGarden = (model: OwnerModel, pairingId: string, seeds: ReadonlyArray<GardenSeed>): Out => {
  const received: OwnerModel = {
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

const receiveAsks = (model: OwnerModel, pairingId: string, asks: ReadonlyArray<PhoneAsk>): Out => {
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

const withWaitRequest = (model: OwnerModel, key: string, request: WaitRequest | null): OwnerModel => ({
  ...model,
  waitRequests: withKey(model.waitRequests, key, request),
})

const sendWaitEnd = (model: OwnerModel, pairingId: string, seedId: string, action: WaitAction): Out => {
  const key = waitKey(pairingId, seedId)
  return model.waitRequests[key]?.status === 'sending'
    ? { model }
    : {
        model: withWaitRequest(model, key, { status: 'sending', action }),
        commands: [EndWait.make({ key, pairingId, seedId, action })],
      }
}

const linkMessage = (pairingId: string, event: LinkEvent): OwnerMessage | null => {
  switch (event._tag) {
    case 'Welcomed':
      return OwnerMessage.WelcomedByHome({
        pairingId,
        api: event.api,
        homeName: event.homeName,
        profileName: event.profileName,
      })
    case 'Sessions':
      return OwnerMessage.ReceivedSessions({
        pairingId,
        sessions: event.sessions.map(fromHomeGatewaySession),
        crewBetweenSessions: event.crewBetweenSessions.map(fromHomeGatewayCrewMemberBetweenSessions),
      })
    case 'Asks':
      return OwnerMessage.ReceivedAsks({ pairingId, asks: event.asks.map(fromHomeGatewayAsk) })
    case 'Garden':
      return OwnerMessage.ReceivedGarden({ pairingId, seeds: event.seeds.map(fromHomeGatewaySeed) })
    case 'SeedChanged':
      return OwnerMessage.ChangedSeed({ pairingId, seedId: event.seedId })
    case 'HomeOffline':
      return OwnerMessage.WentOffline({ pairingId })
    case 'Lost':
      return OwnerMessage.LostHome({ pairingId, reason: event.reason })
    case 'Closed':
      return OwnerMessage.ClosedByHome({ pairingId, reason: event.reason, revoked: event.revoked })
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
        Stream.filter((message): message is OwnerMessage => message !== null),
      ),
  )

const pushMessage = (event: PushEvent): OwnerMessage =>
  event._tag === 'Token'
    ? OwnerMessage.ReceivedPushToken({ pushToken: event.token })
    : OwnerMessage.RefusedPush({ message: event.message })

export const pushTokens = Subscription.make(
  'push-tokens',
  Stream.unwrap(Effect.map(Phone, (phone) => phone.pushTokens)).pipe(Stream.map(pushMessage)),
)

export const notificationTaps = Subscription.make(
  'notification-taps',
  Stream.unwrap(Effect.map(Phone, (phone) => phone.notificationTaps)).pipe(
    Stream.map(({ homeId, profileId, sessionId, askId }) =>
      OwnerMessage.TappedNotification({ pairingId: pairingIdOf(homeId, profileId), sessionId, askId }),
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
  ).pipe(Stream.map(({ window }) => OwnerMessage.MeasuredSwipeBack({ width: window.width }))),
)

const clock = Subscription.make(
  'clock',
  Stream.tick('30 seconds').pipe(
    Stream.mapEffect(() => Clock.currentTimeMillis),
    Stream.map((now) => OwnerMessage.Ticked({ now })),
  ),
)

const openAsk = (model: OwnerModel, pairingId: string, askId: string): Out =>
  refreshMentions({
    ...model,
    screen: 'ask',
    openAsk: { pairingId, askId },
    seedTrail: [],
    mentions: [],
    mentionError: '',
  })

const ticks = (model: OwnerModel) =>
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

const screenKeyOf = (model: OwnerModel): string => {
  switch (model.screen) {
    case 'ask':
      return `ask/${openAskKey(model)}`
    case 'seed':
      return `seed/${openSeedKey(model)}`
    case 'session':
      return `session/${model.openSession?.pairingId}/${model.openSession?.sessionId}`
    default:
      return model.screen
  }
}

export const initialModel: OwnerModel = {
  screen: 'queue',
  openSession: null,
  composers: {},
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
  mentionVersion: 0,
  mentions: [],
  mentionError: '',
  images: {},
  diagrams: {},
  seedTrail: [],
  seedPage: { status: 'loading' },
  seedNotes: {},
  waitRequests: {},
  pushToken: null,
  pushNote: '',
  pushRefusals: {},
}

export const Owner = Native.component({
  name: 'Owner',
  model: OwnerModel,
  message: OwnerMessage,
  shares: { value: ({ model }) => model, receives: ownerTags },
}).make({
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
    PressedQueueTab: ($) => $.evolve({ screen: 'queue', openAsk: null }),
    PressedGardenTab: ($) => $.evolve({ screen: 'garden', seedTrail: [], openAsk: null }),
    PressedPairingsTab: ($) => $.evolve({ screen: 'pairings' }),
    StartedSwipeBack: ($) => $.model,
    MeasuredSwipeBack: ($, { width }) => $.evolve({ swipeBackWidth: width }),
    PressedBack: ($) => {
      const model = $.model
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
    PressedLink: ($, { url }) => $.set($.model).run(Linking.Open.make({ url }).pipe(Command.asNoop)),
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
    MovedSeed: ($, { pairingId, seedId }) =>
      $.model.screen === 'seed' && openSeedKey($.model) === seedKey(pairingId, seedId)
        ? $.run(GetSeed.make({ pairingId, seedId }))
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
          ? $.evolve({ screen: 'queue', openSession: null, openAsk: null, seedTrail: [] })
          : $.evolve(sessionShown({ pairingId, sessionId }))
      const out = openAsk({ ...$.model, openSession: null }, pairingId, askId)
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
  },
  subscriptions: ({ model }) => [
    AppState.onChange((state) => OwnerMessage.ChangedAppState({ state })),
    Appearance.onChange((scheme) => OwnerMessage.ChangedColorScheme({ scheme })),
    StatusBar.configure({ style: model.dark ? 'light-content' : 'dark-content' }),
    (model.screen === 'session' || model.screen === 'ask' || model.screen === 'seed') &&
      BackHandler.onPress(OwnerMessage.PressedBack()),
    ...(model.foreground ? model.homes.map((home) => linkTo(linkTarget(home.pairing))) : []),
    model.foreground && ticks(model) && clock,
    pushTokens,
    notificationTaps,
    swipeBackWidths,
  ],
  parts: (_, model) => ({ screen: model.screen, screenKey: screenKeyOf(model), dark: model.dark }),
})
