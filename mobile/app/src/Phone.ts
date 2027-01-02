import * as Native from '@effect/ui-native/Native'
import { Alert } from '@effect/ui-native/kit'
import {
  UploadAborted,
  UploadRefused,
  bringChatFile,
  discardAttachment,
  uploadAttachment,
  type AttachmentOwner,
  type UploadedAttachment,
} from 'attn-phone-core/uploads'
import { FileRefused, fetchFile, type FileLink } from 'attn-phone-core/files'
import { ImageRefused, fetchImageData, type ImageSource } from 'attn-phone-core/images'
import { fromBase64, fromBase64Url, toBase64, toBase64Url } from 'attn-phone-core/bytes'
import { newChat, type Chat, type ChatView } from 'attn-phone-core/chat/chat'
import { DraftCopy } from 'attn-phone-core/chat/draft'
import {
  inlineReplyCommand,
  sendInlineReply,
  type InlineReplyAction,
  type InlineReplyOutcome,
} from 'attn-phone-core/inlineReply'
import {
  pairWithHome,
  runLink,
  type ArtifactChange,
  type Link,
  type LinkEvent,
  type SurfaceChange,
  type OpenTerminal,
  type PushKey,
  type Reply,
  type TerminalRequest,
  type TerminalSink,
} from 'attn-phone-core/link'
import {
  Pairing,
  linkTarget,
  pairingFromCode,
  pairingId as pairingIdOf,
  readPairingCode,
  type LinkTarget,
} from 'attn-phone-core/pairing'
import { phoneKeysFromSecrets, randomPhoneKeySecrets, type PhoneKeys } from 'attn-phone-core/phoneKeys'
import { Clock, Context, Data, Effect, Layer, Queue, Schema, Stream } from 'effect'
import * as TurboModuleRegistry from 'react-native/Libraries/TurboModule/TurboModuleRegistry'
import type { RecentUse } from 'attn-phone-core/share'
import type {
  CardOf,
  CardShown,
  DataFrom,
  Following as ModuleFollowing,
  ModuleData,
} from 'attn-phone-core/moduleCards'
import type { WriteOutcome } from 'attn-phone-core/keptWrites'
import { holdsKept, keepsModule, keptOnPhone, type Notice } from './keptOnPhone'
import { isRemembered, rememberedModules } from './rememberedModules'
import { KeptComment, KeptReview, type AfterSettling, type DiscardOutcome } from './model'
import * as native from './native'
import { tileCards, type CardAction, type CardAnswer } from './tileCards'
import {
  commentPath,
  draftPath,
  fileKeptMs,
  folderOf,
  reviewPath,
  isPngBytes,
  logosFolder,
  readCachedLogo,
  saveLogoPng,
  saving,
  validLogoHash,
  type OpenedFile,
  type SavedFile,
  type Saving,
} from './savedFiles'
import {
  pushTokenBody,
  signPushToken,
  type PushHome,
  type PushTap,
  type PushToken,
} from 'attn-phone-core/push'

export const notificationsOff = (os: string) =>
  `Notifications are off for attn, so waiting agents cannot reach you. Turn them on in ${
    os === 'ios' ? 'Settings → Notifications → attn' : 'Settings → Apps → attn → Notifications'
  }.`

/** One file on its way here, for every stream that shows it. */
type Transfer = {
  /** Tells how much has arrived, now and as more comes, until the caller stops watching. */
  readonly watch: (tell: (news: FileNews) => void) => () => void
  readonly saved: Promise<SavedFile>
}

export class PhoneError extends Data.TaggedError('PhoneError')<{ readonly message: string }> {}

const phoneError = (error: unknown) =>
  new PhoneError({ message: error instanceof Error ? error.message : String(error) })

export class ImageRefusedError extends Data.TaggedError('ImageRefusedError')<{ readonly message: string }> {}

class FileRefusedError extends Data.TaggedError('FileRefusedError')<{ readonly message: string }> {}

class UploadRefusedError extends Data.TaggedError('UploadRefusedError')<{ readonly message: string }> {}

class UploadAbortedError extends Data.TaggedError('UploadAbortedError')<{}> {}

export type AttachmentSource = 'photos' | 'camera' | 'files' | 'paste'

export type UploadSpec = {
  readonly owner: AttachmentOwner
  readonly attachmentId: string
  readonly name: string
  readonly size: number
  readonly isImage: boolean
  readonly localPath: string
}

export type UploadNews =
  | { readonly _tag: 'Progress'; readonly sent: number; readonly total: number }
  | { readonly _tag: 'Uploaded'; readonly result: UploadedAttachment }
  | { readonly _tag: 'Failed'; readonly message: string; readonly refused: boolean }

export type BringNews =
  | { readonly _tag: 'Brought'; readonly path: string }
  | { readonly _tag: 'Failed'; readonly message: string; readonly refused: boolean }

export type FileNews =
  | { readonly _tag: 'Receiving'; readonly file: OpenedFile; readonly received: number }
  | { readonly _tag: 'Saved'; readonly file: SavedFile }
  | { readonly _tag: 'Failed'; readonly message: string; readonly refused: boolean }

export type HomeCommand = { readonly cmd: string; readonly [field: string]: unknown }

export type Confirm = { readonly title: string; readonly lead: string; readonly yes: string }

export type PushEvent =
  | { readonly _tag: 'Token'; readonly token: PushToken }
  | { readonly _tag: 'Refused'; readonly message: string }

const tokenFor = (target: native.PushTarget, token: string): PushToken =>
  target.platform === 'fcm'
    ? { platform: 'fcm', token }
    : { platform: 'apns', environment: target.environment, token: token.toLowerCase() }

const tapOf = (tap: native.NativeTap): PushTap => ({
  homeId: tap.home_id,
  profileId: tap.profile_id,
  sessionId: tap.session_id,
  askId: tap.ask_id,
  call: tap.call,
})

type Attachment = {
  readonly pairingId: string
  readonly terminalId: string
  request: TerminalRequest
  readonly sink: TerminalSink
  open: OpenTerminal | null
}

type Watch = {
  readonly pairingId: string
  readonly on: (link: Link) => () => void
  stop: (() => void) | null
}

export type OpenChat = Omit<Chat, 'end' | 'view'>

type Following = {
  readonly pairingId: string
  readonly chat: Chat
  close: (() => void) | null
}

export type DraftOf = Pick<DraftCopy, 'pairingId' | 'sessionId'>

const StoredDraft = Schema.fromJsonString(DraftCopy)
const StoredComment = Schema.fromJsonString(KeptComment)
const holdsComment = (stored: string) => stored.startsWith('{"kind":"comment"')

const keepStored = (path: string, kept: object | null, what: string): Effect.Effect<boolean> =>
  Effect.try(() => native.files().keepDraft(path, kept === null ? null : JSON.stringify(kept))).pipe(
    Effect.as(true),
    Effect.catch((error) =>
      Effect.as(Effect.logError(`attn could not keep a ${what} on this phone`, error), false),
    ),
  )

const keptOf = <A, E>(
  holds: (stored: string) => boolean,
  read: (stored: string) => Effect.Effect<A, E>,
  what: string,
): Effect.Effect<ReadonlyArray<A>> =>
  Effect.try(() => native.files().drafts().filter(holds)).pipe(
    Effect.flatMap(
      Effect.forEach((stored) =>
        read(stored).pipe(
          Effect.map((kept) => [kept]),
          Effect.catch((error) =>
            Effect.as(Effect.logError(`attn could not read a ${what} on this phone`, error), []),
          ),
        ),
      ),
    ),
    Effect.map((all) => all.flat()),
    Effect.catch((error) =>
      Effect.as(Effect.logError(`attn could not read every ${what} on this phone`, error), []),
    ),
  )

const StoredReview = Schema.fromJsonString(KeptReview)
const holdsReview = (stored: string) => stored.startsWith('{"kind":"review"')

const StoredPairings = Schema.fromJsonString(Schema.Array(Pairing))
const pairingsKey = 'pairings'
const keysKey = 'device-keys'
// Read by the notification services without the app: { [key id]: { key, pairing } }, both base64url.
const pushKeysKey = 'push-keys'
const sharePairingsKey = 'share-pairings'
const shareRecentKey = 'share-recent'
const afterSettlingKey = 'after-settling'
type StoredPushKeys = Record<string, { readonly key: string; readonly pairing: string }>

export const inlineReplyTaskKey = 'AttnInlineReply'

let pushKeysWritten = Promise.resolve()

const updateStoredPushKeys = (
  keychain: native.AttnKeychain,
  update: (stored: StoredPushKeys) => StoredPushKeys,
) =>
  (pushKeysWritten = pushKeysWritten
    .catch(() => {})
    .then(async () => {
      const stored = await keychain.get(pushKeysKey)
      const current: StoredPushKeys = stored === null ? {} : JSON.parse(stored)
      const next = update(current)
      if (JSON.stringify(next) !== JSON.stringify(current)) {
        await keychain.set(pushKeysKey, JSON.stringify(next))
      }
    }))

const keepStoredPushKey = (keychain: native.AttnKeychain, pairingId: string, pushKey: PushKey) =>
  updateStoredPushKeys(keychain, (stored) => ({
    ...Object.fromEntries(Object.entries(stored).filter(([, entry]) => entry.pairing !== pairingId)),
    [pushKey.id]: { key: pushKey.key, pairing: pairingId },
  }))

const readExistingDeviceKeys = async (
  keychain: native.AttnKeychain,
  deviceName: string,
): Promise<PhoneKeys | null> => {
  const stored = await keychain.get(keysKey)
  if (stored === null) return null
  const { sign, noise } = JSON.parse(stored) as { sign: string; noise: string }
  return phoneKeysFromSecrets(fromBase64Url(sign), fromBase64Url(noise), deviceName)
}

const readStoredPairings = async (
  keychain: native.AttnKeychain,
): Promise<{ readonly pairings: ReadonlyArray<Pairing>; readonly merged: boolean }> => {
  const lists = keychain.getPairings
    ? await keychain.getPairings()
    : [await keychain.get(pairingsKey)].filter((stored) => stored !== null)
  const decoded = lists.map((stored) => Schema.decodeSync(StoredPairings)(stored))
  const pairings = decoded
    .flat()
    .filter((pairing, index, all) => all.findIndex((first) => first.id === pairing.id) === index)
  return { pairings, merged: lists.length > 1 }
}

const stringField = (value: unknown): string => (typeof value === 'string' ? value : '')

const patternsField = (value: unknown): ReadonlyArray<string> => {
  if (typeof value !== 'string' || value === '') return []
  try {
    const parsed: unknown = JSON.parse(value)
    return Array.isArray(parsed) ? parsed.filter((p): p is string => typeof p === 'string') : []
  } catch {
    return []
  }
}

const parseInlineReplyAction = (
  raw: Partial<native.NativeInlineReply> | null | undefined,
): InlineReplyAction | { readonly error: string } => {
  const kind = stringField(raw?.action_kind)
  switch (kind) {
    case 'ask_choice':
      return {
        kind: 'ask_choice',
        askId: stringField(raw?.ask_id),
        questionKey: stringField(raw?.question_key),
        choice: stringField(raw?.choice),
      }
    case 'ask_text':
      return {
        kind: 'ask_text',
        askId: stringField(raw?.ask_id),
        questionKey: stringField(raw?.question_key),
        text: stringField(raw?.text),
      }
    case 'ask_dismiss':
      return { kind: 'ask_dismiss', askId: stringField(raw?.ask_id) }
    case 'waiting_text':
      return {
        kind: 'waiting_text',
        sessionId: stringField(raw?.session_id),
        text: stringField(raw?.text),
      }
    case 'approval': {
      const choice = stringField(raw?.choice)
      if (choice !== 'now' && choice !== 'always' && choice !== 'refuse')
        return { error: `unsupported approval choice ${choice || '(empty)'}` }
      return {
        kind: 'approval',
        sessionId: stringField(raw?.session_id),
        call: stringField(raw?.call),
        choice,
        patterns: patternsField(raw?.patterns),
        words: stringField(raw?.text),
      }
    }
    default:
      return { error: `unsupported notification reply action ${kind || '(empty)'}` }
  }
}

export const handleInlineReply = async (
  raw: native.NativeInlineReply,
  options?: { readonly timeoutMs?: number },
): Promise<InlineReplyOutcome> => {
  const replyId = stringField(raw?.reply_id)
  let outcome: InlineReplyOutcome
  try {
    const action = parseInlineReplyAction(raw)
    if ('error' in action) {
      outcome = { status: 'error', message: action.error }
    } else {
      const built = inlineReplyCommand(action)
      if (!built.ok) {
        outcome = { status: 'error', message: built.message }
      } else {
        const homeId = stringField(raw?.home_id).trim()
        const profileId = stringField(raw?.profile_id).trim()
        if (homeId === '' || profileId === '') {
          outcome = { status: 'error', message: 'the notification is missing the home or profile id' }
        } else {
          const keychain = native.keychain()
          const targetId = pairingIdOf(homeId, profileId)
          const { pairings } = await readStoredPairings(keychain)
          const pairing = pairings.find((candidate) => candidate.id === targetId)
          if (pairing === undefined) {
            outcome = {
              status: 'error',
              message: 'this home is no longer paired; open attn to check pairings',
            }
          } else {
            const keys = await readExistingDeviceKeys(keychain, 'Phone')
            if (keys === null) {
              outcome = {
                status: 'error',
                message: 'this phone has no pairing keys; open attn to pair again',
              }
            } else {
              let pushKeyWrite: Promise<void> | undefined
              outcome = await sendInlineReply(
                native.noiseCrypto(native.crypto()),
                linkTarget(pairing),
                keys,
                action,
                {
                  ...(options?.timeoutMs !== undefined ? { timeoutMs: options.timeoutMs } : {}),
                  onPushKey: (pushKey) => {
                    pushKeyWrite = keepStoredPushKey(keychain, pairing.id, pushKey)
                  },
                },
              )
              await pushKeyWrite?.catch(() => {})
            }
          }
        }
      }
    }
  } catch (error: unknown) {
    outcome = { status: 'error', message: error instanceof Error ? error.message : String(error) }
  }
  if (replyId !== '') {
    await Promise.resolve(
      native
        .push()
        ?.completeInlineReply?.(replyId, outcome.status, outcome.status === 'ok' ? '' : outcome.message),
    ).catch(() => {})
  }
  return outcome
}

type HeadlessGlobal = {
  readonly RN$registerCallableModule?: (name: string, factory: () => object) => void
  readonly RN$AppRegistry?: {
    readonly runApplication?: (appKey: string, params: unknown) => void
    readonly setSurfaceProps?: (appKey: string, params: unknown) => void
  }
  readonly RN$stopSurface?: (rootTag: number) => void
}

type HeadlessJsTaskSupport = {
  readonly notifyTaskFinished: (taskId: number) => void
}

export const installInlineReplyHandler = (
  run: (reply: native.NativeInlineReply) => Promise<InlineReplyOutcome> = handleInlineReply,
): (() => void) => {
  const headless = globalThis as HeadlessGlobal
  headless.RN$registerCallableModule?.('AppRegistry', () => ({
    runApplication: (appKey: string, params: unknown) =>
      headless.RN$AppRegistry?.runApplication?.(appKey, params),
    setSurfaceProps: (appKey: string, params: unknown) =>
      headless.RN$AppRegistry?.setSurfaceProps?.(appKey, params),
    unmountApplicationComponentAtRootTag: (rootTag: number) => headless.RN$stopSurface?.(rootTag),
    startHeadlessTask: (taskId: number, taskKey: string, data: unknown) => {
      const done = () =>
        TurboModuleRegistry.get<HeadlessJsTaskSupport>('HeadlessJsTaskSupport')?.notifyTaskFinished(taskId)
      if (taskKey !== inlineReplyTaskKey) {
        done()
        return
      }
      void Promise.resolve(run(data as native.NativeInlineReply))
        .catch(() => {})
        .finally(done)
    },
  }))
  const push = native.push()
  if (push === undefined) return () => {}
  const pending = push.takePendingInlineReplies?.() ?? []
  const subscription = push.addListener('onInlineReply', (reply) => {
    void run(reply)
  })
  for (const reply of pending) {
    void run(reply)
  }
  return () => subscription.remove()
}

export class Phone extends Context.Service<
  Phone,
  {
    readonly loadPairings: Effect.Effect<ReadonlyArray<Pairing>, PhoneError>
    /** Whether the phone can show a module of a home without a connection. */
    readonly remembers: (pairingId: string, module: string) => Effect.Effect<boolean>
    readonly savePairings: (pairings: ReadonlyArray<Pairing>) => Effect.Effect<void, PhoneError>
    readonly keptAfterSettling: Effect.Effect<AfterSettling>
    readonly keepAfterSettling: (choice: AfterSettling) => Effect.Effect<void>
    readonly scan: Effect.Effect<string | null, PhoneError>
    readonly pair: (code: string) => Effect.Effect<Pairing, PhoneError>
    readonly link: (target: LinkTarget) => Stream.Stream<LinkEvent>
    /** The home takes a command once for each `requestId`. Left out, the request gets its own. */
    readonly request: (
      pairingId: string,
      command: HomeCommand,
      requestId?: string,
    ) => Effect.Effect<Reply, PhoneError>
    readonly pushTokens: Stream.Stream<PushEvent>
    readonly notificationTaps: Stream.Stream<PushTap>
    readonly registerPush: (home: PushHome, token: PushToken) => Effect.Effect<void, PhoneError>
    readonly reconcilePush: (
      homeId: string,
      profileId: string,
      activeIds: ReadonlyArray<string>,
    ) => Effect.Effect<void>
    readonly fetchImage: (
      pairingId: string,
      source: ImageSource,
    ) => Effect.Effect<string, PhoneError | ImageRefusedError>
    /**
     * Saves the file behind a link on this phone, going on from what an earlier try saved. Its end closes the file.
     * Streams of one link share its transfer, which stops when the last of them closes.
     */
    readonly openFile: (pairingId: string, link: FileLink) => Stream.Stream<FileNews>
    readonly readFile: (path: string, atMost: number) => Effect.Effect<string, PhoneError>
    readonly readFileBytes: (path: string, atMost: number) => Effect.Effect<Uint8Array, PhoneError>
    /** Answers false when nothing on this phone shows the file. */
    readonly showFile: (
      how: 'play' | 'open',
      file: Pick<SavedFile, 'path' | 'mediaType'>,
    ) => Effect.Effect<boolean, PhoneError>
    readonly shareFile: (file: Pick<SavedFile, 'path' | 'mediaType'>) => Effect.Effect<void, PhoneError>
    /** Puts a draft on this phone's storage, or removes it once its home has it. */
    readonly keepDraft: (open: DraftOf, copy: DraftCopy | null) => Effect.Effect<void>
    readonly keptDrafts: (pairings: ReadonlyArray<Pairing>) => Effect.Effect<ReadonlyArray<DraftCopy>>
    /** Keeps a comment on this phone's storage until its home has it, or removes it. Answers whether it did. */
    readonly keepComment: (
      pairingId: string,
      id: string,
      comment: KeptComment | null,
    ) => Effect.Effect<boolean>
    readonly keptComments: (pairings: ReadonlyArray<Pairing>) => Effect.Effect<ReadonlyArray<KeptComment>>
    /** Keeps the review of a plan on this phone's storage, or removes it. Answers whether it did. */
    readonly keepReview: (
      pairingId: string,
      plan: string,
      review: KeptReview | null,
    ) => Effect.Effect<boolean>
    readonly keptReviews: (pairings: ReadonlyArray<Pairing>) => Effect.Effect<ReadonlyArray<KeptReview>>
    readonly forgetOldFiles: (pairings: ReadonlyArray<Pairing>) => Effect.Effect<void>
    readonly copy: (text: string) => Effect.Effect<void, PhoneError>
    readonly timing: (reps: number) => Effect.Effect<string, PhoneError>
    readonly attachTerminal: (
      pairingId: string,
      terminalId: string,
      request: TerminalRequest,
      sink: TerminalSink,
    ) => OpenTerminal
    readonly watchArtifact: (pairingId: string, artifactId: string) => Stream.Stream<ArtifactChange>
    /** What a surface shows, for as long as the stream runs, across dropped connections. */
    readonly watchSurface: (pairingId: string, surface: string) => Stream.Stream<SurfaceChange>
    /**
     * How a module's card draws, for as long as the stream runs, across dropped connections. The native view that
     * draws it goes by `instance`, and is gone when the stream ends.
     */
    readonly openCard: (
      pairingId: string,
      instance: string,
      card: CardOf,
      /** Whether the person may change something there. */
      changes: boolean,
    ) => Stream.Stream<CardShown>
    /** Keeps what a card's script saves until the home has it, and sends it. False when the phone does not keep it. */
    readonly keepWrite: (
      instance: string,
      path: ReadonlyArray<string>,
      value: unknown,
    ) => Effect.Effect<boolean>
    /** Keeps the words of a message while it is sent. */
    readonly keepMessage: (pairingId: string, id: string, text: string) => Effect.Effect<void>
    /** Tells the card how its message ended, or the person when they left the card. */
    readonly endMessage: (
      pairingId: string,
      instance: string,
      message: { readonly id: string; readonly text: string },
      how: WriteOutcome,
    ) => Effect.Effect<void>
    /** Gives the native view of a card, which is there now, all that its script reads. */
    readonly feedCard: (instance: string) => Effect.Effect<void>
    /** Asks the home for data that it withholds from a card, each as the data's name and a key. */
    readonly wantCardData: (
      instance: string,
      wants: ReadonlyArray<ReadonlyArray<string>>,
    ) => Effect.Effect<void>
    readonly actOnCard: (instance: string, action: CardAction) => Effect.Effect<void>
    /** What a module of a home keeps under `names`, or null while it does not run, for as long as the stream runs. */
    readonly readModuleData: (
      pairingId: string,
      module: string,
      names: ReadonlyArray<string>,
      from: DataFrom,
    ) => Stream.Stream<ModuleData | null>
    readonly answerCard: (instance: string, answer: CardAnswer) => Effect.Effect<void>
    /** Asks the person in the phone's own dialog, and answers whether they agreed. */
    readonly confirm: (question: Confirm) => Effect.Effect<boolean>
    readonly followChat: (pairingId: string, sessionId: string) => Stream.Stream<ChatView>
    readonly followedChat: (pairingId: string, sessionId: string) => Effect.Effect<OpenChat, PhoneError>
    readonly pickAttachments: (
      source: AttachmentSource,
      mode: native.PickMode,
    ) => Effect.Effect<ReadonlyArray<native.PickedFile>, PhoneError>
    readonly uploadAttachment: (pairingId: string, spec: UploadSpec) => Stream.Stream<UploadNews>
    readonly bringChatFile: (
      pairingId: string,
      sessionId: string,
      attachmentId: string,
    ) => Stream.Stream<BringNews>
    readonly discardAttachment: (pairingId: string, attachmentId: string) => Effect.Effect<DiscardOutcome>
    readonly removeUpload: (localPath: string) => Effect.Effect<void>
    readonly readUploadDataUrl: (
      localPath: string,
      size: number,
      mediaType: string,
    ) => Effect.Effect<string, PhoneError>
    readonly cachedLogo: (hash: string) => Effect.Effect<string | null>
    readonly saveLogo: (hash: string, pngBase64: string) => Effect.Effect<string | null>
  }
>()('attn/Phone') {
  static readonly layer = Layer.effect(
    Phone,
    Effect.gen(function* () {
      const device = yield* Native.Device
      const keychain = native.keychain()
      const noise = native.noiseCrypto(native.crypto())
      const deviceName = device.os === 'ios' ? 'iPhone' : 'Android'
      const links = new Map<string, Link>()
      const transfers = new Map<string, Transfer>()
      const transferOf = (
        key: string,
        link: Link,
        pairingId: string,
        fileLink: FileLink,
        now: number,
      ): Transfer => {
        const begun = transfers.get(key)
        if (begun) return begun
        const stop = new AbortController()
        const watchers = new Set<(news: FileNews) => void>()
        let latest: FileNews | null = null
        const carry = async () => {
          let saved: Saving | undefined
          try {
            await fetchFile(
              link,
              fileLink,
              (opened) => (saved = saving(native.files(), pairingId, fileLink, opened)).part,
              (received) => {
                latest = { _tag: 'Receiving', file: saved!.file, received }
                for (const tell of watchers) tell(latest)
              },
              stop.signal,
            )
            return saved!.finish(now)
          } finally {
            if (transfers.get(key) === transfer) transfers.delete(key)
          }
        }
        const transfer: Transfer = {
          watch: (tell) => {
            watchers.add(tell)
            if (latest !== null) tell(latest)
            return () => {
              watchers.delete(tell)
              if (watchers.size > 0) return
              stop.abort()
              if (transfers.get(key) === transfer) transfers.delete(key)
            }
          },
          saved: Promise.resolve().then(carry),
        }
        transfers.set(key, transfer)
        return transfer
      }
      const attachments = new Set<Attachment>()
      const attachOn = (link: Link, attachment: Attachment) => {
        attachment.open = link.openTerminal(attachment.terminalId, attachment.request, attachment.sink)
      }
      const attachmentsOf = (pairingId: string) =>
        [...attachments].filter((attachment) => attachment.pairingId === pairingId)
      const watches = new Set<Watch>()
      const watchOn = (link: Link, watch: Watch) => {
        watch.stop = watch.on(link)
      }
      const watchesOf = (pairingId: string) => [...watches].filter((watch) => watch.pairingId === pairingId)
      const watching = <Change>(
        pairingId: string,
        on: (link: Link, changed: (change: Change) => void) => () => void,
      ) =>
        Stream.callback<Change>((queue) =>
          Effect.acquireRelease(
            Effect.sync(() => {
              const watch: Watch = {
                pairingId,
                on: (link) => on(link, (change) => Queue.offerUnsafe(queue, change)),
                stop: null,
              }
              watches.add(watch)
              const link = links.get(pairingId)
              if (link !== undefined) watchOn(link, watch)
              return watch
            }),
            (watch) =>
              Effect.sync(() => {
                watches.delete(watch)
                watch.stop?.()
              }),
          ).pipe(Effect.andThen(Effect.never)),
        )
      const tell = ({ title, lead, words }: Notice) =>
        Effect.gen(function* () {
          const pressed = yield* Alert.alert({
            title,
            message: lead,
            buttons: [
              ...(words === undefined ? [] : [{ id: 'copy', text: 'Copy my words' }]),
              { id: 'ok', text: 'OK' },
            ],
          })
          if (pressed === 'copy' && words !== undefined)
            yield* Effect.tryPromise(() =>
              native.clipboard().setStringAsync(words, { inputFormat: 'plainText' }),
            )
        }).pipe(
          Effect.catch((error) => Effect.logError('attn could not tell of something it did not save', error)),
          Effect.provideService(Native.Device, device),
        )
      const kept = keptOnPhone({
        keep: (path, stored) => native.files().keepDraft(path, stored),
        stored: () => native.files().drafts(),
        request: (pairingId, command) =>
          links.get(pairingId)?.request(command) ?? Promise.reject(new Error('this home is not connected')),
        follow: (pairingId, module, changed) => {
          let following: ModuleFollowing | null = null
          let wanted: ReadonlyArray<ReadonlyArray<string>> | null = null
          const watch: Watch = {
            pairingId,
            on: (link) => {
              const now = link.followModule(module, changed)
              following = now
              if (wanted !== null) now.want(wanted)
              return now.close
            },
            stop: null,
          }
          watches.add(watch)
          const link = links.get(pairingId)
          if (link !== undefined) watchOn(link, watch)
          return {
            want: (wants) => {
              wanted = wants
              following?.want(wants)
            },
            close: () => {
              watches.delete(watch)
              watch.stop?.()
              changed(null)
            },
          }
        },
        show: (pairingId, fed) => cards.show(pairingId, fed),
        tell: (notice) => Effect.runPromise(tell(notice)),
      })
      const cards = tileCards(native.tileView, kept.of, kept.save)
      let hearsHidden = false
      const hearHidden = () => {
        if (hearsHidden) return
        hearsHidden = true
        native
          .tileView()
          .addListener('hiddenWrites', ({ instance, writes }) => cards.hiddenWrites(instance, writes))
      }
      const followings = new Set<Following>()
      const followOn = (link: Link, following: Following) => {
        following.close = link.openChat(following.chat)
      }
      const followingsOf = (pairingId: string) =>
        [...followings].filter((following) => following.pairingId === pairingId)

      const loadOrCreateKeys = async (): Promise<PhoneKeys> => {
        const existing = await readExistingDeviceKeys(keychain, deviceName)
        if (existing !== null) return existing
        const { signSecret, noiseSecret } = randomPhoneKeySecrets()
        await keychain.set(
          keysKey,
          JSON.stringify({ sign: toBase64Url(signSecret), noise: toBase64Url(noiseSecret) }),
        )
        return phoneKeysFromSecrets(signSecret, noiseSecret, deviceName)
      }
      let loadingKeys: Promise<PhoneKeys> | undefined
      const phoneKeys = () =>
        (loadingKeys ??= loadOrCreateKeys().catch((error: unknown) => {
          loadingKeys = undefined
          throw error
        }))

      const keepPushKey = (pairingId: string, pushKey: PushKey) =>
        keepStoredPushKey(keychain, pairingId, pushKey)
      const forgetPushKeysOutside = (pairings: ReadonlyArray<Pairing>) =>
        updateStoredPushKeys(keychain, (stored) =>
          Object.fromEntries(
            Object.entries(stored).filter(([, entry]) =>
              pairings.some((pairing) => pairing.id === entry.pairing),
            ),
          ),
        )

      const linked = (pairingId: string) =>
        Effect.suspend(() => {
          const link = links.get(pairingId)
          return link === undefined
            ? Effect.fail(new PhoneError({ message: 'this home is not connected' }))
            : Effect.succeed(link)
        })

      const forgetOldFiles = (pairings: ReadonlyArray<Pairing>) =>
        Effect.flatMap(Clock.currentTimeMillis, (now) =>
          Effect.tryPromise(() =>
            native.files().prune([logosFolder, ...pairings.map(({ id }) => folderOf(id))], now - fileKeptMs),
          ),
        ).pipe(
          Effect.catch((error) => Effect.logError('attn could not remove old files from this phone', error)),
        )

      const tellShareExtension = async (key: string, value: () => unknown) => {
        if (keychain.setPairings === undefined) return
        try {
          await keychain.set(key, JSON.stringify(await value()))
        } catch (error) {
          console.error(`attn could not tell its share sheet about ${key}`, error)
        }
      }
      const openedNow = (pairing: string, used: string) =>
        void tellShareExtension(shareRecentKey, async () => {
          const before = JSON.parse((await keychain.get(shareRecentKey)) ?? '[]') as ReadonlyArray<RecentUse>
          const others = before.filter((one) => one.pairing !== pairing || one.used !== used)
          return [{ pairing, used }, ...others].slice(0, 10)
        })

      const savePairings = (pairings: ReadonlyArray<Pairing>) =>
        Effect.tryPromise({
          try: async () => {
            const stored = JSON.stringify(pairings)
            await (keychain.setPairings ? keychain.setPairings(stored) : keychain.set(pairingsKey, stored))
            await tellShareExtension(sharePairingsKey, () => pairings)
            await forgetPushKeysOutside(pairings)
          },
          catch: phoneError,
        }).pipe(
          Effect.andThen(Effect.sync(() => kept.only(pairings))),
          Effect.andThen(forgetOldFiles(pairings)),
        )

      return {
        loadPairings: Effect.gen(function* () {
          const { pairings, merged } = yield* Effect.tryPromise({
            try: async () => {
              const stored = await readStoredPairings(keychain)
              await tellShareExtension(sharePairingsKey, () => stored.pairings)
              return stored
            },
            catch: phoneError,
          })
          yield* merged ? savePairings(pairings) : forgetOldFiles(pairings)
          kept.start(pairings)
          return pairings
        }),
        savePairings,
        keptAfterSettling: Effect.tryPromise({
          try: () => keychain.get(afterSettlingKey),
          catch: phoneError,
        }).pipe(
          Effect.map((kept) => (kept === 'queue' ? 'queue' : 'next')),
          Effect.catch((error) =>
            Effect.as(
              Effect.logError('attn could not read where this phone goes after settling', error),
              'next' as const,
            ),
          ),
        ),
        keepAfterSettling: (choice) =>
          Effect.tryPromise({ try: () => keychain.set(afterSettlingKey, choice), catch: phoneError }).pipe(
            Effect.catch((error) =>
              Effect.logError('attn could not keep where this phone goes after settling', error),
            ),
          ),
        remembers: (pairingId, module) => Effect.sync(() => isRemembered(native.files(), pairingId, module)),
        scan: Effect.tryPromise({
          try: async () => (await native.scanner().scan()) ?? null,
          catch: phoneError,
        }),
        pair: (code) =>
          Effect.gen(function* () {
            const pairingCode = yield* Effect.try({ try: () => readPairingCode(code), catch: phoneError })
            const keys = yield* Effect.tryPromise({ try: phoneKeys, catch: phoneError })
            const welcome = yield* Effect.tryPromise({
              try: () =>
                pairWithHome(
                  noise,
                  {
                    cloud: pairingCode.cloud,
                    homeId: pairingCode.home_id,
                    homeNoisePub: pairingCode.home_noise_pub,
                    homeName: pairingCode.home_name,
                    profileId: pairingCode.profile_id,
                  },
                  keys,
                  { pairingId: pairingCode.pairing_id, secret: fromBase64Url(pairingCode.secret) },
                ),
              catch: phoneError,
            })
            return pairingFromCode(
              pairingCode,
              welcome.homeName,
              welcome.profileName,
              yield* Clock.currentTimeMillis,
            )
          }),
        link: (target) =>
          Stream.callback<LinkEvent>((queue) =>
            Effect.acquireRelease(
              Effect.tryPromise(phoneKeys).pipe(
                Effect.map((keys) => {
                  const link = runLink(
                    noise,
                    target,
                    keys,
                    (event) => {
                      if (event._tag === 'Welcomed' && event.pushKey !== undefined) {
                        void keepPushKey(target.id, event.pushKey)
                      }
                      Queue.offerUnsafe(queue, event)
                    },
                    rememberedModules(native.files, target.id, keepsModule),
                  )
                  links.set(target.id, link)
                  for (const attachment of attachmentsOf(target.id)) attachOn(link, attachment)
                  for (const watch of watchesOf(target.id)) watchOn(link, watch)
                  for (const following of followingsOf(target.id)) followOn(link, following)
                  return link
                }),
              ),
              (link) =>
                Effect.sync(() => {
                  if (links.get(target.id) !== link) return link.close()
                  links.delete(target.id)
                  for (const attachment of attachmentsOf(target.id)) attachment.open = null
                  for (const watch of watchesOf(target.id)) watch.stop = null
                  for (const following of followingsOf(target.id)) following.close = null
                  link.close()
                }),
            ).pipe(
              Effect.catch((error) =>
                Queue.offer(queue, {
                  _tag: 'Closed' as const,
                  reason: `attn could not read this phone’s keys: ${phoneError(error.cause).message}`,
                  revoked: false,
                }),
              ),
              Effect.andThen(Effect.never),
            ),
          ),
        request: (pairingId, command, requestId) =>
          linked(pairingId).pipe(
            Effect.flatMap((link) =>
              Effect.tryPromise({ try: () => link.request(command, requestId), catch: phoneError }),
            ),
          ),
        fetchImage: (pairingId, source) =>
          linked(pairingId).pipe(
            Effect.flatMap((link) =>
              Effect.tryPromise({
                try: () => fetchImageData(link, source),
                catch: (error) =>
                  error instanceof ImageRefused
                    ? new ImageRefusedError({ message: error.message })
                    : phoneError(error),
              }),
            ),
            Effect.map(({ bytes, mimeType }) => `data:${mimeType};base64,${toBase64(bytes)}`),
          ),
        openFile: (pairingId, fileLink) =>
          Stream.callback<FileNews>(
            (queue) =>
              Effect.gen(function* () {
                const link = yield* linked(pairingId)
                const now = yield* Clock.currentTimeMillis
                const key = JSON.stringify([pairingId, fileLink])
                const file = yield* Effect.tryPromise({
                  try: (left) => {
                    const transfer = transferOf(key, link, pairingId, fileLink, now)
                    left.addEventListener(
                      'abort',
                      transfer.watch((news) => Queue.offerUnsafe(queue, news)),
                    )
                    return transfer.saved
                  },
                  catch: (error) =>
                    error instanceof FileRefused
                      ? new FileRefusedError({ message: error.message })
                      : phoneError(error),
                })
                Queue.offerUnsafe(queue, { _tag: 'Saved', file })
              }).pipe(
                Effect.catch((error) =>
                  Queue.offer(queue, {
                    _tag: 'Failed',
                    message: error.message,
                    refused: error instanceof FileRefusedError,
                  }),
                ),
                Effect.andThen(Effect.never),
              ),
            { bufferSize: 1, strategy: 'sliding' },
          ),
        readFile: (path, atMost) =>
          Effect.tryPromise({
            try: async () => new TextDecoder().decode(await native.files().read(path, atMost)),
            catch: phoneError,
          }),
        readFileBytes: (path, atMost) =>
          Effect.tryPromise({
            try: () => native.files().read(path, atMost),
            catch: phoneError,
          }),
        showFile: (how, { path, mediaType }) =>
          Effect.tryPromise({ try: () => native.files()[how](path, mediaType), catch: phoneError }),
        shareFile: ({ path, mediaType }) =>
          Effect.tryPromise({ try: () => native.files().share(path, mediaType), catch: phoneError }),
        keepDraft: (open, copy) =>
          Effect.try(() =>
            native.files().keepDraft(draftPath(open), copy === null ? null : JSON.stringify(copy)),
          ).pipe(
            Effect.catch((error) => Effect.logError('attn could not keep a draft on this phone', error)),
          ),
        keptDrafts: (pairings) =>
          Effect.try(() =>
            native
              .files()
              .drafts()
              .filter((stored) => !holdsComment(stored) && !holdsReview(stored) && !holdsKept(stored)),
          ).pipe(
            Effect.flatMap(
              Effect.forEach((stored) =>
                Schema.decodeEffect(StoredDraft)(stored).pipe(
                  Effect.map((copy) => (pairings.some(({ id }) => id === copy.pairingId) ? [copy] : [])),
                  Effect.catch((error) =>
                    Effect.as(Effect.logError('attn could not read a draft on this phone', error), []),
                  ),
                ),
              ),
            ),
            Effect.map((drafts) => drafts.flat()),
            Effect.catch((error) =>
              Effect.as(Effect.logError('attn could not read the drafts on this phone', error), []),
            ),
          ),
        keepComment: (pairingId, id, comment) => keepStored(commentPath(pairingId, id), comment, 'comment'),
        keptComments: (pairings) =>
          keptOf(holdsComment, Schema.decodeEffect(StoredComment), 'comment').pipe(
            Effect.map((comments) =>
              comments
                .filter(({ file }) => pairings.some(({ id }) => id === file.pairingId))
                .toSorted((a, b) => a.at - b.at),
            ),
          ),
        keepReview: (pairingId, plan, review) => keepStored(reviewPath(pairingId, plan), review, 'review'),
        keptReviews: (pairings) =>
          keptOf(holdsReview, Schema.decodeEffect(StoredReview), 'review').pipe(
            Effect.map((reviews) =>
              reviews.filter(({ plan }) => pairings.some(({ id }) => id === plan.pairingId)),
            ),
          ),
        forgetOldFiles,
        copy: (text) =>
          Effect.tryPromise({
            try: async () => {
              await native.clipboard().setStringAsync(text, { inputFormat: 'plainText' })
            },
            catch: phoneError,
          }),
        timing: (reps) => Effect.tryPromise({ try: () => native.tileView().timing(reps), catch: phoneError }),
        pushTokens: Stream.callback<PushEvent>((queue) =>
          Effect.acquireRelease(
            Effect.tryPromise({
              try: async () => {
                const push = native.push()
                if (push === undefined) return null
                const target = await push.target()
                if (!(await push.requestPermission()).granted) {
                  Queue.offerUnsafe(queue, { _tag: 'Refused', message: notificationsOff(device.os) })
                  return null
                }
                const rotations = push.addListener('onToken', ({ token }) =>
                  Queue.offerUnsafe(queue, { _tag: 'Token', token: tokenFor(target, token) }),
                )
                Queue.offerUnsafe(queue, { _tag: 'Token', token: tokenFor(target, await push.token()) })
                return rotations
              },
              catch: phoneError,
            }),
            (rotations) => Effect.sync(() => rotations?.remove()),
          ).pipe(
            Effect.catch((error) =>
              Queue.offer(queue, {
                _tag: 'Refused' as const,
                message: `attn could not set up notifications: ${error.message}`,
              }),
            ),
            Effect.andThen(Effect.never),
          ),
        ),
        notificationTaps: Stream.callback<PushTap>((queue) =>
          Effect.acquireRelease(
            Effect.try({
              try: () => {
                const push = native.push()
                if (push === undefined) return undefined
                const launched = push.launchTap()
                if (launched !== null) Queue.offerUnsafe(queue, tapOf(launched))
                return push.addListener('onTap', (tap) => Queue.offerUnsafe(queue, tapOf(tap)))
              },
              catch: phoneError,
            }),
            (taps) => Effect.sync(() => taps?.remove()),
          ).pipe(Effect.ignore, Effect.andThen(Effect.never)),
        ),
        registerPush: (home, token) =>
          Effect.tryPromise({
            try: async () => {
              const keys = await phoneKeys()
              const phonePub = toBase64Url(keys.signPub)
              const sig = toBase64Url(signPushToken(keys, home.homeId, token))
              const response = await fetch(`${home.cloud}/v1/homes/${home.homeId}/push-token`, {
                method: 'POST',
                headers: { 'content-type': 'application/json' },
                body: JSON.stringify(pushTokenBody(phonePub, token, sig)),
              })
              if (response.status !== 200) {
                const refusal = (await response.json().catch(() => null)) as {
                  error?: { message?: string }
                } | null
                throw new Error(
                  `Attn Cloud refused this phone’s push token (${response.status}): ${refusal?.error?.message ?? 'no reason given'}`,
                )
              }
            },
            catch: phoneError,
          }),
        reconcilePush: (homeId, profileId, activeIds) =>
          Effect.tryPromise(() =>
            Promise.resolve(native.push()?.reconcile?.(homeId, profileId, activeIds)),
          ).pipe(Effect.asVoid, Effect.ignore),
        attachTerminal: (pairingId, terminalId, request, sink) => {
          openedNow(pairingId, terminalId)
          const attachment: Attachment = { pairingId, terminalId, request, sink, open: null }
          attachments.add(attachment)
          const link = links.get(pairingId)
          if (link !== undefined) attachOn(link, attachment)
          return {
            input: (data) => attachment.open?.input(data) ?? false,
            grant: (bytes) => attachment.open?.grant(bytes),
            resize: (next) => {
              attachment.request = next
              attachment.open?.resize(next)
            },
            close: () => {
              attachments.delete(attachment)
              attachment.open?.close()
              attachment.open = null
            },
          }
        },
        watchArtifact: (pairingId, artifactId) =>
          watching<ArtifactChange>(pairingId, (link, changed) => link.watchArtifact(artifactId, changed)),
        watchSurface: (pairingId, surface) =>
          watching<SurfaceChange>(pairingId, (link, changed) => link.watchSurface(surface, changed)),
        openCard: (pairingId, instance, card, changes) =>
          Stream.suspend(() => {
            hearHidden()
            const drawing = cards.draw(pairingId, instance, card, changes)
            return watching<CardShown>(pairingId, drawing.on).pipe(Stream.ensuring(Effect.sync(drawing.done)))
          }),
        feedCard: (instance) => Effect.sync(() => cards.feed(instance)),
        wantCardData: (instance, wants) => Effect.sync(() => cards.want(instance, wants)),
        actOnCard: (instance, action) => Effect.sync(() => cards.act(instance, action)),
        readModuleData: (pairingId, module, names, from) =>
          watching<ModuleData | null>(pairingId, (link, changed) =>
            link.readModuleData(module, names, from, changed),
          ),
        answerCard: (instance, answer) => Effect.sync(() => cards.answer(instance, answer)),
        keepWrite: (instance, path, value) => Effect.sync(() => cards.keep(instance, path, value)),
        keepMessage: (pairingId, id, text) => Effect.sync(() => kept.message(pairingId, id, text)),
        endMessage: (pairingId, instance, { id, text }, how) =>
          Effect.promise(() => {
            cards.answer(instance, { id, ...how })
            return kept.ended(pairingId, id, text, how, cards.isOpen(instance))
          }),
        confirm: ({ title, lead, yes }) =>
          Alert.alert({
            title,
            message: lead,
            buttons: [
              { id: 'no', text: 'Cancel', style: 'cancel' },
              { id: 'yes', text: yes },
            ],
            cancelable: true,
          }).pipe(
            Effect.map((pressed) => pressed === 'yes'),
            Effect.orElseSucceed(() => false),
            Effect.provideService(Native.Device, device),
          ),
        followChat: (pairingId, sessionId) =>
          Stream.callback<ChatView>(
            (queue) =>
              Effect.acquireRelease(
                Effect.sync(() => {
                  const chat = newChat(sessionId, () => Queue.offerUnsafe(queue, chat.view()))
                  const following: Following = { pairingId, chat, close: null }
                  followings.add(following)
                  openedNow(pairingId, sessionId)
                  Queue.offerUnsafe(queue, chat.view())
                  const link = links.get(pairingId)
                  if (link !== undefined) followOn(link, following)
                  return following
                }),
                (following) =>
                  Effect.sync(() => {
                    followings.delete(following)
                    following.close?.()
                  }),
              ).pipe(Effect.andThen(Effect.never)),
            { bufferSize: 1, strategy: 'sliding' },
          ),
        followedChat: (pairingId, sessionId) =>
          Effect.suspend(() => {
            const following = followingsOf(pairingId).findLast(({ chat }) => chat.sessionId === sessionId)
            return following === undefined
              ? Effect.fail(new PhoneError({ message: 'this chat is not open' }))
              : Effect.succeed(following.chat)
          }),
        pickAttachments: (source, mode) =>
          Effect.tryPromise({
            try: async () => {
              const files = native.files()
              switch (source) {
                case 'photos':
                  return files.pickPhotos({ max: 0, mode })
                case 'camera': {
                  const file = await files.takePhoto({ mode })
                  return file === null ? [] : [file]
                }
                case 'files':
                  return files.pickFiles({ max: 0, mode })
                case 'paste': {
                  const file = await files.pastePhoto({ mode })
                  return file === null ? [] : [file]
                }
              }
            },
            catch: phoneError,
          }),
        uploadAttachment: (pairingId, spec) =>
          Stream.callback<UploadNews>((queue) =>
            Effect.gen(function* () {
              const link = yield* linked(pairingId)
              const result = yield* Effect.tryPromise({
                try: (signal) =>
                  uploadAttachment(link, {
                    owner: spec.owner,
                    attachmentId: spec.attachmentId,
                    name: spec.name,
                    size: spec.size,
                    isImage: spec.isImage,
                    readChunk: (offset, length) =>
                      native.files().readUploadChunk(spec.localPath, offset, length),
                    onProgress: (sent, total) => Queue.offerUnsafe(queue, { _tag: 'Progress', sent, total }),
                    signal,
                  }),
                catch: (error) =>
                  error instanceof UploadAborted
                    ? new UploadAbortedError()
                    : error instanceof UploadRefused
                      ? new UploadRefusedError({ message: error.message })
                      : phoneError(error),
              })
              Queue.offerUnsafe(queue, { _tag: 'Uploaded', result })
            }).pipe(
              Effect.catch((error) =>
                error instanceof UploadAbortedError
                  ? Effect.void
                  : Queue.offer(queue, {
                      _tag: 'Failed' as const,
                      message: error.message,
                      refused: error instanceof UploadRefusedError,
                    }),
              ),
              Effect.andThen(Effect.never),
            ),
          ),
        bringChatFile: (pairingId, sessionId, attachmentId) =>
          Stream.callback<BringNews>((queue) =>
            Effect.gen(function* () {
              const link = yield* linked(pairingId)
              const path = yield* Effect.tryPromise({
                try: (signal) => bringChatFile(link, sessionId, attachmentId, signal),
                catch: (error) =>
                  error instanceof UploadAborted
                    ? new UploadAbortedError()
                    : error instanceof UploadRefused
                      ? new UploadRefusedError({ message: error.message })
                      : phoneError(error),
              })
              Queue.offerUnsafe(queue, { _tag: 'Brought', path })
            }).pipe(
              Effect.catch((error) =>
                error instanceof UploadAbortedError
                  ? Effect.void
                  : Queue.offer(queue, {
                      _tag: 'Failed' as const,
                      message: error.message,
                      refused: error instanceof UploadRefusedError,
                    }),
              ),
              Effect.andThen(Effect.never),
            ),
          ),
        discardAttachment: (pairingId, attachmentId) =>
          linked(pairingId).pipe(
            Effect.flatMap((link) =>
              Effect.tryPromise({
                try: () => discardAttachment(link, attachmentId),
                catch: (error) => (error instanceof UploadRefused ? ('refused' as const) : ('lost' as const)),
              }),
            ),
            Effect.as('done' as const),
            Effect.catch((outcome) =>
              Effect.succeed(outcome === 'refused' ? ('refused' as const) : ('lost' as const)),
            ),
          ),
        removeUpload: (localPath) =>
          Effect.try(() => native.files().removeUpload(localPath)).pipe(Effect.ignore),
        readUploadDataUrl: (localPath, size, mediaType) =>
          Effect.tryPromise({
            try: async () =>
              `data:${mediaType};base64,${await native.files().readUploadChunk(localPath, 0, size)}`,
            catch: phoneError,
          }),
        cachedLogo: (hash) =>
          Effect.flatMap(Clock.currentTimeMillis, (now) =>
            Effect.tryPromise(() => readCachedLogo(native.files(), hash, now)).pipe(
              Effect.map((bytes) => (bytes === null ? null : `data:image/png;base64,${toBase64(bytes)}`)),
              Effect.orElseSucceed(() => null),
            ),
          ),
        saveLogo: (hash, pngBase64) =>
          Effect.flatMap(Clock.currentTimeMillis, (now) =>
            Effect.sync(() => {
              if (!validLogoHash(hash)) return null
              let bytes: Uint8Array
              try {
                bytes = fromBase64(pngBase64)
              } catch {
                return null
              }
              if (!isPngBytes(bytes)) return null
              try {
                saveLogoPng(native.files(), hash, bytes, now)
              } catch (error) {
                console.error('attn could not save a harness logo on this phone', error)
              }
              return `data:image/png;base64,${pngBase64}`
            }),
          ),
      }
    }),
  )
}
