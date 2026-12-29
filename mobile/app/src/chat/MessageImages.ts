import * as Command from '@effect/ui/Command'
import * as Mount from '@effect/ui/Mount'
import type { Parsed } from 'attn-phone-core/asks/markdown'
import { toBase64 } from 'attn-phone-core/bytes'
import type { ChatView } from 'attn-phone-core/chat/chat'
import type { ChatAssistantRow } from 'attn-phone-core/chat/rows.generated'
import { isFileLink } from 'attn-phone-core/files'
import { HomeGatewayFileKind } from 'attn-phone-core/homeGateway/generated'
import { Effect, Option, Schema, Stream } from 'effect'
import type { ImageShown } from '../Markdown'
import { AppMessage, type GalleryPicture, type OpenSession } from '../model'
import { Phone } from '../Phone'

const rasterImageTypes: ReadonlySet<string> = new Set([
  'bmp',
  'gif',
  'jpeg',
  'jpg',
  'png',
  'tif',
  'tiff',
  'webp',
])

const isDataUrl = (src: string) => /^data:/i.test(src.trim())

const rasterExtension = (src: string) => {
  const path = src
    .trim()
    .replace(/[?#].*$/, '')
    .replace(/(:[0-9]{1,7}){1,2}$/, '')
  const name = path.slice(path.lastIndexOf('/') + 1)
  const dot = name.lastIndexOf('.')
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : ''
}

export const isLocalRasterImage = (src: string): boolean =>
  isFileLink(src) && rasterImageTypes.has(rasterExtension(src))

export const messageImageKey = (entryId: string, src: string) => `${entryId}\n${src}`

const splitMessageImageKey = (key: string): { readonly entryId: string; readonly src: string } | null => {
  const cut = key.indexOf('\n')
  return cut < 0 ? null : { entryId: key.slice(0, cut), src: key.slice(cut + 1) }
}

export const MessageImageRetry = Schema.Literals(['none', 'manual', 'auto'])
export type MessageImageRetry = typeof MessageImageRetry.Type

export const MessageImageState = Schema.Union([
  Schema.Struct({ status: Schema.Literal('loading') }),
  Schema.Struct({
    status: Schema.Literal('loaded'),
    uri: Schema.String,
    path: Schema.String,
    mediaType: Schema.String,
    bytes: Schema.Finite,
    width: Schema.Finite,
    height: Schema.Finite,
  }),
  Schema.Struct({
    status: Schema.Literal('failed'),
    message: Schema.String,
    retry: MessageImageRetry,
  }),
])
export type MessageImageState = typeof MessageImageState.Type

export type MessageImageStates = Readonly<Record<string, MessageImageState>>

const WantMessageImage = Mount.make(
  'attn/WantMessageImage',
  { args: { entryId: Schema.String, src: Schema.String } },
  (_, { entryId, src }) => Effect.succeed<AppMessage>(AppMessage.DrewMessageImage({ entryId, src })),
)

export class LoadMessageImage extends Command.Service<LoadMessageImage>()('attn/LoadMessageImage', {
  args: {
    pairingId: Schema.String,
    sessionId: Schema.String,
    entryId: Schema.String,
    src: Schema.String,
  },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, sessionId, entryId, src }) => {
        const key = messageImageKey(entryId, src)
        return phone
          .openFile(pairingId, { target: src, shownBy: { session_id: sessionId, entry_id: entryId } })
          .pipe(
            Stream.filter(
              (news) => news._tag !== 'Receiving' || news.file.kind !== HomeGatewayFileKind.Picture,
            ),
            Stream.take(1),
            Stream.runHead,
            Effect.map((result) => {
              if (Option.isNone(result))
                return AppMessage.FailedLoadMessageImage({
                  key,
                  message: 'Could not load image.',
                  retry: 'auto',
                })
              const news = result.value
              if (news._tag === 'Failed')
                return AppMessage.FailedLoadMessageImage({
                  key,
                  message: news.message,
                  retry: news.refused ? 'manual' : 'auto',
                })
              if (news._tag !== 'Saved' || news.file.kind !== HomeGatewayFileKind.Picture)
                return AppMessage.FailedLoadMessageImage({
                  key,
                  message: 'This image opens on your computer.',
                  retry: 'none',
                })
              return AppMessage.SucceededLoadMessageImage({
                key,
                uri: news.file.uri,
                path: news.file.path,
                mediaType: news.file.mediaType,
                bytes: news.file.bytes,
              })
            }),
          )
      }
    }),
  )
}

const GalleryFile = Schema.Struct({
  path: Schema.String,
  mediaType: Schema.String,
  bytes: Schema.Finite,
  name: Schema.String,
})
type GalleryFile = typeof GalleryFile.Type

export class ReadMessageGallery extends Command.Service<ReadMessageGallery>()('attn/ReadMessageGallery', {
  args: { files: Schema.Array(GalleryFile), at: Schema.Finite },
  success: AppMessage,
  mode: 'switch',
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ files, at }) =>
        Effect.gen(function* () {
          const pictures: Array<GalleryPicture> = []
          let pressed = -1
          for (let index = 0; index < files.length; index++) {
            const file = files[index]!
            const read = yield* phone.readFileBytes(file.path, file.bytes).pipe(
              Effect.match({
                onSuccess: (bytes) => ({ ok: true as const, bytes }),
                onFailure: ({ message }) => ({ ok: false as const, message }),
              }),
            )
            if (!read.ok) {
              if (index === at) return AppMessage.FailedMessageGallery({ message: read.message })
              continue
            }
            if (index === at) pressed = pictures.length
            pictures.push({
              url: `data:${file.mediaType};base64,${toBase64(read.bytes)}`,
              name: file.name,
            })
          }
          return pressed < 0
            ? AppMessage.FailedMessageGallery({ message: 'Could not open this image.' })
            : AppMessage.OpenedMessageGallery({ pictures, at: pressed })
        })
    }),
  )
}

export const messageImageShown = (
  images: MessageImageStates,
  entryId: string,
  src: string,
  { canLoad, streaming }: { readonly canLoad: boolean; readonly streaming: boolean },
): ImageShown => {
  if (isDataUrl(src)) return { status: 'failed', message: 'This image opens on your computer.' }
  if (!canLoad || !isLocalRasterImage(src)) return { status: 'link' }
  const key = messageImageKey(entryId, src)
  const shown = images[key]
  if (shown === undefined)
    return streaming
      ? { status: 'loading' }
      : { status: 'loading', mount: WantMessageImage({ entryId, src }) }
  switch (shown.status) {
    case 'loading':
      return { status: 'loading' }
    case 'loaded':
      return { status: 'loaded', key, still: shown.uri, width: shown.width, height: shown.height }
    case 'failed':
      return {
        status: 'failed',
        message: shown.message,
        ...(shown.retry !== 'none' ? { retry: AppMessage.PressedRetryMessageImage({ key }) } : {}),
      }
  }
}

export const loadMessageImages = (
  images: MessageImageStates,
  open: OpenSession,
  targets: ReadonlyArray<{ readonly entryId: string; readonly src: string }>,
) => ({
  images: {
    ...images,
    ...Object.fromEntries(
      targets.map(({ entryId, src }) => [messageImageKey(entryId, src), { status: 'loading' as const }]),
    ),
  },
  run: targets.map(({ entryId, src }) => LoadMessageImage.make({ ...open, entryId, src })),
})

export const failedMessageImages = (
  images: MessageImageStates,
): ReadonlyArray<{ readonly entryId: string; readonly src: string }> =>
  Object.entries(images).flatMap(([key, shown]) => {
    if (shown.status !== 'failed' || shown.retry !== 'auto') return []
    const parsed = splitMessageImageKey(key)
    return parsed === null ? [] : [parsed]
  })

export const messageImagesAfter = (
  images: MessageImageStates,
  open: OpenSession,
  message: AppMessage,
):
  | {
      readonly images: MessageImageStates
      readonly run: ReadonlyArray<ReturnType<typeof LoadMessageImage.make>>
    }
  | undefined => {
  switch (message._tag) {
    case 'DrewMessageImage': {
      const key = messageImageKey(message.entryId, message.src)
      return images[key] === undefined
        ? loadMessageImages(images, open, [{ entryId: message.entryId, src: message.src }])
        : { images, run: [] }
    }
    case 'PressedRetryMessageImage': {
      const parsed = splitMessageImageKey(message.key)
      const shown = images[message.key]
      if (parsed === null || shown?.status !== 'failed' || shown.retry === 'none') return { images, run: [] }
      return loadMessageImages(images, open, [parsed])
    }
    case 'SucceededLoadMessageImage': {
      const { key, uri, path, mediaType, bytes } = message
      return {
        images: {
          ...images,
          [key]: { status: 'loaded', uri, path, mediaType, bytes, width: 0, height: 0 },
        },
        run: [],
      }
    }
    case 'FailedLoadMessageImage': {
      const { key, message: why, retry } = message
      return {
        images: { ...images, [key]: { status: 'failed', message: why, retry } },
        run: [],
      }
    }
    case 'LoadedImageView': {
      const shown = images[message.key]
      if (shown === undefined) return undefined
      return shown.status === 'loaded' && (shown.width !== message.width || shown.height !== message.height)
        ? {
            images: {
              ...images,
              [message.key]: { ...shown, width: message.width, height: message.height },
            },
            run: [],
          }
        : { images, run: [] }
    }
    default:
      return undefined
  }
}

const assistantRowById = (view: ChatView, entryId: string): ChatAssistantRow | undefined => {
  for (const shown of [view.rows, ...Array.from(view.unfolded.values(), (work) => work.rows)]) {
    const found = shown.find((row): row is ChatAssistantRow => row._tag === 'assistant' && row.id === entryId)
    if (found !== undefined) return found
  }
  return undefined
}

export const messageGalleryRequest = (
  view: ChatView | null,
  images: MessageImageStates,
  key: string,
  parsed: (row: ChatAssistantRow) => Parsed,
): { readonly files: ReadonlyArray<GalleryFile>; readonly at: number } | null => {
  if (view === null) return null
  const target = splitMessageImageKey(key)
  if (target === null) return null
  const row = assistantRowById(view, target.entryId)
  if (row === undefined) return null
  const seen = new Set<string>()
  const files: Array<GalleryFile & { readonly src: string }> = []
  for (const image of parsed(row).images) {
    if (seen.has(image.src)) continue
    seen.add(image.src)
    const shown = images[messageImageKey(target.entryId, image.src)]
    if (shown?.status === 'loaded')
      files.push({
        src: image.src,
        path: shown.path,
        mediaType: shown.mediaType,
        bytes: shown.bytes,
        name: image.alt || 'Picture',
      })
  }
  const at = files.findIndex((file) => file.src === target.src)
  return at < 0
    ? null
    : {
        files: files.map(({ path, mediaType, bytes, name }) => ({ path, mediaType, bytes, name })),
        at,
      }
}
