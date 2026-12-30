import * as Command from '@effect/ui/Command'
import {
  DraftCopy,
  Words,
  extractChatFiles,
  heard,
  homeHas,
  includes,
  met,
  noWords,
  nothingKept,
  sameWords,
  saysNothing,
  together,
  withoutPicture,
  wordsWithFiles,
  type ChatPicture,
  type ChatPictureUpload,
} from 'attn-phone-core/chat/draft'
import { writtenFor } from 'attn-phone-core/chat/look'
import type { Home } from 'attn-phone-core/queue'
import { Effect, Schema } from 'effect'
import {
  OwnerMessage,
  type ChatDraft,
  type DraftSaveAnswer,
  type HomeChatDraft,
  type OpenSession,
  type OwnerModel,
} from './model'
import { Phone } from './Phone'

type Drafts = OwnerModel['chatDrafts']

const Sessioned = { pairingId: Schema.String, sessionId: Schema.String }

export class KeepChatDraft extends Command.Service<KeepChatDraft>()('attn/KeepChatDraft', {
  args: { ...Sessioned, copy: Schema.NullOr(DraftCopy) },
  mode: 'queue',
  group: ['pairingId', 'sessionId'],
}) {
  static readonly layer = this.toLayer(
    Effect.map(
      Phone,
      (phone) =>
        ({ copy, ...open }) =>
          phone.keepDraft(open, copy),
    ),
  )
}

export class RestChatDraft extends Command.Service<RestChatDraft>()('attn/RestChatDraft', {
  args: Sessioned,
  success: OwnerMessage,
  mode: 'switch',
  group: ['pairingId', 'sessionId'],
}) {
  // The pause of the desktop's drafts, PAUSE in draft_sync.rs, measured there.
  static readonly layer = this.toLayer(
    Effect.succeed((open) => Effect.as(Effect.sleep('400 millis'), OwnerMessage.RestedChatDraft(open))),
  )
}

export class SaveChatDraft extends Command.Service<SaveChatDraft>()('attn/SaveChatDraft', {
  args: { ...Sessioned, generation: Schema.Finite, words: Words },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, sessionId, generation, words }) => {
        const answered = (outcome: DraftSaveAnswer['outcome'], held = generation) =>
          OwnerMessage.AnsweredChatDraftSave({ pairingId, sessionId, generation, outcome, held })
        const command = {
          cmd: 'chat_draft_save',
          session_id: sessionId,
          generation,
          text: words.text,
          pictures: words.pictures.map(({ id }) => id),
        }
        return phone.request(pairingId, command).pipe(
          Effect.match({
            onSuccess: (reply) => {
              if (reply.event !== 'chat_draft_save_result') return answered('refused')
              if (reply.stale) return answered('stale', reply.generation)
              if (reply.closed) return answered('closed')
              return answered(reply.error === undefined ? 'saved' : 'refused')
            },
            onFailure: () => answered('lost'),
          }),
        )
      }
    }),
  )
}

type DraftCommand =
  | ReturnType<typeof KeepChatDraft.make>
  | ReturnType<typeof RestChatDraft.make>
  | ReturnType<typeof SaveChatDraft.make>

export const composerKey = (open: OpenSession) => `${open.pairingId}/${open.sessionId}`

export const emptyChatDraft: ChatDraft = {
  ...noWords,
  pendingPictures: [],
  pictureOrder: [],
  editPictureOrder: [],
  files: [],
  phoneUploads: {},
  refused: null,
  returned: 0,
  sending: null,
  look: null,
  departed: null,
  stops: [],
  departures: [],
  putAhead: null,
  kept: nothingKept,
}

export const splitPendingPictures = (
  draft: Pick<ChatDraft, 'pendingPictures' | 'editPictureOrder'>,
): {
  readonly editPending: ReadonlyArray<ChatPictureUpload>
  readonly mainPending: ReadonlyArray<ChatPictureUpload>
} => {
  if (draft.editPictureOrder.length === 0) {
    return { editPending: [], mainPending: draft.pendingPictures }
  }
  const editIds = new Set(draft.editPictureOrder)
  return {
    editPending: draft.pendingPictures.filter((picture) => editIds.has(picture.id)),
    mainPending: draft.pendingPictures.filter((picture) => !editIds.has(picture.id)),
  }
}

export const activePendingPictures = (
  draft: Pick<ChatDraft, 'look' | 'pendingPictures' | 'editPictureOrder'>,
): ReadonlyArray<ChatPictureUpload> => {
  const { editPending, mainPending } = splitPendingPictures(draft)
  return draft.look?.edits ? editPending : mainPending
}

export const activePictureOrder = (
  draft: Pick<ChatDraft, 'look' | 'pictureOrder' | 'editPictureOrder'>,
): ReadonlyArray<string> => (draft.look?.edits ? draft.editPictureOrder : draft.pictureOrder)

export type DraftPictureSlot =
  | { readonly kind: 'ready'; readonly picture: ChatPicture }
  | { readonly kind: 'pending'; readonly pending: ChatPictureUpload }

const slotId = (slot: DraftPictureSlot): string => (slot.kind === 'ready' ? slot.picture.id : slot.pending.id)

const slotAsPicture = (slot: DraftPictureSlot): ChatPicture =>
  slot.kind === 'ready'
    ? slot.picture
    : { id: slot.pending.id, width: slot.pending.width ?? 1, height: slot.pending.height ?? 1 }

export const orderedPictures = (
  ready: ReadonlyArray<ChatPicture>,
  pending: ReadonlyArray<ChatPictureUpload>,
  order: ReadonlyArray<string>,
): ReadonlyArray<DraftPictureSlot> => {
  const readyById = new Map(ready.map((picture) => [picture.id, picture]))
  const pendingById = new Map(pending.map((item) => [item.id, item]))
  const seen = new Set<string>()
  const slots: Array<DraftPictureSlot> = []
  for (const id of order) {
    if (seen.has(id)) continue
    const picture = readyById.get(id)
    if (picture !== undefined) {
      seen.add(id)
      slots.push({ kind: 'ready', picture })
      continue
    }
    const item = pendingById.get(id)
    if (item !== undefined) {
      seen.add(id)
      slots.push({ kind: 'pending', pending: item })
    }
  }
  for (const picture of ready) {
    if (!seen.has(picture.id)) {
      seen.add(picture.id)
      slots.push({ kind: 'ready', picture })
    }
  }
  for (const item of pending) {
    if (!seen.has(item.id)) {
      seen.add(item.id)
      slots.push({ kind: 'pending', pending: item })
    }
  }
  return slots
}

export const readyPicturesInOrder = (
  ready: ReadonlyArray<ChatPicture>,
  pending: ReadonlyArray<ChatPictureUpload>,
  order: ReadonlyArray<string>,
): ReadonlyArray<ChatPicture> =>
  orderedPictures(ready, pending, order).flatMap((slot) => (slot.kind === 'ready' ? [slot.picture] : []))

export const pictureOrderFor = (
  ready: ReadonlyArray<ChatPicture>,
  pending: ReadonlyArray<ChatPictureUpload>,
  order: ReadonlyArray<string>,
): ReadonlyArray<string> => (pending.length === 0 ? [] : orderedPictures(ready, pending, order).map(slotId))

export const withoutDraftPicture = (
  words: Words,
  pending: ReadonlyArray<ChatPictureUpload>,
  order: ReadonlyArray<string>,
  id: string,
): {
  readonly words: Words
  readonly pendingPictures: ReadonlyArray<ChatPictureUpload>
  readonly pictureOrder: ReadonlyArray<string>
} => {
  const slots = orderedPictures(words.pictures, pending, order)
  const updated = withoutPicture({ text: words.text, pictures: slots.map(slotAsPicture) }, id)
  const nextReady = words.pictures.filter((picture) => picture.id !== id)
  const nextPending = pending.filter((picture) => picture.id !== id)
  const nextOrder = pictureOrderFor(
    nextReady,
    nextPending,
    order.filter((entry) => entry !== id),
  )
  return {
    words: { text: updated.text, pictures: readyPicturesInOrder(nextReady, nextPending, nextOrder) },
    pendingPictures: nextPending,
    pictureOrder: nextOrder,
  }
}

const orderAfterTheirs = (
  prevOrder: ReadonlyArray<string>,
  theirsPictures: ReadonlyArray<ChatPicture>,
  pendingPictures: ReadonlyArray<ChatPictureUpload>,
): ReadonlyArray<string> => {
  if (pendingPictures.length === 0) return []
  const theirsIds = new Set(theirsPictures.map(({ id }) => id))
  const pendingIds = new Set(pendingPictures.map(({ id }) => id))
  const filtered = prevOrder.filter((id) => theirsIds.has(id) || pendingIds.has(id))
  const beforeReady = new Map<string, Array<string>>()
  const trailing: Array<string> = []
  const seenPending = new Set<string>()
  for (let i = 0; i < filtered.length; i++) {
    const id = filtered[i]!
    if (!pendingIds.has(id) || seenPending.has(id)) continue
    seenPending.add(id)
    const nextReady = filtered.slice(i + 1).find((later) => theirsIds.has(later))
    if (nextReady === undefined) trailing.push(id)
    else {
      const bucket = beforeReady.get(nextReady) ?? []
      bucket.push(id)
      beforeReady.set(nextReady, bucket)
    }
  }
  for (const item of pendingPictures) {
    if (!seenPending.has(item.id)) trailing.push(item.id)
  }
  const result: Array<string> = []
  for (const picture of theirsPictures) {
    const ahead = beforeReady.get(picture.id)
    if (ahead !== undefined) result.push(...ahead)
    result.push(picture.id)
  }
  result.push(...trailing)
  return result
}

const projectedWords = (
  words: Words,
  pending: ReadonlyArray<ChatPictureUpload>,
  order: ReadonlyArray<string>,
): Words => {
  if (pending.length === 0) return words
  const slots = orderedPictures(words.pictures, pending, order)
  let projected: Words = { text: words.text, pictures: slots.map(slotAsPicture) }
  for (const item of pending) {
    projected = withoutPicture(projected, item.id)
  }
  return { text: projected.text, pictures: readyPicturesInOrder(words.pictures, pending, order) }
}

const wordsOf = ({ text, pictures }: Words): Words => ({ text, pictures })

export const composedWords = ({
  text,
  pictures,
  files,
}: Pick<ChatDraft, 'text' | 'pictures' | 'files'>): Words => wordsWithFiles({ text, pictures }, files)

const syncedWords = (
  draft: Pick<
    ChatDraft,
    'text' | 'pictures' | 'pendingPictures' | 'pictureOrder' | 'editPictureOrder' | 'files'
  >,
): Words => {
  const { mainPending } = splitPendingPictures(draft)
  const projected = projectedWords(
    { text: draft.text, pictures: draft.pictures },
    mainPending,
    draft.pictureOrder,
  )
  return wordsWithFiles(projected, draft.files)
}

const persistedWords = (draft: ChatDraft): Words => {
  const base = syncedWords(draft)
  if (!draft.look?.edits?.changed) return base
  const { editPending } = splitPendingPictures(draft)
  const edited = projectedWords(writtenFor(draft.look), editPending, draft.editPictureOrder)
  return together([base, edited])
}

const splitFiles = (
  draft: Pick<ChatDraft, 'files'>,
  words: Words,
): Pick<ChatDraft, 'text' | 'pictures' | 'files'> => {
  const extracted = extractChatFiles(words.text)
  const readyMeta = new Map(
    draft.files
      .filter((file) => file.status === 'ready' && file.path !== null)
      .map((file) => [file.path!, file]),
  )
  const ready = extracted.attached.map((file) => {
    const prev = file.path === null ? undefined : readyMeta.get(file.path)
    return prev ? { ...file, size: prev.size, mediaType: prev.mediaType } : file
  })
  const active = draft.files.filter((file) => file.status !== 'ready')
  return { text: extracted.text, pictures: words.pictures, files: [...ready, ...active] }
}

const ahead = (words: string, text: string): string => (text.trim() === '' ? words : `${words}\n\n${text}`)

export const withMessagesAhead = (draft: ChatDraft, back: ReadonlyArray<Words>): ChatDraft => {
  const backWords = together(back)
  const backExtracted = extractChatFiles(backWords.text)
  const { mainPending } = splitPendingPictures(draft)
  const draftSlots = orderedPictures(draft.pictures, mainPending, draft.pictureOrder)
  const mergedAll = together([
    { text: backExtracted.text, pictures: backWords.pictures },
    { text: draft.text, pictures: draftSlots.map(slotAsPicture) },
  ])
  const mainPendingIds = new Set(mainPending.map(({ id }) => id))
  const readyPictures = mergedAll.pictures.filter(({ id }) => !mainPendingIds.has(id))
  const pictureOrder = mainPending.length === 0 ? [] : mergedAll.pictures.map(({ id }) => id)
  const all = wordsWithFiles({ text: mergedAll.text, pictures: readyPictures }, [
    ...backExtracted.attached,
    ...draft.files,
  ])
  const split = splitFiles(draft, all)
  const words = backExtracted.text
  if (words === '')
    return {
      ...draft,
      ...split,
      pictureOrder,
      text: draft.pictures.length > 0 || mainPending.length > 0 ? split.text : draft.text,
    }
  const { putAhead } = draft
  return {
    ...draft,
    ...split,
    pictureOrder,
    putAhead:
      putAhead === null
        ? { words, of: draft.text }
        : { words: ahead(words, putAhead.words), of: putAhead.of },
  }
}

export const mergeEditsIntoMain = (draft: ChatDraft): ChatDraft => {
  const edits = draft.look?.edits ?? null
  const { editPending, mainPending } = splitPendingPictures(draft)
  if (edits === null || (!edits.changed && editPending.length === 0)) {
    return draft.editPictureOrder.length === 0 ? draft : { ...draft, editPictureOrder: [] }
  }
  const editExtracted = extractChatFiles(edits.words.text)
  const editSlots = orderedPictures(edits.words.pictures, editPending, draft.editPictureOrder)
  const mainSlots = orderedPictures(draft.pictures, mainPending, draft.pictureOrder)
  const mergedAll = together([
    { text: editExtracted.text, pictures: editSlots.map(slotAsPicture) },
    { text: draft.text, pictures: mainSlots.map(slotAsPicture) },
  ])
  const allPendingIds = new Set(draft.pendingPictures.map(({ id }) => id))
  const readyPictures = mergedAll.pictures.filter(({ id }) => !allPendingIds.has(id))
  const pictureOrder = draft.pendingPictures.length === 0 ? [] : mergedAll.pictures.map(({ id }) => id)
  const all = wordsWithFiles({ text: mergedAll.text, pictures: readyPictures }, [
    ...editExtracted.attached,
    ...draft.files,
  ])
  const split = splitFiles(draft, all)
  const words = editExtracted.text
  if (words === '') {
    return {
      ...draft,
      ...split,
      pictureOrder,
      editPictureOrder: [],
      text: draft.pictures.length > 0 || mainPending.length > 0 ? split.text : draft.text,
    }
  }
  const { putAhead } = draft
  return {
    ...draft,
    ...split,
    pictureOrder,
    editPictureOrder: [],
    putAhead:
      putAhead === null
        ? { words, of: draft.text }
        : { words: ahead(words, putAhead.words), of: putAhead.of },
  }
}

const editSize = (from: string, to: string): number => {
  const shorter = Math.min(from.length, to.length)
  let start = 0
  while (start < shorter && from[start] === to[start]) start++
  let end = 0
  while (end < shorter - start && from.at(-1 - end) === to.at(-1 - end)) end++
  return from.length + to.length - 2 * (start + end)
}

export const typedInto = (draft: ChatDraft, value: string): ChatDraft => {
  const { text, putAhead } = draft
  if (value === text) return draft
  const missedWords = putAhead !== null && editSize(putAhead.of, value) < editSize(text, value)
  return missedWords
    ? { ...draft, text: ahead(putAhead.words, value), putAhead: { ...putAhead, of: value } }
    : { ...draft, text: value, returned: 0, putAhead: null }
}

/** What is in the field for the next send: the words of a new version, or else the draft. */
export const fieldWords = (draft: ChatDraft): Words => wordsOf(draft.look?.edits?.words ?? draft)

const copyOf = (open: OpenSession, draft: ChatDraft): DraftCopy | null => {
  const words = persistedWords(draft)
  return draft.sending === null && homeHas(draft.kept, words)
    ? null
    : {
        ...open,
        words,
        sending: draft.sending && wordsOf(draft.sending),
        kept: { ...draft.kept, saving: null },
      }
}

const storageFollows = (open: OpenSession, before: ChatDraft, after: ChatDraft) => {
  const untouched =
    sameWords(persistedWords(before), persistedWords(after)) &&
    before.sending === after.sending &&
    before.kept === after.kept
  const copy = untouched ? null : copyOf(open, after)
  return untouched || (copy === null && copyOf(open, before) === null)
    ? []
    : [KeepChatDraft.make({ ...open, copy })]
}

const homeReached = (homes: ReadonlyArray<Home>, pairingId: string) =>
  homes.some((home) => home.pairing.id === pairingId && home.status === 'online' && home.draftsRead)

/** When words that the home does not have go to it: after a pause once edited, or as asked. Emptied ones go at once. */
type Going = 'edited' | 'rested' | 'now'

type Changed = { readonly chatDrafts: Drafts; readonly commands: ReadonlyArray<DraftCommand> }

/** Changes a chat's draft, puts it on this phone's storage, and sends it on to its home. */
export const changedDraft = (
  { homes, chatDrafts }: Pick<OwnerModel, 'homes' | 'chatDrafts'>,
  open: OpenSession,
  change: (draft: ChatDraft) => ChatDraft,
  going: Going = 'edited',
): Changed => {
  const key = composerKey(open)
  const before = chatDrafts[key] ?? emptyChatDraft
  const changed = change(before)
  const words = syncedWords(changed)
  const beforeWords = syncedWords(before)
  const { kept } = changed
  const unsaved = homeReached(homes, open.pairingId) && kept.saving === null && !homeHas(kept, words)
  const moves = unsaved && (going !== 'edited' || !sameWords(beforeWords, words))
  const saves = moves && (going === 'now' || saysNothing(words))
  const generation = kept.generation + 1
  const after = saves ? { ...changed, kept: { ...kept, sent: words, saving: generation } } : changed
  const {
    refused,
    sending,
    stops,
    look,
    departed,
    departures,
    pendingPictures,
    pictureOrder,
    editPictureOrder,
    files,
    phoneUploads,
  } = after
  const blank =
    saysNothing(words) &&
    pendingPictures.length === 0 &&
    pictureOrder.length === 0 &&
    editPictureOrder.length === 0 &&
    files.length === 0 &&
    Object.keys(phoneUploads).length === 0 &&
    refused === null &&
    sending === null &&
    stops.length === 0 &&
    look === null &&
    departed === null &&
    departures.length === 0 &&
    after.kept.generation === 0 &&
    homeHas(after.kept, words)
  const { [key]: _, ...others } = chatDrafts
  return {
    chatDrafts: blank ? others : { ...others, [key]: after },
    commands: [
      ...storageFollows(open, before, after),
      ...(saves ? [SaveChatDraft.make({ ...open, generation, words })] : []),
      ...(moves && !saves ? [RestChatDraft.make(open)] : []),
    ],
  }
}

const changedDrafts = (
  model: Pick<OwnerModel, 'homes' | 'chatDrafts'>,
  opens: ReadonlyArray<OpenSession>,
  change: (draft: ChatDraft, open: OpenSession) => ChatDraft,
  going?: Going,
): Changed =>
  opens.reduce<Changed>(
    ({ chatDrafts, commands }, open) => {
      const next = changedDraft({ ...model, chatDrafts }, open, (draft) => change(draft, open), going)
      return { chatDrafts: next.chatDrafts, commands: [...commands, ...next.commands] }
    },
    { chatDrafts: model.chatDrafts, commands: [] },
  )

const keptPhoneUploads = (draft: ChatDraft): ChatDraft['phoneUploads'] => {
  const keptIds = new Set([
    ...draft.pictures.map(({ id }) => id),
    ...draft.pendingPictures.map(({ id }) => id),
    ...draft.files.map(({ id }) => id),
    ...(draft.look?.edits?.words.pictures.map(({ id }) => id) ?? []),
    ...(draft.sending?.pictures.map(({ id }) => id) ?? []),
  ])
  return Object.fromEntries(Object.entries(draft.phoneUploads).filter(([id]) => keptIds.has(id)))
}

const takes = (draft: ChatDraft, { take, kept }: ReturnType<typeof met>, theirs: Words): ChatDraft => {
  const mine = syncedWords(draft)
  if (take === 'mine' || sameWords(mine, theirs)) return { ...draft, kept }
  if (take === 'theirs' || includes(theirs, mine)) {
    const split = splitFiles(draft, theirs)
    const { mainPending } = splitPendingPictures(draft)
    const pictureOrder = orderAfterTheirs(draft.pictureOrder, split.pictures, mainPending)
    const text =
      mainPending.length === 0 || split.text.trim() === ''
        ? split.text
        : together([
            {
              text: '',
              pictures: orderedPictures(split.pictures, mainPending, pictureOrder).map(slotAsPicture),
            },
            { text: split.text, pictures: split.pictures },
          ]).text
    const next: ChatDraft = {
      ...draft,
      ...split,
      text,
      pictureOrder,
      returned: 0,
      putAhead: null,
      kept,
    }
    return { ...next, phoneUploads: keptPhoneUploads(next) }
  }
  return { ...(includes(mine, theirs) ? draft : withMessagesAhead(draft, [theirs])), kept }
}

const chatsOf = (drafts: Drafts, pairingId: string): ReadonlyArray<OpenSession> => {
  const prefix = composerKey({ pairingId, sessionId: '' })
  return Object.keys(drafts)
    .filter((key) => key.startsWith(prefix))
    .map((key) => ({ pairingId, sessionId: key.slice(prefix.length) }))
}

/** Meets every draft of a home that has just connected. */
export const metDrafts = (
  model: Pick<OwnerModel, 'homes' | 'chatDrafts'>,
  pairingId: string,
  drafts: ReadonlyArray<HomeChatDraft>,
): Changed => {
  const theirs = new Map(drafts.map((draft) => [draft.sessionId, draft]))
  const mine = chatsOf(model.chatDrafts, pairingId).filter(({ sessionId }) => !theirs.has(sessionId))
  const opens = [...mine, ...drafts.map(({ sessionId }) => ({ pairingId, sessionId }))]
  return changedDrafts(
    model,
    opens,
    (draft, { sessionId }) => {
      const { generation, words } = theirs.get(sessionId) ?? { generation: 0, words: noWords }
      return takes(draft, met(draft.kept, syncedWords(draft), generation, words), words)
    },
    'rested',
  )
}

export const heardDraft = (
  model: Pick<OwnerModel, 'homes' | 'chatDrafts'>,
  pairingId: string,
  { sessionId, generation, words }: HomeChatDraft,
): Changed =>
  changedDraft(model, { pairingId, sessionId }, (draft) =>
    takes(draft, heard(draft.kept, syncedWords(draft), generation, words), words),
  )

export const answeredSave = (
  model: Pick<OwnerModel, 'homes' | 'chatDrafts'>,
  open: OpenSession,
  { generation, outcome, held }: DraftSaveAnswer,
): Changed => {
  const { kept } = model.chatDrafts[composerKey(open)] ?? emptyChatDraft
  if (kept.saving !== generation) return { chatDrafts: model.chatDrafts, commands: [] }
  const settled = { ...kept, saving: null }
  switch (outcome) {
    case 'saved': {
      const confirmed = kept.sent ?? noWords
      const saved = { generation, confirmed, sent: null, saving: null }
      return changedDraft(model, open, (draft) => ({ ...draft, kept: saved }), 'rested')
    }
    case 'stale':
      return changedDraft(
        model,
        open,
        (draft) => ({ ...draft, kept: { ...settled, generation: held } }),
        'now',
      )
    case 'closed':
      return changedDraft(model, open, () => emptyChatDraft)
    case 'refused':
      return changedDraft(model, open, (draft) => ({ ...draft, kept: { ...settled, sent: null } }))
    case 'lost':
      return changedDraft(model, open, (draft) => ({ ...draft, kept: settled }))
  }
}

/** The drafts that an earlier run of the app left on this phone. A message not sent then is back in its draft. */
export const restoredDrafts = (copies: ReadonlyArray<DraftCopy>): Drafts =>
  Object.fromEntries(
    copies.map(({ words, sending, kept, ...open }) => {
      const draft: ChatDraft = { ...emptyChatDraft, ...splitFiles(emptyChatDraft, words), kept }
      const restored =
        sending === null ? draft : { ...withMessagesAhead(draft, [sending]), returned: 1, putAhead: null }
      return [composerKey(open), restored]
    }),
  )
