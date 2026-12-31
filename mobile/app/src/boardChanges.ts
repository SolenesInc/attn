import * as Command from '@effect/ui/Command'
import { boardData, boardModule, boardsIn, pathsOf } from 'attn-phone-core/boards'
import { Effect, Option, Schema, Stream } from 'effect'
import { Board, OwnerMessage } from './model'
import { Phone } from './Phone'

const retryEvery = '2 seconds'
const retries = 60

/** Why the home did not make a change, or no words, and whether it may have made it after all. */
type Written = { readonly why: string; readonly unsure: boolean }

/**
 * Writes one place of the Board's data, or removes it with no value, and says why it did not. It tries again while the
 * home gives no answer, which is safe because the same write twice changes nothing more.
 */
const write = (
  phone: typeof Phone.Service,
  pairingId: string,
  path: ReadonlyArray<string>,
  value?: string,
  left = retries,
): Effect.Effect<Written> =>
  phone
    .request(pairingId, {
      cmd: 'module_write',
      module: boardModule,
      path,
      ...(value === undefined ? {} : { value }),
    })
    .pipe(
      Effect.match({
        onFailure: ({ message }) => ({ why: message, unsure: true }),
        onSuccess: (reply) => {
          if (reply.event !== 'module_result')
            return { why: 'attn on the computer is too old.', unsure: false }
          const { outcome, reason = 'attn did not say why.' } = reply
          return outcome === 'ok'
            ? { why: '', unsure: false }
            : { why: reason, unsure: outcome !== 'refused' }
        },
      }),
      Effect.flatMap(({ why, unsure }) =>
        unsure && left > 0
          ? Effect.andThen(
              Effect.sleep(retryEvery),
              Effect.suspend(() => write(phone, pairingId, path, value, left - 1)),
            )
          : Effect.succeed({ why, unsure }),
      ),
    )

export class RenameBoard extends Command.Service<RenameBoard>()('attn/RenameBoard', {
  args: { pairingId: Schema.String, board: Schema.String, name: Schema.String },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.map(
      Phone,
      (phone) =>
        ({ pairingId, board, name }) =>
          write(phone, pairingId, ['boards', board, 'name'], name, 0).pipe(
            Effect.map(({ why, unsure }) => {
              const error =
                why === '' ? '' : `${unsure ? 'The board may not be renamed' : 'Not renamed'}: ${why}`
              return OwnerMessage.EndedBoardChange({ pairingId, error })
            }),
          ),
    ),
  )
}

/** The board as its home has it now, with the pages that it got since `known`. */
const latest = (phone: typeof Phone.Service, pairingId: string, known: Board) =>
  phone.readModuleData(pairingId, boardModule, boardData, 'now').pipe(
    Stream.runHead,
    Effect.timeoutOption('1 minute'),
    Effect.map((read) => {
      const data = Option.getOrNull(Option.flatten(read))
      if (data === null) return known
      const [now] = boardsIn({ ...data, boards: { [known.id]: {} } })
      return { ...known, pages: [...new Set([...known.pages, ...now!.pages])], isLast: now!.isLast }
    }),
  )

/** Deletes a board with all its pages, once the person has agreed. */
export class DeleteBoard extends Command.Service<DeleteBoard>()('attn/DeleteBoard', {
  args: { pairingId: Schema.String, board: Board },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.map(
      Phone,
      (phone) =>
        ({ pairingId, board }) =>
          Effect.gen(function* () {
            const ended = (error: string) => OwnerMessage.EndedBoardChange({ pairingId, error })
            const count = board.pages.length
            const all =
              count === 1 ? 'its page and everything on it' : `its ${count} pages and everything on them`
            const agreed = yield* phone.confirm({
              title: `Delete “${board.name}”?`,
              lead: `Deletes ${all}. This cannot be undone.`,
              yes: 'Delete board',
            })
            if (!agreed) return ended('')
            const { why, unsure } = yield* write(phone, pairingId, ['boards', board.id])
            if (why !== '')
              return ended(`“${board.name}” ${unsure ? 'may not be' : 'was not'} deleted: ${why}`)
            const [, ...rest] = pathsOf(yield* latest(phone, pairingId, board))
            const left = yield* Effect.forEach(rest, (path) => write(phone, pairingId, path))
            const stayed = left.find(({ why }) => why !== '')
            return ended(
              stayed === undefined
                ? ''
                : `“${board.name}” is deleted, but some of its data ${stayed.unsure ? 'may have ' : ''}stayed: ${stayed.why}`,
            )
          }),
    ),
  )
}
