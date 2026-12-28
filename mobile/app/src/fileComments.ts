import * as Command from '@effect/ui/Command'
import { shownBySurface } from 'attn-phone-core/moduleCards'
import { homeCommentsApi, homeSessionFilesApi } from 'attn-phone-core/link'
import type { Home } from 'attn-phone-core/queue'
import { Effect, Schema } from 'effect'
import {
  AppMessage,
  FileNamed,
  KeptComment,
  OwnerMessage,
  type CommentDraft,
  type FileComments,
  type OwnerModel,
} from './model'
import { Phone } from './Phone'
import type { OpenedFile } from './savedFiles'

export const shownByOf = ({ askId, sessionId, entryId, seedId, surfaceId, notebook }: FileNamed) => ({
  ...(askId === undefined ? {} : { ask_id: askId }),
  ...(sessionId === undefined ? {} : { session_id: sessionId }),
  ...(entryId === undefined ? {} : { entry_id: entryId }),
  ...(seedId === undefined ? {} : { seed_id: seedId }),
  ...(surfaceId === undefined ? {} : shownBySurface(surfaceId)),
  ...(notebook === undefined ? {} : { notebook }),
})

/** The file as comments name it, whichever link opened it: a note by its own path, a session's file by its whole path. */
export const commentedFile = (
  { pairingId, sessionId }: FileNamed,
  { notebookPath, sessionPath }: Pick<OpenedFile, 'notebookPath' | 'sessionPath'>,
): FileNamed | null => {
  if (notebookPath !== undefined) return { pairingId, notebook: '', target: notebookPath }
  return sessionId === undefined || sessionPath === undefined
    ? null
    : { pairingId, sessionId, target: sessionPath }
}

/** What a person calls the file that a comment is on. */
export const fileWord = ({ notebook }: FileNamed) => (notebook === undefined ? 'file' : 'note')

export const commentsApiOf = ({ notebook }: FileNamed) =>
  notebook === undefined ? homeSessionFilesApi : homeCommentsApi

export const commentsOn = (pairingId: string) => `${pairingId} `

export const fileKey = (file: FileNamed) =>
  `${commentsOn(file.pairingId)}${JSON.stringify([shownByOf(file), file.target])}`

export const emptyComment: CommentDraft = { text: '', passage: null }

export const takesComments = (home: Home | undefined, file: FileNamed): home is Home =>
  home?.status === 'online' && home.api >= commentsApiOf(file)

export const named = (names: ReadonlyArray<string>) =>
  names.length < 2 ? (names[0] ?? 'nobody') : `${names.slice(0, -1).join(', ')} and ${names.at(-1)}`

const saidOf = (
  hadPassage: boolean,
  sentTo: ReadonlyArray<string>,
  isOnPassage: boolean,
  isOnFile: boolean,
  word: string,
) => {
  const sent = `Sent to ${named(sentTo)}.`
  if (!isOnFile)
    return `${sent} attn shows no comments on this kind of file, so only ${named(sentTo)} has it.`
  return hadPassage && !isOnPassage
    ? `${sent} attn could not tell which passage you meant, because the ${word} holds it more than once or has changed. The comment is about the whole ${word} and quotes the passage.`
    : sent
}

export class SendComment extends Command.Service<SendComment>()('attn/SendComment', {
  args: { comment: KeptComment },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ comment: { id, file, text, passage } }) => {
        const command = {
          cmd: 'file_comment',
          id,
          shown_by: shownByOf(file),
          target: file.target,
          text,
          ...(passage === null ? {} : { passage: passage.text, is_passage_unique: passage.isUnique }),
        }
        return phone.request(file.pairingId, command).pipe(
          Effect.match({
            onSuccess: (reply) => {
              if (reply.event !== 'file_comment_result')
                return OwnerMessage.AnsweredComment({
                  id,
                  outcome: 'refused',
                  said: `the home answered ${reply.event}`,
                })
              return reply.error === undefined
                ? OwnerMessage.AnsweredComment({
                    id,
                    outcome: 'sent',
                    said: saidOf(
                      passage !== null,
                      reply.sent_to,
                      reply.is_on_passage,
                      reply.is_on_file,
                      fileWord(file),
                    ),
                  })
                : OwnerMessage.AnsweredComment({ id, outcome: 'refused', said: reply.error })
            },
            onFailure: () => OwnerMessage.AnsweredComment({ id, outcome: 'lost', said: '' }),
          }),
        )
      }
    }),
  )
}

export class KeepComment extends Command.Service<KeepComment>()('attn/KeepComment', {
  args: { pairingId: Schema.String, id: Schema.String, comment: Schema.NullOr(KeptComment) },
  success: OwnerMessage,
  mode: 'queue',
  group: ['id'],
}) {
  static readonly layer = this.toLayer(
    Effect.map(
      Phone,
      (phone) =>
        ({ pairingId, id, comment }) =>
          Effect.map(phone.keepComment(pairingId, id, comment), (isStored) =>
            OwnerMessage.StoredComment({ id, isStored }),
          ),
    ),
  )
}

export class ReadComments extends Command.Service<ReadComments>()('attn/ReadComments', {
  args: { file: FileNamed },
  success: AppMessage,
  mode: 'switch',
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      const failed = (error: string) =>
        AppMessage.ReadComments({ comments: { threads: [], goesTo: [], noReceiver: '', error } })
      return ({ file }) =>
        phone
          .request(file.pairingId, {
            cmd: 'file_comments',
            shown_by: shownByOf(file),
            target: file.target,
          })
          .pipe(
            Effect.match({
              onSuccess: (reply) => {
                if (reply.event !== 'file_comments_result') return failed(`the home answered ${reply.event}`)
                if (reply.error !== undefined) return failed(reply.error)
                const threads: FileComments['threads'] = reply.threads.map((thread) => ({
                  id: thread.id,
                  quote: thread.quote,
                  isPassageGone: thread.is_passage_gone,
                  isResolved: thread.is_resolved,
                  messages: thread.messages.map((message) => ({
                    id: message.id,
                    by: message.by,
                    isUser: message.is_user,
                    text: message.text,
                    at: message.at.getTime(),
                  })),
                }))
                return AppMessage.ReadComments({
                  comments: {
                    threads,
                    goesTo: reply.goes_to,
                    noReceiver: reply.no_receiver ?? '',
                    error: '',
                  },
                })
              },
              onFailure: ({ message }) => failed(message),
            }),
          )
    }),
  )
}

type Out = {
  readonly model: OwnerModel
  readonly commands: ReadonlyArray<ReturnType<typeof SendComment.make> | ReturnType<typeof KeepComment.make>>
}

const keep = (comment: KeptComment) =>
  KeepComment.make({ pairingId: comment.file.pairingId, id: comment.id, comment })

const drop = ({ id, file }: KeptComment) => KeepComment.make({ pairingId: file.pairingId, id, comment: null })

const homeOf = (model: OwnerModel, comment: KeptComment) =>
  model.homes.find(({ pairing }) => pairing.id === comment.file.pairingId)

const sendable = (model: OwnerModel, comment: KeptComment) =>
  takesComments(homeOf(model, comment), comment.file) ? [SendComment.make({ comment })] : []

/** The comments that wait for a home that just answered. */
export const waitingComments = (model: OwnerModel, pairingId: string) =>
  model.comments
    .filter(({ file, refusal }) => file.pairingId === pairingId && refusal === '')
    .flatMap((comment) => sendable(model, comment))

export const submittedComment = (model: OwnerModel, file: FileNamed, id: string): Out => {
  const key = fileKey(file)
  const { text, passage } = model.commentDrafts[key] ?? emptyComment
  if (text.trim() === '' || model.comments.some((comment) => comment.id === id))
    return { model, commands: [] }
  const comment: KeptComment = {
    kind: 'comment',
    id,
    file,
    text: text.trim(),
    passage,
    at: model.comments.reduce((latest, { at }) => Math.max(latest, at + 1), model.now),
    refusal: '',
  }
  const next = {
    ...model,
    comments: [...model.comments, comment],
    commentDrafts: { ...model.commentDrafts, [key]: emptyComment },
  }
  return { model: next, commands: [keep(comment), ...sendable(next, comment)] }
}

export const answeredComment = (
  model: OwnerModel,
  { id, outcome, said }: { readonly id: string; readonly outcome: string; readonly said: string },
): Out => {
  const comment = model.comments.find((kept) => kept.id === id)
  if (comment === undefined || outcome === 'lost') return { model, commands: [] }
  if (outcome === 'refused') {
    const refused = { ...comment, refusal: said }
    return {
      model: { ...model, comments: model.comments.map((kept) => (kept.id === id ? refused : kept)) },
      commands: [keep(refused)],
    }
  }
  const key = fileKey(comment.file)
  return {
    model: {
      ...model,
      comments: model.comments.filter((kept) => kept.id !== id),
      commentAnswers: {
        ...model.commentAnswers,
        [key]: { count: (model.commentAnswers[key]?.count ?? 0) + 1, said },
      },
    },
    commands: [drop(comment)],
  }
}

export const retriedComment = (model: OwnerModel, id: string): Out => {
  const comment = model.comments.find((kept) => kept.id === id)
  if (comment === undefined) return { model, commands: [] }
  const waiting = { ...comment, refusal: '' }
  const next = { ...model, comments: model.comments.map((kept) => (kept.id === id ? waiting : kept)) }
  return { model: next, commands: [keep(waiting), ...sendable(next, waiting)] }
}

export const discardedComment = (model: OwnerModel, id: string): Out => {
  const comment = model.comments.find((kept) => kept.id === id)
  if (comment === undefined) return { model, commands: [] }
  return {
    model: { ...model, comments: model.comments.filter((kept) => kept.id !== id) },
    commands: [drop(comment)],
  }
}
