import * as Command from '@effect/ui/Command'
import { homeSessionFilesApi } from 'attn-phone-core/link'
import type { Home } from 'attn-phone-core/queue'
import { Effect, Schema } from 'effect'
import { composerKey } from './chatDrafts'
import { OwnerMessage, type OpenSession, type OwnerModel, type SessionFilesListing } from './model'
import { replyFailure } from './Owner'
import { Phone } from './Phone'

export class ListSessionFiles extends Command.Service<ListSessionFiles>()('attn/ListSessionFiles', {
  args: { pairingId: Schema.String, sessionId: Schema.String },
  success: OwnerMessage,
  mode: 'switch',
}) {
  static readonly layer = this.toLayer(
    Effect.map(Phone, (phone) => ({ pairingId, sessionId }) => {
      const failed = (error: string): SessionFilesListing => ({ folder: '', files: [], more: false, error })
      return phone.request(pairingId, { cmd: 'session_files', session_id: sessionId }).pipe(
        Effect.match({
          onFailure: ({ message }) => failed(message),
          onSuccess: (reply): SessionFilesListing => {
            if (reply.event !== 'session_files_result') return failed(replyFailure(reply.event))
            if (reply.error) return failed(reply.error)
            return {
              folder: reply.folder,
              files: reply.files.map(({ path, how, at }) => ({ path, how, at: at.getTime() })),
              more: reply.more,
              error: '',
            }
          },
        }),
        Effect.map((listing) => OwnerMessage.ListedSessionFiles({ pairingId, sessionId, listing })),
      )
    }),
  )
}

export const listsSessionFiles = (home: Home | undefined): home is Home =>
  home?.status === 'online' && home.api >= homeSessionFilesApi

export const sessionFilesOf = (owner: OwnerModel, session: OpenSession): SessionFilesListing | undefined =>
  owner.sessionFiles[composerKey(session)]

/**
 * Where the list stands: `idle` and `working` say how the session was when the phone last asked. The list is read when
 * the home can answer, and again when the session has stopped working.
 */
export const FilesRead = Schema.Literals(['no', 'working', 'idle'])
export type FilesRead = typeof FilesRead.Type

export const filesReadAfter = (
  owner: OwnerModel,
  { pairingId, sessionId }: OpenSession,
  before: FilesRead,
): { readonly read: FilesRead; readonly asks: boolean } => {
  const home = owner.homes.find(({ pairing }) => pairing.id === pairingId)
  const session = home?.sessions.find(({ id }) => id === sessionId)
  if (!listsSessionFiles(home) || session === undefined) return { read: 'no', asks: false }
  const read = session.state === 'working' ? 'working' : 'idle'
  return { read, asks: before === 'no' || (before === 'working' && read === 'idle') }
}
