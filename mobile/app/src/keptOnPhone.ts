import { boardKeeps, boardModule, wordsIn } from 'attn-phone-core/boards'
import { keptWrites, type KeptWrite, type KeptWrites, type WriteOutcome } from 'attn-phone-core/keptWrites'
import type { Command, Reply } from 'attn-phone-core/link'
import { keyOf, type Fed, type Following, type ReadNow } from 'attn-phone-core/moduleCards'
import { Exit, Schema } from 'effect'
import { keptPath } from './savedFiles'

/** Something the person is to know although the screen that it is about may be gone. */
export type Notice = {
  readonly title: string
  readonly lead: string
  /** The person's own words, which they can copy. */
  readonly words?: string
}

const StoredWrite = Schema.Struct({
  kind: Schema.Literal('write'),
  pairingId: Schema.String,
  module: Schema.String,
  write: Schema.Struct({
    path: Schema.Array(Schema.String),
    value: Schema.optionalKey(Schema.Unknown),
    base: Schema.optionalKey(Schema.Unknown),
    tried: Schema.optionalKey(Schema.Array(Schema.Struct({ value: Schema.optionalKey(Schema.Unknown) }))),
    lost: Schema.optionalKey(
      Schema.Struct({
        why: Schema.Literals(['gone', 'changed', 'refused']),
        reason: Schema.optionalKey(Schema.String),
      }),
    ),
  }),
})
const StoredMessage = Schema.Struct({
  kind: Schema.Literal('message'),
  pairingId: Schema.String,
  id: Schema.String,
  words: Schema.String,
})
const Stored = Schema.fromJsonString(Schema.Union([StoredWrite, StoredMessage]))
type Stored = typeof Stored.Type

const readStored = Schema.decodeUnknownExit(Stored)

export const holdsKept = (stored: string) =>
  stored.startsWith('{"kind":"write"') || stored.startsWith('{"kind":"message"')

const keepsOf = (module: string) => (module === boardModule ? boardKeeps : null)

/** Whether this phone keeps what the person changes of a module, so that its screens also work without a connection. */
export const keepsModule = (module: string) => keepsOf(module) !== null

const counted = (count: number) => (count === 1 ? 'One thing' : `${count} things`)

const noticesOf = (lost: ReadonlyArray<KeptWrite>): ReadonlyArray<Notice> => {
  const of = (why: string) => lost.filter((write) => write.lost?.why === why)
  const [gone, changed, refused] = [of('gone'), of('changed'), of('refused')]
  const were = (some: ReadonlyArray<unknown>) => (some.length === 1 ? 'was' : 'were')
  return [
    ...(gone.length === 0
      ? []
      : [
          {
            title: 'The board or page is gone',
            lead: `${counted(gone.length)} you drew on this phone ${were(gone)} not saved, because the board or page was deleted meanwhile.`,
          },
        ]),
    ...(changed.length === 0
      ? []
      : [
          {
            title: 'Changed meanwhile',
            lead: `${counted(changed.length)} you changed on the Board ${were(changed)} also changed on the computer, and stayed as ${changed.length === 1 ? 'it is' : 'they are'} there.`,
          },
        ]),
    ...(refused.length === 0
      ? []
      : [
          {
            title: 'Not saved',
            lead: `attn on the computer did not save ${counted(refused.length).toLowerCase()} you drew: ${refused[0]!.lost?.reason ?? 'it gave no reason'}`,
          },
        ]),
  ]
}

const outcomeOf = (reply: Reply): WriteOutcome => {
  if (reply.event !== 'module_result') return { outcome: 'unknown' }
  const { outcome = 'refused', reason = reply.confirm === undefined ? undefined : 'It needs your approval' } =
    reply
  return { outcome, ...(reason === undefined ? {} : { reason }) }
}

/** What this phone keeps of its modules' screens until the home has it: the person's changes, and messages on their way. */
export const keptOnPhone = (to: {
  readonly keep: (path: string, stored: string | null) => void
  readonly stored: () => ReadonlyArray<string>
  readonly request: (pairingId: string, command: Command) => Promise<Reply>
  readonly follow: (pairingId: string, module: string, changed: (read: ReadNow | null) => void) => Following
  readonly show: (pairingId: string, fed: Fed) => void
  readonly tell: (notice: Notice) => Promise<void>
}) => {
  const keepers = new Map<string, { readonly pairingId: string; readonly kept: KeptWrites }>()

  const save = (
    pairingId: string,
    write: { readonly module: string; readonly path: ReadonlyArray<string>; readonly value?: unknown },
  ) => to.request(pairingId, { cmd: 'module_write', ...write } as Command).then(outcomeOf)

  const readAll = (): ReadonlyArray<Stored> => {
    try {
      return to
        .stored()
        .filter(holdsKept)
        .flatMap((text) => {
          const read = readStored(text)
          if (Exit.isSuccess(read)) return [read.value]
          console.error('attn could not read what it kept on this phone', read.cause)
          return []
        })
    } catch (error) {
      console.error('attn could not read what it kept on this phone', error)
      return []
    }
  }

  const open = (pairingId: string, module: string, all: ReadonlyArray<Stored>): KeptWrites | null => {
    const keeps = keepsOf(module)
    if (keeps === null) return null
    const known = keepers.get(keyOf([pairingId, module]))
    if (known !== undefined) return known.kept
    let following: Following | null = null
    const kept: KeptWrites = keptWrites({
      module,
      keeps,
      kept: all.flatMap((one) =>
        one.kind === 'write' && one.pairingId === pairingId && one.module === module ? [one.write] : [],
      ),
      keep: (path, write) =>
        to.keep(
          keptPath(pairingId, keyOf([module, ...path])),
          write === null ? null : JSON.stringify({ kind: 'write', pairingId, module, write }),
        ),
      send: (write) => save(pairingId, { module, ...write }),
      show: (fed) => to.show(pairingId, fed),
      tell: async (lost) => {
        for (const notice of noticesOf(lost)) await to.tell(notice)
      },
      watch: (wants) => {
        if (wants === null) {
          following?.close()
          following = null
          return
        }
        following ??= to.follow(pairingId, module, kept.now)
        following.want(wants)
      },
    })
    keepers.set(keyOf([pairingId, module]), { pairingId, kept })
    kept.start()
    return kept
  }

  const forgetMessage = (pairingId: string, id: string) => {
    try {
      to.keep(keptPath(pairingId, id), null)
    } catch (error) {
      console.error('attn could not forget a message that was sent', error)
    }
  }

  return {
    save,
    /** What keeps the changes to `module`, or null when the phone keeps none of it. */
    of: (pairingId: string, module: string) => open(pairingId, module, []),
    /** Sends what an earlier run of the app kept, and tells what became of a message that it was sending. */
    start: (pairings: ReadonlyArray<{ readonly id: string }>) => {
      const all = readAll().filter(({ pairingId }) => pairings.some(({ id }) => id === pairingId))
      for (const one of all) {
        if (one.kind === 'write') open(one.pairingId, one.module, all)
        else
          void to
            .tell({
              title: 'Was your message sent?',
              lead: `attn closed before it heard whether your message arrived. You wrote:\n\n${one.words}`,
              words: one.words,
            })
            .then(() => forgetMessage(one.pairingId, one.id))
      }
    },
    /** Lets go of what was kept for homes that this phone is no longer paired with. */
    only: (pairings: ReadonlyArray<{ readonly id: string }>) => {
      for (const [key, { pairingId, kept }] of keepers) {
        if (pairings.some(({ id }) => id === pairingId)) continue
        kept.close()
        keepers.delete(key)
      }
    },
    message: (pairingId: string, id: string, text: string) => {
      const words = wordsIn(text)
      if (words === '') return
      try {
        to.keep(keptPath(pairingId, id), JSON.stringify({ kind: 'message', pairingId, id, words }))
      } catch (error) {
        console.error('attn could not keep a message while it sends it', error)
      }
    },
    /** A message ended. The person hears of one that was not sent here when its screen is gone. */
    ended: async (
      pairingId: string,
      id: string,
      text: string,
      { outcome, reason }: WriteOutcome,
      isShown: boolean,
    ) => {
      if (outcome !== 'ok' && !isShown) {
        const words = wordsIn(text)
        await to.tell({
          title: outcome === 'refused' ? 'Your message was not sent' : 'Was your message sent?',
          lead: `${reason ?? 'The home did not say why.'}${words === '' ? '' : `\n\nYou wrote:\n\n${words}`}`,
          ...(words === '' ? {} : { words }),
        })
      }
      forgetMessage(pairingId, id)
    },
  }
}
