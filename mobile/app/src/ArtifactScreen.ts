import * as Native from '@effect/ui-native/Native'
import * as Command from '@effect/ui/Command'
import * as Component from '@effect/ui/Component'
import * as Renderer from '@effect/ui/Renderer'
import * as Subscription from '@effect/ui/Subscription'
import { KeyboardAvoidingView, Pressable } from '@effect/ui-native/kit'
import {
  askKey,
  blankAnswer,
  emptyAnswer,
  holdsProposal,
  proposalRefusal,
  proposalSaid,
  questionsOf,
  takenProposal,
  Proposal,
} from 'attn-phone-core/asks/ask'
import { fromBase64 } from 'attn-phone-core/bytes'
import { homeArtifactsApi } from 'attn-phone-core/link'
import { sha256 } from '@noble/hashes/sha2.js'
import { bytesToHex, randomBytes } from '@noble/hashes/utils.js'
import type { HomeGatewayArtifactChunk } from 'attn-phone-core/homeGateway/generated'
import { Effect, Option, Queue, Schema, Stream } from 'effect'
import { artifactPageName, artifactWebView } from './ArtifactView'
import {
  answeredScript,
  artifactBaseUrl,
  artifactKeyLabels,
  artifactKeys,
  artifactPage,
  keyScript,
  layerScript,
  maxArtifactBytes,
  type CommentLayer,
} from './artifactPage'
import { AskScreen, AskSend, askAttachmentGalleryRequest, askContext, type OpenAsk } from './AskScreen'
import { ReadUploadGallery } from './attachments'
import { AppMessage, Zoom, isOwnerMessage, type OwnerModel } from './model'
import { Owner, answeringOf, askRowOf, draftOf, replyFailure, unsentIn } from './Owner'
import { ZoomView, paletteOf, zoomAfter, zoomWidths } from './Page'
import { Phone, PhoneError } from './Phone'
import { mounted, navigationOf } from './routes'
import {
  Alert,
  BarButton,
  Field,
  PrimaryButton,
  QuietButton,
  light,
  waitedFor,
  type H,
  type Palette,
} from './ui'
import { listenToWebView } from './webViewMessages'

// 16 chunks in flight was the fastest setting F4 measured through the Cloud Relay (plot s-177022).
export const artifactChunkWindow = 16

const mib = (bytes: number) => (bytes / (1 << 20)).toFixed(1)

const tooLarge = (size: number) =>
  `This artifact holds ${mib(size)} MiB, and the phone shows at most ${mib(maxArtifactBytes)} MiB. Open it in attn on your computer.`

const dropped = 'The connection to your computer dropped before the artifact arrived.'

const damaged = 'The artifact arrived damaged: its bytes do not match what the home sent.'

const tooOldHome = (homeName: string) =>
  `attn on ${homeName} is too old to show artifacts on a phone; update it to the latest attn.`

const readChunk = (
  phone: Phone['Service'],
  pairingId: string,
  artifactId: string,
  offset: number,
  version: number | null,
) =>
  phone
    .request(pairingId, {
      cmd: 'artifact_get',
      artifact_id: artifactId,
      offset,
      ...(version === null ? {} : { version }),
    })
    .pipe(
      Effect.mapError(() => new PhoneError({ message: dropped })),
      Effect.filterOrFail(
        (reply): reply is HomeGatewayArtifactChunk => reply.event === 'artifact_chunk',
        (reply) =>
          new PhoneError({
            message: reply.event === 'artifact_error' ? reply.message : replyFailure(reply.event),
          }),
      ),
    )

export class LoadArtifact extends Command.Service<LoadArtifact>()('attn/LoadArtifact', {
  args: {
    pairingId: Schema.String,
    artifactId: Schema.String,
    version: Schema.NullOr(Schema.Finite),
    state: Schema.String,
  },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, artifactId, version, state }) =>
        Effect.gen(function* () {
          const first = yield* readChunk(phone, pairingId, artifactId, 0, version)
          if (first.size > maxArtifactBytes)
            return AppMessage.FailedArtifact({ message: tooLarge(first.size) })
          const head = fromBase64(first.data_base64)
          if (head.length === 0 && first.size > 0)
            return AppMessage.FailedArtifact({ message: 'the home sent an empty first chunk' })
          const bytes = new Uint8Array(first.size)
          bytes.set(head)
          const offsets: Array<number> = []
          for (let offset = head.length; offset < first.size; offset += head.length) offsets.push(offset)
          yield* Effect.forEach(
            offsets,
            (offset) =>
              readChunk(phone, pairingId, artifactId, offset, first.version).pipe(
                Effect.map((chunk) => bytes.set(fromBase64(chunk.data_base64), offset)),
              ),
            { concurrency: artifactChunkWindow, discard: true },
          )
          if (bytesToHex(sha256(bytes)) !== first.sha256)
            return AppMessage.FailedArtifact({ message: damaged })
          const nonce = bytesToHex(randomBytes(16))
          return AppMessage.LoadedArtifact({
            version: first.version,
            nonce,
            html: artifactPage(new TextDecoder().decode(bytes), {
              policy: first.policy,
              width: first.width ?? null,
              state,
              nonce,
            }),
          })
        }).pipe(
          Effect.catch((error) => Effect.succeed(AppMessage.FailedArtifact({ message: error.message }))),
        )
    }),
  )
}

const ArtifactView = Native.ref('ArtifactView')

const RunInArtifact = Command.make('attn/RunInArtifact', { args: { script: Schema.String } }, ({ script }) =>
  Effect.flatMap(
    Renderer.Refs.use((refs) => refs.lookup(ArtifactView)),
    (node) =>
      Native.Host.useSync((host) => {
        if (Option.isSome(node)) host.command(node.value, 'injectJavaScript', [script])
        return Component.noop
      }),
  ),
)

const Size = { width: Schema.Int, height: Schema.Int }

const Pick = Schema.Struct({
  text: Schema.String,
  path: Schema.String,
  box: Schema.Struct({ x: Schema.Int, y: Schema.Int, ...Size }),
  window: Schema.Struct(Size),
})
type Pick = typeof Pick.Type

const Picked = Schema.Struct({ ...Pick.fields, version: Schema.Finite })

const Comment = Schema.Struct({ ...Picked.fields, words: Schema.String })

const gathered = ({
  batch,
  picked,
  words,
}: {
  readonly batch: ReadonlyArray<typeof Comment.Type>
  readonly picked: typeof Picked.Type | null
  readonly words: string
}) => (picked === null || words.trim() === '' ? batch : [...batch, { ...picked, words: words.trim() }])

const decodePageMessage = Schema.decodeUnknownOption(
  Schema.fromJsonString(Schema.Struct({ nonce: Schema.String, pick: Pick })),
)

const decodeAnswer = Schema.decodeUnknownOption(
  Schema.fromJsonString(
    Schema.Struct({
      nonce: Schema.String,
      answer: Schema.Struct({
        id: Schema.Int,
        question: Schema.optionalKey(Schema.Unknown),
        choice: Schema.optionalKey(Schema.Unknown),
        text: Schema.optionalKey(Schema.Unknown),
      }),
    }),
  ),
)

const malformed = 'window.attn.answer takes {question, choice} or {question, text}, each a string'

const notFromAnAsk = 'this page was not opened from an ask'

const tooLargeToAnswer = 'the ask this page was opened from is too large to answer on the phone'

const Offered = Schema.Struct({ question: Schema.String, proposal: Proposal })

export class SendArtifactComments extends Command.Service<SendArtifactComments>()(
  'attn/SendArtifactComments',
  {
    args: {
      pairingId: Schema.String,
      artifactId: Schema.String,
      comments: Schema.NonEmptyArray(Comment),
    },
    success: AppMessage,
  },
) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, artifactId, comments }) =>
        phone
          .request(pairingId, {
            cmd: 'artifact_comment',
            artifact_id: artifactId,
            window: comments[comments.length - 1].window,
            comments: comments.map(({ version, text, path, box, words }) => ({
              version,
              text,
              path,
              box,
              words,
            })),
          })
          .pipe(
            Effect.match({
              onSuccess: (reply) =>
                reply.event !== 'artifact_comment_result'
                  ? AppMessage.FailedSendComments({ message: replyFailure(reply.event) })
                  : reply.error
                    ? AppMessage.FailedSendComments({ message: reply.error })
                    : AppMessage.SucceededSendComments(),
              onFailure: ({ message }) => AppMessage.FailedSendComments({ message }),
            }),
          )
    }),
  )
}

const pageMessages = (pairingId: string, artifactId: string) =>
  Subscription.make('artifact-page', [pairingId, artifactId], () =>
    Stream.callback<AppMessage>((queue) =>
      Effect.acquireRelease(
        Effect.sync(() =>
          listenToWebView(artifactPageName(pairingId, artifactId), (data) =>
            Queue.offerUnsafe(queue, AppMessage.HeardArtifactPage({ data })),
          ),
        ),
        (stop) => Effect.sync(stop),
      ).pipe(Effect.andThen(Effect.never)),
    ),
  )

const artifactChanges = (pairingId: string, artifactId: string) =>
  Subscription.make('artifact-changes', [pairingId, artifactId], () =>
    Stream.unwrap(Effect.map(Phone, (phone) => phone.watchArtifact(pairingId, artifactId))).pipe(
      Stream.map((change) => AppMessage.ChangedArtifact(change)),
    ),
  )

const Sheet = (h: H, palette: Palette, testId: string, maxHeight: `${number}%`) =>
  h.view.prop('testID', testId).style({
    position: 'absolute',
    left: 0,
    right: 0,
    bottom: 0,
    maxHeight,
    backgroundColor: palette.page,
    borderTopLeftRadius: 16,
    borderTopRightRadius: 16,
    borderTopWidth: 1,
    borderColor: palette.line,
  })

const ProposalPill = (h: H, palette: Palette, label: string) =>
  Pressable(h, {
    onPress: AppMessage.PressedProposal(),
    props: { pressedStyle: { opacity: 0.8 }, hitSlop: 8 },
  })
    .prop('testID', 'artifact-proposal')
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .style({
      backgroundColor: palette.waiting,
      borderRadius: 999,
      paddingHorizontal: 18,
      paddingVertical: 10,
      shadowColor: light.text,
      shadowOpacity: 0.25,
      shadowRadius: 8,
      shadowOffset: { width: 0, height: 2 },
      elevation: 4,
    })
    .children(h.text.style({ fontSize: 15, fontWeight: '700', color: light.text }).children(label))

const homeOf = (owner: OwnerModel, pairingId: string) =>
  owner.homes.find((home) => home.pairing.id === pairingId)

type Asked = { readonly pairingId: string; readonly artifactId: string; readonly state: string }

const load = ({ pairingId, artifactId, state }: Asked, version: number | null) =>
  LoadArtifact.make({ pairingId, artifactId, version, state })

const Shown = Schema.Struct({ version: Schema.Finite, html: Schema.String, nonce: Schema.String })

const Panel = Schema.Literals(['none', 'answer', 'comments'])

const pickedLabel = (pick: Pick) => (pick.text.trim() === '' ? `On ${pick.path}` : `On “${pick.text}”`)

const sentLabel = (count: number) => (count === 1 ? 'Sent 1 comment.' : `Sent ${count} comments.`)

const answerableAsk = (
  owner: OwnerModel,
  pairingId: string,
  askId: string | undefined,
  offered: typeof Offered.Type | null,
) => {
  if (askId === undefined) return null
  const row = askRowOf(owner, pairingId, askId)
  if (
    row === undefined ||
    row.ask.reply !== null ||
    row.ask.tooLarge !== null ||
    questionsOf(row.ask).length === 0
  )
    return null
  const key = askKey(pairingId, askId)
  const answering = answeringOf(owner, key)
  const draft = draftOf(owner, key)
  const open: OpenAsk = {
    row,
    draft,
    sending: answering?.status === 'sending',
    error: answering?.status === 'failed' ? answering.message : '',
    attachError: owner.askAttachNotes[key] ?? '',
    followsOpen: false,
    ownWords: false,
    unsent: unsentIn(owner, pairingId, row.ask),
    offered,
  }
  return { row, draft, open }
}

export const Artifact = Native.component({
  name: 'Artifact',
  props: Schema.Struct({
    pairingId: Schema.String,
    askId: Schema.optional(Schema.String),
    artifactId: Schema.String,
    state: Schema.String,
  }),
  model: Schema.Struct({
    shown: Schema.NullOr(Shown),
    fetching: Schema.Boolean,
    failure: Schema.String,
    latest: Schema.Finite,
    withdrawn: Schema.Boolean,
    receiver: Schema.Boolean,
    panel: Panel,
    picked: Schema.NullOr(Picked),
    words: Schema.String,
    batch: Schema.Array(Comment),
    sending: Schema.Boolean,
    commentFailure: Schema.String,
    sent: Schema.Finite,
    offered: Schema.NullOr(Offered),
    zoom: Schema.NullOr(Zoom),
    zoomWidth: Schema.NullOr(Schema.Finite),
  }),
  message: AppMessage,
  reads: {
    owner: {
      owner: Owner,
      onChange: () => AppMessage.ChangedOwner(),
      report: ({ panel }, { pairingId, askId }) => ({
        markdowns: [],
        diagrams: [],
        mentioned: [],
        asks: panel === 'answer' && askId !== undefined ? [{ pairingId, askId }] : [],
        ages: false,
      }),
    },
  },
}).make({
  init: ($) =>
    $.set({
      shown: null,
      fetching: false,
      failure: '',
      latest: 0,
      withdrawn: false,
      receiver: false,
      panel: 'none',
      picked: null,
      words: '',
      batch: [],
      sending: false,
      commentFailure: '',
      sent: 0,
      offered: null,
      zoom: null,
      zoomWidth: null,
    }).run(mounted),
  update: ($, message) => {
    const begin = () => {
      if ($.model.fetching || $.model.shown !== null || $.model.failure !== '') return $.model
      const home = homeOf($.reads.owner, $.props.pairingId)
      if (home === undefined || home.api === 0) return $.model
      if (home.api < homeArtifactsApi) return $.evolve({ failure: tooOldHome(home.pairing.homeName) })
      return $.evolve({ fetching: true }).run(load($.props, null))
    }
    type Model = typeof $.model
    const layerOf = (model: Model): CommentLayer =>
      model.panel !== 'comments' ? 'off' : model.sending ? 'held' : model.picked === null ? 'armed' : 'marked'
    const comments = (changes: Partial<Model>, tell = false) => {
      const layer = layerOf({ ...$.model, ...changes })
      const next = $.evolve(changes)
      return tell || layer !== layerOf($.model)
        ? next.run(RunInArtifact.make({ script: layerScript(layer) }))
        : next
    }
    const leaveComments = (changes: Partial<Model>) => comments({ ...changes, picked: null, words: '' })
    switch (message._tag) {
      case 'Mounted':
      case 'ChangedOwner':
        return begin()
      case 'PressedRetryArtifact':
        return $.model.fetching
          ? $.model
          : $.evolve({ fetching: true, failure: '' }).run(
              load($.props, $.model.shown === null ? null : $.model.latest),
            )
      case 'LoadedArtifact': {
        const loaded = $.evolve({
          shown: { version: message.version, html: message.html, nonce: message.nonce },
          offered: null,
          fetching: false,
          failure: '',
          latest: (latest) => Math.max(latest, message.version),
        })
        return $.props.askId === undefined
          ? loaded
          : loaded.send(
              Owner,
              AppMessage.ShowedArtifactVersion({
                pairingId: $.props.pairingId,
                askId: $.props.askId,
                artifactId: $.props.artifactId,
                version: message.version,
              }),
            )
      }
      case 'FailedArtifact':
        return $.evolve({ fetching: false, failure: message.message })
      case 'FailedArtifactView':
        return $.evolve({
          shown: null,
          offered: null,
          failure: `The artifact did not load: ${message.message}`,
        })
      case 'ChangedArtifact': {
        const changed = { latest: message.version, withdrawn: message.withdrawn, receiver: message.receiver }
        return !message.receiver && $.model.panel === 'comments'
          ? leaveComments({ ...changed, panel: 'none' })
          : $.evolve(changed)
      }
      case 'PressedNewVersion':
        return $.model.fetching || $.model.shown === null || $.model.latest <= $.model.shown.version
          ? $.model
          : $.evolve({ fetching: true, failure: '' }).run(load($.props, $.model.latest))
      case 'PressedArtifactKey':
        return $.run(RunInArtifact.make({ script: keyScript(message.key) }))
      case 'PressedAnswerSheet':
        if ($.props.askId === undefined) return $.model
        return $.model.panel === 'comments'
          ? leaveComments({ panel: 'answer' })
          : $.evolve({ panel: $.model.panel === 'answer' ? 'none' : 'answer' })
      case 'PressedProposal': {
        const offered = $.model.offered
        const { pairingId, askId } = $.props
        if (offered === null || askId === undefined) return $.model
        const opened =
          $.model.panel === 'comments' ? leaveComments({ panel: 'answer' }) : $.evolve({ panel: 'answer' })
        const answer =
          draftOf($.reads.owner, askKey(pairingId, askId)).answers[offered.question] ??
          emptyAnswer(offered.question)
        return blankAnswer(answer) || takenProposal(answer) !== null
          ? opened.send(
              Owner,
              AppMessage.TookProposal({
                pairingId,
                askId,
                key: offered.question,
                proposal: offered.proposal,
              }),
            )
          : opened
      }
      case 'PressedComment':
        if ($.model.panel === 'comments') return leaveComments({ panel: 'none' })
        if (!$.model.receiver || $.model.shown === null) return $.model
        return comments({ panel: 'comments', sent: 0 })
      case 'LoadedArtifactPage':
        return $.model.panel === 'comments' ? comments({}, true) : $.model
      case 'HeardArtifactPage': {
        const answered = decodeAnswer(message.data)
        if (Option.isSome(answered)) {
          const shown = $.model.shown
          if (shown === null || answered.value.nonce !== shown.nonce) return $.model
          const { id, question, choice, text } = answered.value.answer
          const proposed =
            typeof choice === 'string' && text === undefined
              ? ({ kind: 'choice', value: choice } as const)
              : typeof text === 'string' && choice === undefined
                ? ({ kind: 'text', value: text } as const)
                : null
          const row =
            $.props.askId === undefined
              ? undefined
              : askRowOf($.reads.owner, $.props.pairingId, $.props.askId)
          const refusal =
            proposed === null || typeof question !== 'string'
              ? malformed
              : row === undefined
                ? notFromAnAsk
                : row.ask.reply !== null
                  ? 'the ask this page was opened from is already answered'
                  : row.ask.tooLarge !== null
                    ? tooLargeToAnswer
                    : proposalRefusal(row.ask, question, proposed)
          const reply = RunInArtifact.make({ script: answeredScript(id, refusal) })
          if (refusal !== null || proposed === null || typeof question !== 'string') return $.run(reply)
          const proposal = { ...proposed, artifactId: $.props.artifactId, version: shown.version }
          return $.evolve({ offered: { question, proposal } }).run(reply)
        }
        const heard = decodePageMessage(message.data)
        const shown = $.model.shown
        if (
          Option.isNone(heard) ||
          shown === null ||
          heard.value.nonce !== shown.nonce ||
          $.model.panel !== 'comments' ||
          $.model.sending
        )
          return $.model
        return comments({ picked: { ...heard.value.pick, version: shown.version } })
      }
      case 'UpdatedCommentWords':
        return $.evolve({ words: message.value })
      case 'PressedAddComment': {
        const batch = gathered($.model)
        return batch === $.model.batch ? $.model : comments({ batch, picked: null, words: '' })
      }
      case 'PressedRemoveComment':
        return $.evolve({ batch: (batch) => batch.filter((_, index) => index !== message.index) })
      case 'PressedSendComments': {
        const batch = gathered($.model)
        const [first, ...rest] = batch
        if ($.model.sending || first === undefined) return $.model
        return comments({ sending: true, commentFailure: '', batch, picked: null, words: '' }).run(
          SendArtifactComments.make({
            pairingId: $.props.pairingId,
            artifactId: $.props.artifactId,
            comments: [first, ...rest],
          }),
        )
      }
      case 'SucceededSendComments':
        return leaveComments({
          sending: false,
          batch: [],
          sent: $.model.batch.length,
          panel: $.model.panel === 'comments' ? 'none' : $.model.panel,
        })
      case 'FailedSendComments':
        return comments({ sending: false, commentFailure: message.message })
      case 'PressedAskAttachmentImage': {
        const gallery = askAttachmentGalleryRequest(
          $.reads.owner,
          message.pairingId,
          message.askId,
          message.questionKey,
          message.id,
        )
        return gallery ? $.run(ReadUploadGallery.make(gallery)) : $.model
      }
      case 'OpenedUploadGallery':
        return $.evolve({ zoom: { kind: 'gallery', pictures: message.pictures, at: message.at } })
      case 'FailedUploadGallery':
        return $.model
      default: {
        const zoom = zoomAfter(message)
        if (zoom) return $.evolve(zoom)
        const go = navigationOf(message)
        return go ? $.run(go) : isOwnerMessage(message) ? $.send(Owner, message) : $.model
      }
    }
  },
  subscriptions: ({ props, model }) => [
    artifactChanges(props.pairingId, props.artifactId),
    pageMessages(props.pairingId, props.artifactId),
    model.zoom !== null && zoomWidths,
  ],
  view: (h, model) => {
    const owner = h.reads.owner
    const palette = paletteOf(owner)
    const { pairingId, askId, artifactId } = h.props
    const ask = answerableAsk(owner, pairingId, askId, model.offered)
    const shown = model.shown
    const newer = shown !== null && model.latest > shown.version
    const retry = model.withdrawn
      ? null
      : QuietButton(h, palette, 'Retry', AppMessage.PressedRetryArtifact(), model.fetching)
    const versioned = model.batch.some((comment) => comment.version !== model.batch[0]?.version)
    const sendable = gathered(model).length
    const offered = ask === null ? null : model.offered
    const drafted = offered === null || ask === null ? undefined : ask.draft.answers[offered.question]
    const chip =
      offered === null ||
      model.panel === 'answer' ||
      (drafted !== undefined && holdsProposal(drafted, offered.proposal))
        ? null
        : proposalSaid(offered.proposal)
    return KeyboardAvoidingView(h, {
      view: (avoiding) =>
        avoiding
          .root(h.view.prop('testID', 'artifact-screen').style({ flex: 1, backgroundColor: palette.page }))
          .children(
            h.view
              .style({
                flexDirection: 'row',
                alignItems: 'center',
                gap: 12,
                paddingHorizontal: 16,
                paddingVertical: 10,
              })
              .children(
                QuietButton(h, palette, 'Done', AppMessage.PressedBack()),
                h.text
                  .prop('testID', 'artifact-version')
                  .style({ flex: 1, fontSize: 13, color: model.withdrawn ? palette.error : palette.muted })
                  .children(
                    model.withdrawn
                      ? 'This artifact was withdrawn.'
                      : shown === null
                        ? ''
                        : `Version ${shown.version}`,
                  ),
                newer && !model.withdrawn
                  ? QuietButton(
                      h,
                      palette,
                      model.fetching ? 'Loading…' : `New version ${model.latest}`,
                      AppMessage.PressedNewVersion(),
                      model.fetching,
                    )
                  : null,
              ),
            shown !== null && model.failure !== ''
              ? h.view
                  .style({ paddingHorizontal: 16, paddingBottom: 8, gap: 8 })
                  .children(Alert(h, palette, model.failure), retry)
              : null,
            h.view.style({ flex: 1 }).children(
              shown === null
                ? h.view.style({ flex: 1, justifyContent: 'center', padding: 24 }).children(
                    model.failure === ''
                      ? h.text.style({ fontSize: 15, color: palette.muted }).children('Loading the artifact…')
                      : h.view
                          .prop('testID', 'artifact-failure')
                          .style({ gap: 12 })
                          .children(Alert(h, palette, model.failure), retry),
                  )
                : artifactWebView
                    .key(`${artifactId}/${shown.version}`)
                    .ref(ArtifactView)
                    .prop('testID', 'artifact')
                    .prop('page', { html: shown.html, baseUrl: artifactBaseUrl(artifactId) })
                    .prop('messagingModuleName', artifactPageName(pairingId, artifactId))
                    .style({ flex: 1, backgroundColor: 'white' })
                    .on('loadingError', (failure: { readonly description?: string }) =>
                      AppMessage.FailedArtifactView({
                        message: failure.description ?? 'the web view reported an error',
                      }),
                    )
                    .on('loadingFinish', () => AppMessage.LoadedArtifactPage())
                    .on('renderProcessGone', () =>
                      AppMessage.FailedArtifactView({ message: 'Android stopped the web view' }),
                    )
                    .on('contentProcessDidTerminate', () =>
                      AppMessage.FailedArtifactView({ message: 'iOS stopped the web view' }),
                    ),
              chip === null
                ? null
                : h.view
                    .style({ position: 'absolute', left: 16, right: 16, bottom: 16, alignItems: 'center' })
                    .children(ProposalPill(h, palette, `Proposed answer: ${chip} ›`)),
              model.panel === 'answer' && ask !== null
                ? Sheet(h, palette, 'artifact-answer', '75%').children(
                    h.scroll
                      .prop('testID', 'artifact-answer-questions')
                      .style({ flexGrow: 0, flexShrink: 1 })
                      .prop('contentContainerStyle', { padding: 16 })
                      .prop('keyboardShouldPersistTaps', 'handled')
                      .prop('automaticallyAdjustKeyboardInsets', true)
                      .children(
                        AskScreen(
                          h,
                          palette,
                          askContext(owner, null, palette, ask.row),
                          ask.open,
                          owner.now,
                          waitedFor,
                          'questions',
                        ),
                      ),
                    h.view
                      .style({
                        paddingHorizontal: 16,
                        paddingVertical: 10,
                        borderTopWidth: 1,
                        borderColor: palette.line,
                      })
                      .children(AskSend(h, palette, ask.open)),
                  )
                : null,
              model.panel === 'comments' && model.receiver
                ? Sheet(h, palette, 'artifact-comments', '60%').children(
                    h.scroll
                      .style({ flexGrow: 0 })
                      .prop('contentContainerStyle', { padding: 16, gap: 12 })
                      .prop('keyboardShouldPersistTaps', 'handled')
                      .prop('automaticallyAdjustKeyboardInsets', true)
                      .children(
                        model.picked === null
                          ? h.text
                              .style({ fontSize: 15, color: palette.muted })
                              .children('Tap the part of the artifact you want to comment on.')
                          : h.view.style({ gap: 8 }).children(
                              h.text
                                .prop('testID', 'comment-picked')
                                .prop('numberOfLines', 3)
                                .style({ fontSize: 15, color: palette.text })
                                .children(pickedLabel(model.picked)),
                              Field(h, palette, {
                                label: 'Comment',
                                placeholder: 'What about it?',
                                value: model.words,
                                disabled: false,
                                lines: 2,
                                onInput: (value) => AppMessage.UpdatedCommentWords({ value }),
                              }),
                              h.view
                                .style({ flexDirection: 'row', justifyContent: 'flex-end' })
                                .children(
                                  QuietButton(
                                    h,
                                    palette,
                                    'Add',
                                    AppMessage.PressedAddComment(),
                                    model.words.trim() === '',
                                  ),
                                ),
                            ),
                        ...model.batch.map((comment, index) =>
                          h.view
                            .key(String(index))
                            .prop('testID', 'comment')
                            .style({ flexDirection: 'row', gap: 12, alignItems: 'flex-start' })
                            .children(
                              h.text
                                .style({ flex: 1, fontSize: 14, color: palette.text })
                                .children(
                                  `${index + 1}. ${pickedLabel(comment)}${versioned ? ` (v${comment.version})` : ''}: ${comment.words}`,
                                ),
                              QuietButton(
                                h,
                                palette,
                                'Remove',
                                AppMessage.PressedRemoveComment({ index }),
                                model.sending,
                              ).prop('accessibilityLabel', `Remove comment ${index + 1}`),
                            ),
                        ),
                        model.commentFailure === '' ? null : Alert(h, palette, model.commentFailure),
                        sendable === 0
                          ? null
                          : PrimaryButton(
                              h,
                              palette,
                              model.sending
                                ? 'Sending…'
                                : sendable === 1
                                  ? 'Send 1 comment'
                                  : `Send ${sendable} comments`,
                              AppMessage.PressedSendComments(),
                              model.sending,
                            ),
                      ),
                  )
                : null,
            ),
            model.sent > 0 && model.panel !== 'comments'
              ? h.text
                  .prop('testID', 'comments-sent')
                  .style({ fontSize: 13, color: palette.muted, paddingHorizontal: 16, paddingTop: 6 })
                  .children(sentLabel(model.sent))
              : null,
            h.view
              .style({ flexDirection: 'row', gap: 4, paddingHorizontal: 6, paddingVertical: 6 })
              .children(
                ...artifactKeys.map((pressed) =>
                  BarButton(
                    h,
                    palette,
                    'key',
                    artifactKeyLabels[pressed].shown,
                    AppMessage.PressedArtifactKey({ key: pressed }),
                    shown === null,
                  ).prop('accessibilityLabel', artifactKeyLabels[pressed].name),
                ),
                ask !== null
                  ? BarButton(
                      h,
                      palette,
                      'hide',
                      model.panel === 'answer' ? 'Hide' : 'Answer',
                      AppMessage.PressedAnswerSheet(),
                      false,
                    )
                  : null,
                model.receiver
                  ? BarButton(
                      h,
                      palette,
                      'hide',
                      model.panel === 'comments' ? 'Hide' : 'Comment',
                      AppMessage.PressedComment(),
                      shown === null,
                    )
                  : null,
              ),
            ZoomView(h, owner, model.zoom, model.zoomWidth),
          ),
    })
  },
})
