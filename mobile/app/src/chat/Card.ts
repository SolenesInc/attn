import { Linking } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Command from '@effect/ui/Command'
import * as Renderer from '@effect/ui/Renderer'
import * as Router from '@effect/ui/Router'
import * as Subscription from '@effect/ui/Subscription'
import * as UiSchema from '@effect/ui/UiSchema'
import type { ChatCardRow } from 'attn-phone-core/chat/rows.generated'
import type { HomeGatewayCardOpens } from 'attn-phone-core/homeGateway/generated'
import type { CardShown } from 'attn-phone-core/moduleCards'
import { homeModuleMessagesApi } from 'attn-phone-core/link'
import { isTarget, mentionOf, namingWords } from 'attn-phone-core/mentions'
import { agentMessage, awaitPicture, pictureTaken, sendModuleMessage } from 'attn-phone-core/moduleMessage'
import { homeBotDetailsApi, sessionOf, type Home } from 'attn-phone-core/queue'
import { Effect, Option, Schema, Stream } from 'effect'
import { Anchor, AppMessage } from '../model'
import { OnScreen } from '../onScreen'
import { Owner, workerSeedIn } from '../Owner'
import { paletteOf } from '../Page'
import { Phone, type HomeCommand } from '../Phone'
import { anchorOf, textWithIds } from '../Reference'
import { AppRoute, open } from '../routes'
import { Surface } from '../Surface'
import { cardInstance, type CardAction, type CardAnswer } from '../tileCards'
import { tileView } from '../TileView'

const SeedsAsk = Schema.Struct({
  search: Schema.String,
  closed: Schema.optionalKey(Schema.Boolean),
  worker_of: Schema.optionalKey(Schema.String),
  ids: Schema.optionalKey(Schema.Array(Schema.String)),
  bed_id: Schema.optionalKey(Schema.String),
  no_bed: Schema.optionalKey(Schema.Boolean),
  plot_id: Schema.optionalKey(Schema.String),
  no_plot: Schema.optionalKey(Schema.Boolean),
  tender_id: Schema.optionalKey(Schema.String),
  no_tender: Schema.optionalKey(Schema.Boolean),
  first: Schema.Finite,
  after: Schema.optionalKey(Schema.String),
})

const PictureOfScreen = Schema.Struct({
  png: Schema.optionalKey(Schema.String),
  unpictured: Schema.optionalKey(Schema.String),
})

const Wants = Schema.Array(Schema.Array(Schema.String))

/** What a script asked for, as `View::take_asks` in `native/crates/attn-tile-mobile` gives it: a command, a write, a picture, the picture of the screen that a message awaits, a search of the garden, data that the home withholds, or an id that the person touched. */
const CardAsk = Schema.Union([
  Schema.Struct({
    id: Schema.String,
    command: Schema.String,
    args: Schema.Unknown,
    awaits_picture: Schema.optionalKey(Schema.Boolean),
  }),
  Schema.Struct({
    id: Schema.String,
    path: Schema.Array(Schema.String),
    value: Schema.optionalKey(Schema.Unknown),
  }),
  Schema.Struct({ id: Schema.String, picture: Schema.String }),
  Schema.Struct({ id: Schema.String, taken: PictureOfScreen }),
  Schema.Struct({ id: Schema.String, seeds: SeedsAsk }),
  Schema.Struct({ id: Schema.String, wants: Wants }),
  Schema.Struct({
    id: Schema.String,
    named: Schema.String,
    held: Schema.Boolean,
    at: Schema.Tuple([Schema.Finite, Schema.Finite]),
  }),
])
type CardAsk = typeof CardAsk.Type
type HomeAsk = Extract<CardAsk, { command: string } | { path: ReadonlyArray<string> }>
const HomeAsk = Schema.declare((input): input is HomeAsk => typeof input === 'object')

const readAsks = Schema.decodeSync(Schema.fromJsonString(Schema.Array(CardAsk)))

const View = Schema.declare((input): input is CardShown => typeof input === 'object')
const Opens = Schema.declare((input): input is HomeGatewayCardOpens => typeof input === 'object')

const Action = Schema.declare((input): input is CardAction => typeof input === 'object')

const Message = UiSchema.TaggedEnum({
  Changed: { view: View },
  Readied: {},
  Measured: { height: Schema.Finite },
  Asked: { asks: Schema.String },
  Ran: { opens: Schema.NullOr(Opens) },
  TookKeyboard: {},
  TouchedWords: {
    words: Schema.Array(Schema.String),
    held: Schema.Boolean,
    at: Schema.NullOr(Anchor),
  },
})
type Message = typeof Message.Type

const Events = UiSchema.TaggedEnum({ TookKeyboard: {} })

const pathOf = (fileUri: string) => decodeURIComponent(fileUri.replace(/^file:\/\//, ''))

const refused = (reason: string) => ({ outcome: 'refused', reason }) as const

export class RunCard extends Command.Service<RunCard>()('attn/RunCard', {
  args: { pairingId: Schema.String, instance: Schema.String, module: Schema.String, ask: HomeAsk },
  success: Message,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, instance, module, ask }) => {
        const { id, ...asked } = ask
        const command: HomeCommand =
          'command' in asked
            ? { cmd: 'module_run', module, run_id: id, ...asked }
            : { cmd: 'module_write', module, ...asked }
        const answer = (how: Omit<CardAnswer, 'id'>, opens: HomeGatewayCardOpens | null = null) =>
          Effect.as(phone.answerCard(instance, { id, ...how }), Message.Ran({ opens }))
        const send = (confirmed: boolean): Effect.Effect<Message> =>
          phone.request(pairingId, { ...command, ...(confirmed ? { confirmed } : {}) }).pipe(
            Effect.matchEffect({
              onFailure: ({ message }) => answer({ outcome: 'unknown', reason: message }),
              onSuccess: (reply) => {
                if (reply.event !== 'module_result') return answer({ outcome: 'unknown' })
                const { confirm, outcome = 'unknown', reason, result, opens } = reply
                if (confirm !== undefined && !confirmed)
                  return Effect.flatMap(phone.confirm(confirm), (agreed) =>
                    agreed ? send(true) : answer(refused('Cancelled')),
                  )
                return answer(
                  {
                    outcome,
                    ...(reason === undefined ? {} : { reason }),
                    ...(result === undefined ? {} : { result }),
                  },
                  opens ?? null,
                )
              },
            }),
          )
        if ('command' in asked) return send(false)
        return Effect.flatMap(phone.keepWrite(instance, asked.path, asked.value), (isKept) =>
          isKept ? answer({ outcome: 'ok' }) : send(false),
        )
      }
    }),
  )
}

const isMessage = (ask: HomeAsk) => 'command' in ask && ask.command === agentMessage

const Said = Schema.Struct({ id: Schema.String, text: Schema.optionalKey(Schema.String) })

/** Sends an agent the person's message from a module's screen. */
export class SendAgentMessage extends Command.Service<SendAgentMessage>()('attn/SendAgentMessage', {
  args: { pairingId: Schema.String, instance: Schema.String, module: Schema.String, ask: HomeAsk },
  success: Schema.Void,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      const promised = Effect.runPromiseWith(yield* Effect.context<never>())
      return ({ pairingId, instance, module, ask }) => {
        if (!('command' in ask)) return Effect.void
        const answer = (how: Omit<CardAnswer, 'id'>) => phone.answerCard(instance, { id: ask.id, ...how })
        return Schema.decodeUnknownEffect(Said)(ask.args).pipe(
          Effect.matchEffect({
            onFailure: () => answer(refused(`attn.run("${agentMessage}") needs id, the agent's id`)),
            onSuccess: ({ id, text = '' }) =>
              // One promise, so that the message still ends for the person when they leave the screen meanwhile.
              Effect.promise(async () => {
                await promised(phone.keepMessage(pairingId, ask.id, text))
                const how = await sendModuleMessage(
                  (command) => promised(phone.request(pairingId, command)),
                  {
                    module,
                    sessionId: id,
                    text,
                    ...(ask.awaits_picture === true ? { picture: awaitPicture(ask.id) } : {}),
                  },
                )
                await promised(phone.endMessage(pairingId, instance, { id: ask.id, text }, how))
              }),
          }),
        )
      }
    }),
  )
}

/** Gives the message `id` the picture of the screen that it awaits. */
export class TookPicture extends Command.Service<TookPicture>()('attn/TookPicture', {
  args: { id: Schema.String, taken: PictureOfScreen },
  success: Schema.Void,
}) {
  static readonly layer = this.toLayer(
    Effect.succeed(({ id, taken }) => Effect.sync(() => pictureTaken(id, taken))),
  )
}

/** Saves a picture that a script draws on this phone, and gives the native view its file. */
export class ShowPicture extends Command.Service<ShowPicture>()('attn/ShowPicture', {
  args: {
    pairingId: Schema.String,
    instance: Schema.String,
    module: Schema.String,
    id: Schema.String,
    picture: Schema.String,
  },
  success: Schema.Void,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, instance, module, id, picture }) =>
        phone.openFile(pairingId, { target: picture, shownBy: { module } }).pipe(
          Stream.filter((news) => news._tag !== 'Receiving'),
          Stream.take(1),
          Stream.runForEach((news) =>
            phone.answerCard(
              instance,
              news._tag === 'Saved'
                ? { id, outcome: 'ok', file: pathOf(news.file.uri) }
                : { id, outcome: news.refused ? 'refused' : 'unknown', reason: news.message },
            ),
          ),
        )
    }),
  )
}

/** Searches the garden for a script's `read.seeds`. */
export class FindSeeds extends Command.Service<FindSeeds>()('attn/FindSeeds', {
  args: { pairingId: Schema.String, instance: Schema.String, id: Schema.String, seeds: SeedsAsk },
  success: Schema.Void,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, instance, id, seeds: sought }) => {
        if (sought.ids?.length === 0)
          return phone.answerCard(instance, { id, outcome: 'ok', result: { seeds: [], total: 0 } })
        return phone.request(pairingId, { cmd: 'garden_search', ...sought }).pipe(
          Effect.matchEffect({
            onFailure: ({ message }) =>
              phone.answerCard(instance, { id, outcome: 'unknown', reason: message }),
            onSuccess: (reply) => {
              if (reply.event !== 'garden_search_result')
                return phone.answerCard(instance, { id, outcome: 'unknown' })
              const { seeds, total, error } = reply
              return phone.answerCard(
                instance,
                error === undefined
                  ? { id, outcome: 'ok', result: { seeds, total } }
                  : { id, ...refused(error) },
              )
            },
          }),
        )
      }
    }),
  )
}

export class AnswerCard extends Command.Service<AnswerCard>()('attn/AnswerCard', {
  args: { instance: Schema.String, id: Schema.String, refusal: Schema.String },
  success: Schema.Void,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ instance, id, refusal }) =>
        phone.answerCard(instance, { id, ...(refusal === '' ? { outcome: 'ok' } : refused(refusal)) })
    }),
  )
}

export class FeedCard extends Command.Service<FeedCard>()('attn/FeedCard', {
  args: { instance: Schema.String },
  success: Schema.Void,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ instance }) => phone.feedCard(instance)
    }),
  )
}

export class ActOnCard extends Command.Service<ActOnCard>()('attn/ActOnCard', {
  args: { instance: Schema.String, action: Action },
  success: Schema.Void,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ instance, action }) => phone.actOnCard(instance, action)
    }),
  )
}

export class WantCardData extends Command.Service<WantCardData>()('attn/WantCardData', {
  args: { instance: Schema.String, wants: Wants },
  success: Schema.Void,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ instance, wants }) => phone.wantCardData(instance, wants)
    }),
  )
}

const ScreenRef = Native.ref('CardScreen')

/** The words that an id in a script's screen, or the address of a link there, may name. */
const wordsNamed = (named: string): ReadonlyArray<string> => {
  const mention = mentionOf(named)
  if (mention !== null) return isTarget(mention) ? [mention.id] : []
  return namingWords(named).flatMap((piece) => (typeof piece === 'string' ? [] : piece.words))
}

/** Finds where on the phone a person touched a script's screen. */
const PlaceTouch = Command.make(
  'attn/PlaceTouch',
  {
    args: {
      words: Schema.Array(Schema.String),
      held: Schema.Boolean,
      x: Schema.Finite,
      y: Schema.Finite,
    },
  },
  ({ words, held, x, y }) =>
    Effect.gen(function* () {
      const boxOf = yield* OnScreen
      const screen = yield* Renderer.Refs.use((refs) => refs.lookup(ScreenRef)).pipe(
        Effect.map(Option.getOrUndefined),
      )
      const box = screen === undefined ? undefined : boxOf(screen)
      const at = box === undefined ? null : anchorOf({ x: box.x + x, y: box.y + y })
      return Message.TouchedWords({ words, held, at })
    }),
)

const sessionPage = (pairingId: string, sessionId: string) =>
  AppRoute.Session({ params: { pairingId, sessionId }, search: {} })

/** Opens the seed of a bot's worker that is closed, and the page of every other session. */
export class OpenUnlisted extends Command.Service<OpenUnlisted>()('attn/OpenUnlisted', {
  args: { pairingId: Schema.String, sessionId: Schema.String },
  success: Schema.Void,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      const router = yield* Router.Router
      return ({ pairingId, sessionId }) =>
        phone.request(pairingId, { cmd: 'sessions_closed', ids: [sessionId] }).pipe(
          Effect.map((reply) =>
            reply.event === 'sessions_closed_result' ? workerSeedIn(reply, sessionId) : null,
          ),
          Effect.orElseSucceed(() => null),
          Effect.flatMap((seedId) =>
            router.push(
              seedId === null
                ? sessionPage(pairingId, sessionId)
                : AppRoute.Seed({ params: { pairingId, seedId } }),
            ),
          ),
        )
    }),
  )
}

const openSession = (home: Home | undefined, pairingId: string, sessionId: string) =>
  home?.listed && home.api >= homeBotDetailsApi && sessionOf(home, sessionId) === undefined
    ? OpenUnlisted.make({ pairingId, sessionId }).pipe(Command.asNoop)
    : open(sessionPage(pairingId, sessionId))

const webAddress = (url: string) => /^https?:\/\//i.test(url)

const openLink = (home: Home | undefined, pairingId: string, url: string) => {
  const mention = mentionOf(url)
  if (mention?.kind === 'seed') return open(AppRoute.Seed({ params: { pairingId, seedId: mention.id } }))
  if (mention?.kind === 'session') return openSession(home, pairingId, mention.id)
  return webAddress(url) ? Linking.Open.make({ url }).pipe(Command.asNoop) : null
}

/** The commands of attn's that open something, which open the phone's own page. */
const pageOf = (home: Home | undefined, pairingId: string, command: string, args: unknown) => {
  const named = (typeof args === 'object' && args !== null ? args : {}) as Readonly<Record<string, unknown>>
  const text = (field: string) => (typeof named[field] === 'string' ? named[field] : '')
  const by = (field: string, page: (value: string) => ReturnType<typeof open | typeof openSession>) =>
    text(field) === ''
      ? { refusal: `attn.run("${command}") needs ${field}` }
      : { refusal: '', page: page(text(field)) }
  const byId = (page: (id: string) => ReturnType<typeof open | typeof openSession>) => by('id', page)
  switch (command) {
    case 'agent.open':
      return byId((id) => openSession(home, pairingId, id))
    case 'asks.show':
      return byId((askId) => open(AppRoute.Ask({ params: { pairingId, askId } })))
    case 'bot.page':
      if ((home?.api ?? 0) < homeBotDetailsApi) return null
      return by('bot', (bot) =>
        open(
          AppRoute.BotDetails({
            params: { pairingId, bot },
            search: text('tab') === '' ? {} : { tab: text('tab') },
          }),
        ),
      )
    case 'seed.open':
      return byId((seedId) => open(AppRoute.Seed({ params: { pairingId, seedId } })))
    case 'link.open': {
      const page = openLink(home, pairingId, text('url'))
      return page === null
        ? {
            refusal:
              'attn.run("link.open") needs url, an http or https address, or attn://seed/<id> or attn://session/<id>',
          }
        : { refusal: '', page }
    }
    default:
      return null
  }
}

const refusedChange = (ask: HomeAsk) => {
  const call =
    'command' in ask ? `attn.run("${ask.command}")` : ask.value === undefined ? 'store.remove' : 'store.put'
  return {
    refusal: `${call}: this screen cannot change anything on the phone. Check attn.viewOnly()`,
    page: undefined,
  }
}

const tooOldFor = (home: Home | undefined) =>
  home !== undefined && home.api > 0 && home.api < homeModuleMessagesApi
    ? {
        refusal: `Update attn on ${home.pairing.homeName} to send an agent a message from here.`,
        page: undefined,
      }
    : null

const cardNews = (
  pairingId: string,
  instance: string,
  { module, screen, subject }: ChatCardRow,
  changes: boolean,
) =>
  Subscription.make('card', [pairingId, instance], () =>
    Stream.unwrap(
      Effect.map(Phone, (phone) =>
        phone.openCard(
          pairingId,
          instance,
          { module, screen, ...(subject === undefined ? {} : { subject }) },
          changes,
        ),
      ),
    ).pipe(Stream.map((view) => Message.Changed({ view }))),
  )

/** The native view draws this much outside a card, for the focus ring of a field: `RING_REACH` in `attn-ui`. */
const ringReach = 4

const Row = Schema.declare((input): input is ChatCardRow => typeof input === 'object')

export const cardSpace = 26

/** A module's card in a chat. It shows the row's text line while its module does not run or draws nothing. */
export const Card = Native.component({
  name: 'Card',
  props: Schema.Struct({
    pairingId: Schema.String,
    row: Row,
    /** Whether the screen takes the whole height, as a page of its own does. */
    fills: Schema.optional(Schema.Boolean),
    /** Whether the person may change something here. A screen that fills a page changes nothing unless it says so. */
    changes: Schema.optional(Schema.Boolean),
    /** What the press that opened the screen has it do. */
    action: Schema.optional(Action),
  }),
  model: Schema.Struct({ instance: Schema.String, view: View, height: Schema.Finite }),
  message: Message,
  events: Events,
  reads: { owner: Owner },
  restore: false,
}).make({
  init: ({ props }) => ({
    instance: cardInstance(props.pairingId),
    view: { status: 'text' } as const,
    height: 0,
  }),
  update: {
    Changed: ($, { view }) => $.evolve({ view, height: (height) => (view.status === 'script' ? height : 0) }),
    Readied: ($) => {
      const { instance } = $.model
      const { action } = $.props
      return $.set($.model).run(
        FeedCard.make({ instance }).pipe(Command.asNoop),
        ...(action === undefined ? [] : [ActOnCard.make({ instance, action }).pipe(Command.asNoop)]),
      )
    },
    Measured: ($, { height }) => $.evolve({ height }),
    Asked: ($, { asks }) => {
      const { pairingId, row, fills = false, changes = !fills } = $.props
      const { instance } = $.model
      const home = $.reads.owner.homes.find(({ pairing }) => pairing.id === pairingId)
      const pageFor = (ask: HomeAsk) => {
        const page = 'command' in ask ? pageOf(home, pairingId, ask.command, ask.args) : null
        if (page !== null || !changes) return page ?? refusedChange(ask)
        return isMessage(ask) ? tooOldFor(home) : null
      }
      const all = readAsks(asks)
      const asked = all.flatMap((ask) =>
        'command' in ask || 'path' in ask ? [{ ask, opened: pageFor(ask) }] : [],
      )
      return $.set($.model).run(
        ...all.flatMap((ask) =>
          'picture' in ask
            ? [ShowPicture.make({ pairingId, instance, module: row.module, ...ask }).pipe(Command.asNoop)]
            : [],
        ),
        ...all.flatMap((ask) => ('taken' in ask ? [TookPicture.make(ask).pipe(Command.asNoop)] : [])),
        ...all.flatMap((ask) =>
          'seeds' in ask ? [FindSeeds.make({ pairingId, instance, ...ask }).pipe(Command.asNoop)] : [],
        ),
        ...all.flatMap((ask) =>
          'wants' in ask ? [WantCardData.make({ instance, wants: ask.wants }).pipe(Command.asNoop)] : [],
        ),
        ...all.flatMap((ask) => {
          if (!('named' in ask)) return []
          const words = wordsNamed(ask.named)
          const [x, y] = ask.at
          return words.length === 0 ? [] : [PlaceTouch.make({ words, held: ask.held, x, y })]
        }),
        ...asked.flatMap(({ ask, opened }) =>
          opened === null && !isMessage(ask)
            ? [RunCard.make({ pairingId, instance, module: row.module, ask })]
            : [],
        ),
        ...asked.flatMap(({ ask, opened }) =>
          opened === null && isMessage(ask)
            ? [SendAgentMessage.make({ pairingId, instance, module: row.module, ask }).pipe(Command.asNoop)]
            : [],
        ),
        ...asked.flatMap(({ ask, opened }) =>
          opened === null
            ? []
            : [AnswerCard.make({ instance, id: ask.id, refusal: opened.refusal }).pipe(Command.asNoop)],
        ),
        ...asked.flatMap(({ opened }) => (opened?.page === undefined ? [] : [opened.page])),
      )
    },
    TookKeyboard: ($) => $.emit(Events.TookKeyboard()),
    TouchedWords: ($, { words, held, at }) =>
      $.send(Owner, AppMessage.TouchedWords({ pairingId: $.props.pairingId, words, held, at })),
    Ran: ($, { opens }) => {
      if (opens?.session !== undefined)
        return $.set($.model).run(open(sessionPage($.props.pairingId, opens.session)))
      if (opens?.url === undefined) return $.model
      const { pairingId } = $.props
      const home = $.reads.owner.homes.find(({ pairing }) => pairing.id === pairingId)
      const page = openLink(home, pairingId, opens.url)
      return page === null ? $.model : $.set($.model).run(page)
    },
  },
  subscriptions: ({ model, props }) => [
    cardNews(props.pairingId, model.instance, props.row, props.changes ?? !props.fills),
  ],
  view: (h, { instance, view, height }) => {
    const palette = paletteOf(h.reads.owner)
    const { pairingId, row, fills = false, changes = !fills } = h.props
    const room = fills
      ? h.view.prop('testID', 'chat-card').style({ flex: 1 })
      : h.view.prop('testID', 'chat-card').style({ marginBottom: cardSpace })
    if (view.status === 'surface')
      return room.children(
        Surface(h, { key: view.surfaceId, props: { pairingId, surfaceId: view.surfaceId } }),
      )
    return room.children(
      height > 0 || (fills && view.status === 'script')
        ? null
        : fills
          ? textWithIds(
              h,
              h.text
                .key('text')
                .style({ padding: 48, textAlign: 'center', fontSize: 14, color: palette.muted }),
              row.text,
              Message.TouchedWords,
            )
          : h.view
              .key('text')
              .style({
                borderWidth: 1,
                borderColor: palette.line,
                borderRadius: 12,
                backgroundColor: palette.surface,
                paddingVertical: 10,
                paddingHorizontal: 12,
              })
              .children(
                textWithIds(
                  h,
                  h.text
                    .prop('selectable', true)
                    .style({ fontSize: 15, lineHeight: 21, color: palette.text }),
                  row.text,
                  Message.TouchedWords,
                ),
              ),
      view.status === 'script'
        ? tileView
            .key('screen')
            .ref(ScreenRef)
            .prop('testID', 'chat-card-screen')
            .prop('instance', instance)
            .prop('fits', !fills)
            .prop('changes', changes)
            .prop('moduleName', row.module)
            .prop('moduleEntry', view.entry)
            .prop('moduleFiles', JSON.stringify(view.files))
            .prop('moduleSubject', row.subject === undefined ? '' : JSON.stringify(row.subject))
            .style(
              fills
                ? { flex: 1 }
                : height > 0
                  ? { height, margin: -ringReach }
                  : { height: 1, position: 'absolute', left: -ringReach, right: -ringReach, bottom: 0 },
            )
            .on('ready', () => Message.Readied())
            .on('height', (event: { readonly height: number }) => Message.Measured({ height: event.height }))
            .on('keyboard', () => Message.TookKeyboard())
            .on('ask', ({ asks }: { readonly asks: string }) => Message.Asked({ asks }))
        : null,
    )
  },
})
