import * as Native from '@effect/ui-native/Native'
import * as Command from '@effect/ui/Command'
import * as Component from '@effect/ui/Component'
import * as Renderer from '@effect/ui/Renderer'
import * as Subscription from '@effect/ui/Subscription'
import { askKey, questionsOf } from 'attn-phone-core/asks/ask'
import { fromBase64 } from 'attn-phone-core/bytes'
import { homeArtifactsApi } from 'attn-phone-core/link'
import { sha256 } from '@noble/hashes/sha2.js'
import { bytesToHex } from '@noble/hashes/utils.js'
import type { HomeGatewayArtifactChunk } from 'attn-phone-core/homeGateway/generated'
import { Effect, Option, Schema, Stream } from 'effect'
import { artifactWebView } from './ArtifactView'
import {
  artifactBaseUrl,
  artifactKeyLabels,
  artifactKeys,
  artifactPage,
  keyScript,
  maxArtifactBytes,
} from './artifactPage'
import { AskScreen, askContext } from './AskScreen'
import { AppMessage, isOwnerMessage, type OwnerModel } from './model'
import { Owner, answeringOf, askRowOf, draftOf, replyFailure } from './Owner'
import { paletteOf } from './Page'
import { Phone, PhoneError } from './Phone'
import { mounted, navigationOf } from './routes'
import { Alert, BarButton, QuietButton, waitedFor } from './ui'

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
          return AppMessage.LoadedArtifact({
            version: first.version,
            html: artifactPage(new TextDecoder().decode(bytes), {
              policy: first.policy,
              width: first.width ?? null,
              state,
            }),
          })
        }).pipe(
          Effect.catch((error) => Effect.succeed(AppMessage.FailedArtifact({ message: error.message }))),
        )
    }),
  )
}

const ArtifactView = Native.ref('ArtifactView')

const PressArtifactKey = Command.make(
  'attn/PressArtifactKey',
  { args: { key: Schema.Literals(artifactKeys) } },
  ({ key }) =>
    Effect.flatMap(
      Renderer.Refs.use((refs) => refs.lookup(ArtifactView)),
      (node) =>
        Native.Host.useSync((host) => {
          if (Option.isSome(node)) host.command(node.value, 'injectJavaScript', [keyScript(key)])
          return Component.noop
        }),
    ),
)

const artifactChanges = (pairingId: string, artifactId: string) =>
  Subscription.make('artifact-changes', [pairingId, artifactId], () =>
    Stream.unwrap(Effect.map(Phone, (phone) => phone.watchArtifact(pairingId, artifactId))).pipe(
      Stream.map((change) => AppMessage.ChangedArtifact(change)),
    ),
  )

const homeOf = (owner: OwnerModel, pairingId: string) =>
  owner.homes.find((home) => home.pairing.id === pairingId)

type Asked = { readonly pairingId: string; readonly artifactId: string; readonly state: string }

const load = ({ pairingId, artifactId, state }: Asked, version: number | null) =>
  LoadArtifact.make({ pairingId, artifactId, version, state })

const Shown = Schema.Struct({ version: Schema.Finite, html: Schema.String })

export const Artifact = Native.component({
  name: 'Artifact',
  props: Schema.Struct({
    pairingId: Schema.String,
    askId: Schema.String,
    artifactId: Schema.String,
    state: Schema.String,
  }),
  model: Schema.Struct({
    shown: Schema.NullOr(Shown),
    fetching: Schema.Boolean,
    failure: Schema.String,
    latest: Schema.Finite,
    withdrawn: Schema.Boolean,
    sheet: Schema.Boolean,
  }),
  message: AppMessage,
  reads: { owner: { owner: Owner, onChange: () => AppMessage.ChangedOwner() } },
}).make({
  init: ($) =>
    $.set({ shown: null, fetching: false, failure: '', latest: 0, withdrawn: false, sheet: false }).run(
      mounted,
    ),
  update: ($, message) => {
    const begin = () => {
      if ($.model.fetching || $.model.shown !== null || $.model.failure !== '') return $.model
      const home = homeOf($.reads.owner, $.props.pairingId)
      if (home === undefined || home.api === 0) return $.model
      if (home.api < homeArtifactsApi) return $.evolve({ failure: tooOldHome(home.pairing.homeName) })
      return $.evolve({ fetching: true }).run(load($.props, null))
    }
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
      case 'LoadedArtifact':
        return $.evolve({
          shown: { version: message.version, html: message.html },
          fetching: false,
          failure: '',
          latest: (latest) => Math.max(latest, message.version),
        })
      case 'FailedArtifact':
        return $.evolve({ fetching: false, failure: message.message })
      case 'FailedArtifactView':
        return $.evolve({ shown: null, failure: `The artifact did not load: ${message.message}` })
      case 'ChangedArtifact':
        return $.evolve({ latest: message.version, withdrawn: message.withdrawn })
      case 'PressedNewVersion':
        return $.model.fetching || $.model.shown === null || $.model.latest <= $.model.shown.version
          ? $.model
          : $.evolve({ fetching: true, failure: '' }).run(load($.props, $.model.latest))
      case 'PressedArtifactKey':
        return $.run(PressArtifactKey.make({ key: message.key }))
      case 'PressedAnswerSheet':
        return $.evolve({ sheet: (open) => !open })
      default: {
        const go = navigationOf(message)
        return go ? $.run(go) : isOwnerMessage(message) ? $.send(Owner, message) : $.model
      }
    }
  },
  subscriptions: ({ props }) => [artifactChanges(props.pairingId, props.artifactId)],
  view: (h, model) => {
    const owner = h.reads.owner
    const palette = paletteOf(owner)
    const { pairingId, askId, artifactId } = h.props
    const row = askRowOf(owner, pairingId, askId)
    const key = askKey(pairingId, askId)
    const answering = answeringOf(owner, key)
    const answerable =
      row !== undefined &&
      row.ask.reply === null &&
      row.ask.tooLarge === null &&
      questionsOf(row.ask).length > 0
    const shown = model.shown
    const newer = shown !== null && model.latest > shown.version
    const retry = model.withdrawn
      ? null
      : QuietButton(h, palette, 'Retry', AppMessage.PressedRetryArtifact(), model.fetching)
    return h.view
      .prop('testID', 'artifact-screen')
      .style({ flex: 1, backgroundColor: palette.page })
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
                .style({ flex: 1, backgroundColor: 'white' })
                .on('loadingError', (failure: { readonly description?: string }) =>
                  AppMessage.FailedArtifactView({
                    message: failure.description ?? 'the web view reported an error',
                  }),
                )
                .on('renderProcessGone', () =>
                  AppMessage.FailedArtifactView({ message: 'Android stopped the web view' }),
                )
                .on('contentProcessDidTerminate', () =>
                  AppMessage.FailedArtifactView({ message: 'iOS stopped the web view' }),
                ),
          model.sheet && answerable
            ? h.view
                .prop('testID', 'artifact-answer')
                .style({
                  position: 'absolute',
                  left: 0,
                  right: 0,
                  bottom: 0,
                  maxHeight: '75%',
                  backgroundColor: palette.page,
                  borderTopLeftRadius: 16,
                  borderTopRightRadius: 16,
                  borderTopWidth: 1,
                  borderColor: palette.line,
                })
                .children(
                  h.scroll
                    .style({ flexGrow: 0 })
                    .prop('contentContainerStyle', { padding: 16 })
                    .prop('keyboardShouldPersistTaps', 'handled')
                    .prop('automaticallyAdjustKeyboardInsets', true)
                    .children(
                      AskScreen(
                        h,
                        palette,
                        askContext(owner, null, [], palette, row),
                        {
                          row,
                          draft: draftOf(owner, key),
                          sending: answering?.status === 'sending',
                          error: answering?.status === 'failed' ? answering.message : '',
                          followsOpen: false,
                        },
                        owner.now,
                        waitedFor,
                        'questions',
                      ),
                    ),
                )
            : null,
        ),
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
            answerable
              ? BarButton(
                  h,
                  palette,
                  'hide',
                  model.sheet ? 'Hide' : 'Answer',
                  AppMessage.PressedAnswerSheet(),
                  false,
                )
              : null,
          ),
      )
  },
})
