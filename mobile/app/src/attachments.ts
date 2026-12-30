import * as Command from '@effect/ui/Command'
import * as Subscription from '@effect/ui/Subscription'
import {
  activeAskAttachments,
  askKey,
  type AskAttachment,
  type Draft,
  type PhoneAsk,
} from 'attn-phone-core/asks/ask'
import { pressFailure, type PressFailure } from 'attn-phone-core/chat/failure'
import type { Home } from 'attn-phone-core/queue'
import { Effect, Schema, Stream } from 'effect'
import { composerKey } from './chatDrafts'
import {
  AppMessage,
  AttachTarget,
  AttachmentSource,
  OwnerMessage,
  type ChatDraft,
  type GalleryPicture,
  type OwnerModel,
  type StagedUpload,
} from './model'
import { Phone, type BringNews, type UploadNews } from './Phone'

export const isDiscardedError = (message: string): boolean =>
  /was discarded|is discarded|not finalized|was not uploaded for this ask|expected ready|expired/i.test(
    message,
  )

export const isChatDraftUploading = (draft: Pick<ChatDraft, 'pendingPictures' | 'files'>): boolean =>
  draft.pendingPictures.some((picture) => picture.status === 'uploading') ||
  draft.files.some((file) => file.status === 'uploading' || file.status === 'bringing')

export const chatDraftAttachmentFailure = (
  draft: Pick<ChatDraft, 'pendingPictures' | 'files'>,
): ({ readonly id: string } & PressFailure) | undefined => {
  const picture = draft.pendingPictures.find(
    (item) => item.status === 'failed' && item.error && !item.errorDismissed,
  )
  if (picture !== undefined)
    return { id: picture.id, ...pressFailure('Could not attach the picture', picture.error ?? undefined) }
  const file = draft.files.find((item) => item.status === 'failed' && item.error && !item.errorDismissed)
  if (file !== undefined)
    return { id: file.id, ...pressFailure(`Could not attach ${file.name}`, file.error ?? undefined) }
  return undefined
}

export const allAskDraftAttachments = (draft: Draft): ReadonlyArray<AskAttachment> => [
  ...Object.values(draft.answers).flatMap((answer) => answer.attachments),
  ...draft.attachments,
]

export const markExpiredAskAttachments = (
  ask: PhoneAsk,
  draft: Draft,
  uploads: OwnerModel['askUploads'],
  message: string,
): { readonly draft: Draft; readonly uploads: OwnerModel['askUploads'] } => {
  const active = activeAskAttachments(ask, draft)
  const byId = active.filter((item) => message.includes(item.id))
  const targets =
    byId.length > 0 ? byId : isDiscardedError(message) ? active.filter((item) => item.status === 'ready') : []
  if (targets.length === 0) return { draft, uploads }
  const targetIds = new Set(targets.map((item) => item.id))
  const nextUploads: Record<string, StagedUpload> = { ...uploads }
  const failItem = (item: AskAttachment): AskAttachment => {
    if (!targetIds.has(item.id)) return item
    const staged = nextUploads[item.id]
    if (staged !== undefined) nextUploads[item.id] = { ...staged, needsFreshId: true, refused: true }
    return {
      ...item,
      status: 'failed',
      error:
        staged !== undefined
          ? 'Upload expired on home. Tap Retry to upload again.'
          : 'Upload expired on home. Remove and attach again.',
    }
  }
  const answers = Object.fromEntries(
    Object.entries(draft.answers).map(([key, answer]) => [
      key,
      answer.attachments.some((item) => targetIds.has(item.id))
        ? { ...answer, attachments: answer.attachments.map(failItem) }
        : answer,
    ]),
  )
  return {
    draft: { ...draft, answers, attachments: draft.attachments.map(failItem) },
    uploads: nextUploads,
  }
}

export class PickAttachments extends Command.Service<PickAttachments>()('attn/PickAttachments', {
  args: { target: AttachTarget, source: AttachmentSource },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ target, source }) =>
        phone.pickAttachments(source, target.kind === 'chat' ? 'chat' : 'ask').pipe(
          Effect.match({
            onSuccess: (files) => OwnerMessage.PickedAttachments({ target, source, files }),
            onFailure: ({ message }) => OwnerMessage.FailedPickAttachments({ target, message }),
          }),
        )
    }),
  )
}

export class DiscardAttachment extends Command.Service<DiscardAttachment>()('attn/DiscardAttachment', {
  args: { pairingId: Schema.String, attachmentId: Schema.String, attempt: Schema.Finite },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.map(
      Phone,
      (phone) =>
        ({ pairingId, attachmentId, attempt }) =>
          Effect.map(phone.discardAttachment(pairingId, attachmentId), (outcome) =>
            OwnerMessage.AnsweredDiscardAttachment({ pairingId, attachmentId, attempt, outcome }),
          ),
    ),
  )
}

export class RemoveUpload extends Command.Service<RemoveUpload>()('attn/RemoveUpload', {
  args: { localPath: Schema.String },
  success: Schema.Void,
}) {
  static readonly layer = this.toLayer(
    Effect.map(
      Phone,
      (phone) =>
        ({ localPath }) =>
          phone.removeUpload(localPath),
    ),
  )
}

export const discardAttachmentCommand = (pairingId: string, attachmentId: string, attempt: number) =>
  DiscardAttachment.make({ pairingId, attachmentId, attempt })

export const removeUploadCommand = (localPath: string) =>
  RemoveUpload.make({ localPath }).pipe(Command.asNoop)

export const GallerySource = Schema.Union([
  Schema.Struct({ kind: Schema.Literal('url'), url: Schema.String, name: Schema.String }),
  Schema.Struct({
    kind: Schema.Literal('upload'),
    path: Schema.String,
    size: Schema.Finite,
    mediaType: Schema.String,
    name: Schema.String,
  }),
])
export type GallerySource = typeof GallerySource.Type

export class ReadUploadGallery extends Command.Service<ReadUploadGallery>()('attn/ReadUploadGallery', {
  args: { sources: Schema.Array(GallerySource), at: Schema.Finite },
  success: AppMessage,
  mode: 'switch',
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ sources, at }) =>
        Effect.gen(function* () {
          const pictures: Array<GalleryPicture> = []
          let pressed = -1
          for (let index = 0; index < sources.length; index++) {
            const source = sources[index]!
            if (source.kind === 'url') {
              if (index === at) pressed = pictures.length
              pictures.push({ url: source.url, name: source.name })
              continue
            }
            const read = yield* phone.readUploadDataUrl(source.path, source.size, source.mediaType).pipe(
              Effect.match({
                onSuccess: (url) => ({ ok: true as const, url }),
                onFailure: ({ message }) => ({ ok: false as const, message }),
              }),
            )
            if (!read.ok) {
              if (index === at) return AppMessage.FailedUploadGallery({ message: read.message })
              continue
            }
            if (index === at) pressed = pictures.length
            pictures.push({ url: read.url, name: source.name })
          }
          return pressed < 0
            ? AppMessage.FailedUploadGallery({ message: 'Could not open this image.' })
            : AppMessage.OpenedUploadGallery({ pictures, at: pressed })
        })
    }),
  )
}

const uploadNewsMessage = (target: AttachTarget, attachmentId: string, news: UploadNews): OwnerMessage => {
  switch (news._tag) {
    case 'Progress':
      return OwnerMessage.ProgressedUpload({
        target,
        attachmentId,
        sent: news.sent,
        total: news.total,
      })
    case 'Uploaded':
      return OwnerMessage.SucceededUpload({
        target,
        attachmentId,
        bytes: news.result.bytes,
        mediaType: news.result.mediaType,
        ...(news.result.width !== undefined ? { width: news.result.width } : {}),
        ...(news.result.height !== undefined ? { height: news.result.height } : {}),
      })
    case 'Failed':
      return OwnerMessage.FailedUpload({
        target,
        attachmentId,
        message: news.message,
        refused: news.refused,
      })
  }
}

const bringNewsMessage = (
  pairingId: string,
  sessionId: string,
  attachmentId: string,
  news: BringNews,
): OwnerMessage =>
  news._tag === 'Brought'
    ? OwnerMessage.SucceededBringChatFile({ pairingId, sessionId, attachmentId, path: news.path })
    : OwnerMessage.FailedBringChatFile({
        pairingId,
        sessionId,
        attachmentId,
        message: news.message,
        refused: news.refused,
      })

const uploadSubscription = (
  target: AttachTarget,
  owner: { readonly kind: 'chat' | 'ask'; readonly id: string },
  attachmentId: string,
  name: string,
  size: number,
  isImage: boolean,
  staged: StagedUpload,
) =>
  Subscription.make('upload', [attachmentId, staged.attempt], () =>
    Stream.unwrap(
      Effect.map(Phone, (phone) =>
        phone.uploadAttachment(target.pairingId, {
          owner,
          attachmentId,
          name,
          size,
          isImage,
          localPath: staged.path,
        }),
      ),
    ).pipe(Stream.map((news) => uploadNewsMessage(target, attachmentId, news))),
  )

const bringSubscription = (
  pairingId: string,
  sessionId: string,
  attachmentId: string,
  staged: StagedUpload,
) =>
  Subscription.make('bring', [attachmentId, staged.attempt], () =>
    Stream.unwrap(Effect.map(Phone, (phone) => phone.bringChatFile(pairingId, sessionId, attachmentId))).pipe(
      Stream.map((news) => bringNewsMessage(pairingId, sessionId, attachmentId, news)),
    ),
  )

const homeForPrefixedKey = (
  homes: ReadonlyArray<Home>,
  key: string,
): { readonly pairingId: string; readonly rest: string } | null => {
  for (const home of homes) {
    const prefix = `${home.pairing.id}/`
    if (key.startsWith(prefix)) return { pairingId: home.pairing.id, rest: key.slice(prefix.length) }
  }
  return null
}

export const attachmentSubscriptions = (model: OwnerModel) => {
  if (!model.foreground) return []
  const subs: Array<ReturnType<typeof uploadSubscription> | ReturnType<typeof bringSubscription>> = []
  for (const [key, draft] of Object.entries(model.chatDrafts)) {
    const matched = homeForPrefixedKey(model.homes, key)
    if (matched === null) continue
    const { pairingId, rest: sessionId } = matched
    const target: AttachTarget = { kind: 'chat', pairingId, sessionId }
    const owner = { kind: 'chat' as const, id: sessionId }
    for (const picture of draft.pendingPictures) {
      if (picture.status !== 'uploading') continue
      const staged = draft.phoneUploads[picture.id]
      if (staged === undefined) continue
      subs.push(uploadSubscription(target, owner, picture.id, picture.name, picture.size, true, staged))
    }
    for (const file of draft.files) {
      const staged = draft.phoneUploads[file.id]
      if (staged === undefined) continue
      if (file.status === 'uploading') {
        subs.push(uploadSubscription(target, owner, file.id, file.name, staged.size, false, staged))
      } else if (file.status === 'bringing') {
        subs.push(bringSubscription(pairingId, sessionId, file.id, staged))
      }
    }
  }
  for (const [key, draft] of Object.entries(model.drafts)) {
    const matched = homeForPrefixedKey(model.homes, key)
    if (matched === null) continue
    const { pairingId, rest: askId } = matched
    const owner = { kind: 'ask' as const, id: askId }
    for (const [questionKey, answer] of Object.entries(draft.answers)) {
      const target: AttachTarget = { kind: 'askQuestion', pairingId, askId, questionKey }
      for (const item of answer.attachments) {
        if (item.status !== 'uploading') continue
        const staged = model.askUploads[item.id]
        if (staged === undefined) continue
        subs.push(uploadSubscription(target, owner, item.id, item.name, item.size, item.isImage, staged))
      }
    }
    const noteTarget: AttachTarget = { kind: 'askNote', pairingId, askId }
    for (const item of draft.attachments) {
      if (item.status !== 'uploading') continue
      const staged = model.askUploads[item.id]
      if (staged === undefined) continue
      subs.push(uploadSubscription(noteTarget, owner, item.id, item.name, item.size, item.isImage, staged))
    }
  }
  return subs
}

export const chatStagedPathsForPairing = (
  chatDrafts: OwnerModel['chatDrafts'],
  pairingId: string,
): ReadonlyArray<string> => {
  const prefix = composerKey({ pairingId, sessionId: '' })
  return Object.entries(chatDrafts).flatMap(([key, draft]) =>
    key.startsWith(prefix) ? Object.values(draft.phoneUploads).map((staged) => staged.path) : [],
  )
}

export const askStagedPathsForPairing = (
  drafts: OwnerModel['drafts'],
  askUploads: OwnerModel['askUploads'],
  pairingId: string,
): { readonly ids: ReadonlyArray<string>; readonly paths: ReadonlyArray<string> } => {
  const prefix = askKey(pairingId, '')
  const ids = Object.entries(drafts).flatMap(([key, draft]) =>
    key.startsWith(prefix) ? allAskDraftAttachments(draft).map((item) => item.id) : [],
  )
  const paths = ids.flatMap((id) => {
    const staged = askUploads[id]
    return staged === undefined ? [] : [staged.path]
  })
  return { ids, paths }
}
