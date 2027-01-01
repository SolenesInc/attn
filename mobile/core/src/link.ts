import { concatBytes } from '@noble/hashes/utils.js'
import type { ChatEnd } from './chat/chat'
import {
  decodeChatRowsFrame,
  decodeCourierFrame,
  decodeFileChunkFrame,
  decodeHomeGatewayEvent,
  FrameKind,
  partsOf,
  type ChatPage,
  type CourierFrame,
  type FileBytes,
  type HomeGatewayEvent,
} from './homeGateway/decode'
import type {
  HomeGatewayAsk,
  HomeGatewayChatDraft,
  HomeGatewayCourierEnded,
  HomeGatewayModuleChanged,
  HomeGatewayPlan,
  HomeGatewayPushPrefs,
  HomeGatewaySeed,
  HomeGatewayCrewMemberBetweenSessions,
  HomeGatewayQueueOrder,
  HomeGatewaySession,
  HomeGatewaySurfaceChanged,
  TerminalScreen,
} from './homeGateway/generated'
import { HOME_GATEWAY_API_VERSION } from './homeGateway/version'
import { fromBase64, fromBase64Url, toBase64Url } from './bytes'
import {
  cardSurface,
  moduleCards,
  type CardOf,
  type CardSink,
  type DataFrom,
  type Following,
  type ModuleData,
  type ModuleMemory,
  type ReadNow,
  type OpenCard,
} from './moduleCards'
import { relayToken, signChallenge, type PhoneKeys } from './phoneKeys'
import { HandshakeKind, startHandshake, type NoiseCrypto, type Transport } from './noise'

export const connectTimeoutMs = 10_000
export const pingIntervalMs = 15_000
export const pongDeadlineMs = 10_000
const homePingApi = 2
export const homeTerminalApi = 4
export const homeGardenApi = 6
export const homeForgetApi = 13
export const homePushBellApi = 16
export const homePushReconcileApi = 17
export const homeArtifactsApi = 18
export const homeModuleMessagesApi = 57
export const homePushRulesApi = 24
export const homeAskDismissApi = 32
export const homeChatApi = 35
export const homeFilesApi = 36
export const homeMentionsApi = 37
export const homeSurfacesApi = 39
export const homeCardsApi = 40
export const homeTreeApi = 46
export const homeNotebookApi = 47
export const homeCommentsApi = 48
export const homeSessionFilesApi = 49
export const homeShareApi = 51
export const homeAttachmentsApi = 54
export const homeFailureApi = 58
export const homeAgentLogoApi = 59
export const homePlansApi = 60
export const homeModelsApi = 61
/** From this api a home says which one seed a slug names, and which one session a short id names. */
export const homeReferencesApi = 63
const firstRetryMs = 100
const maxRetryMs = 10_000

const FrameType = {
  challenge: 1,
  auth: 2,
  ready: 3,
  data: 5,
  presence: 8,
} as const

const envelopeVersion = 1
const headerLength = 6

const encodeFrame = (type: number, connId: number, payload: Uint8Array): Uint8Array<ArrayBuffer> => {
  const frame = new Uint8Array(headerLength + payload.length)
  const view = new DataView(frame.buffer)
  view.setUint8(0, envelopeVersion)
  view.setUint8(1, type)
  view.setUint32(2, connId)
  frame.set(payload, headerLength)
  return frame
}

const decodeFrame = (data: Uint8Array) => {
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength)
  return { type: view.getUint8(1), connId: view.getUint32(2), payload: data.subarray(headerLength) }
}

export type Home = {
  readonly cloud: string
  readonly homeId: string
  readonly homeNoisePub: string
  readonly homeName: string
  readonly profileId: string
}

export type PushKey = { readonly id: string; readonly key: string }

export type LinkEvent =
  | {
      readonly _tag: 'Welcomed'
      readonly api: number
      readonly homeName: string
      readonly profileName: string
      readonly pushKey?: PushKey
      readonly pushPrefs?: HomeGatewayPushPrefs
    }
  | { readonly _tag: 'PushPrefs'; readonly pushPrefs: HomeGatewayPushPrefs }
  | {
      readonly _tag: 'Sessions'
      readonly sessions: ReadonlyArray<HomeGatewaySession>
      readonly crewBetweenSessions: ReadonlyArray<HomeGatewayCrewMemberBetweenSessions>
      readonly forBots: ReadonlyArray<HomeGatewaySession>
      /** Whether the home shows the Board. */
      readonly board: boolean
      /** Whether the home's queue holds each agent once with its asks. */
      readonly queueHoldsAsks: boolean
      readonly queueOrder: HomeGatewayQueueOrder | null
      readonly queueFolds: boolean
    }
  | { readonly _tag: 'Asks'; readonly asks: ReadonlyArray<HomeGatewayAsk> }
  | { readonly _tag: 'Garden'; readonly seeds: ReadonlyArray<HomeGatewaySeed> }
  | { readonly _tag: 'SeedChanged'; readonly seedId: string }
  | { readonly _tag: 'PlanReviewChanged'; readonly plan: HomeGatewayPlan }
  | { readonly _tag: 'ChatDrafts'; readonly drafts: ReadonlyArray<HomeGatewayChatDraft> }
  | { readonly _tag: 'ChatDraftChanged'; readonly draft: HomeGatewayChatDraft }
  | { readonly _tag: 'HomeOffline' }
  | { readonly _tag: 'Lost'; readonly reason: string }
  | { readonly _tag: 'Closed'; readonly reason: string; readonly revoked: boolean }

type Pairing = { readonly pairingId: string; readonly secret: Uint8Array }

export type Reply = Extract<HomeGatewayEvent, { request_id: string }> | ChatPage | FileBytes

export type Command = { readonly cmd: string; readonly [field: string]: unknown }

// A request is one Home Gateway command that the home answers with one event carrying its request_id. A caller that
// sends a request again because it cannot tell whether the home took it gives the request_id of the first.
type Socket = {
  readonly close: () => void
  readonly request: (command: Command, requestId?: string) => Promise<Reply>
  readonly send: (message: object) => boolean
}

export type TerminalSink = {
  readonly screen: (screen: TerminalScreen, ansi: Uint8Array) => void
  readonly output: (data: Uint8Array) => void
  readonly resized: (cols: number, rows: number) => void
  readonly ended: () => void
  readonly failed: (message: string) => void
}

type TerminalEvent =
  | { readonly _tag: 'Output'; readonly terminalId: string; readonly data: Uint8Array }
  | { readonly _tag: 'Screen'; readonly screen: TerminalScreen; readonly ansi: Uint8Array }
  | { readonly _tag: 'Resized'; readonly terminalId: string; readonly cols: number; readonly rows: number }
  | { readonly _tag: 'Ended'; readonly terminalId: string }
  | { readonly _tag: 'Failed'; readonly terminalId: string; readonly message: string }

const decodeOutputFrame = (plaintext: Uint8Array): TerminalEvent => {
  const idLength = plaintext[1] ?? 0
  const terminalId = new TextDecoder().decode(plaintext.subarray(2, 2 + idLength))
  return { _tag: 'Output', terminalId, data: plaintext.subarray(2 + idLength + 4) }
}

export type TerminalRequest = { readonly cols: number; readonly rows: number }

export type OpenTerminal = {
  readonly input: (data: string) => boolean
  readonly grant: (bytes: number) => void
  readonly resize: (request: TerminalRequest) => void
  readonly close: () => void
}

export type OpenTerminalOn = (request: TerminalRequest, sink: TerminalSink) => OpenTerminal

export type ArtifactChange = {
  readonly version: number
  readonly withdrawn: boolean
  readonly receiver: boolean
}

type ArtifactChanged = { readonly artifactId: string } & ArtifactChange

export type SurfaceChange =
  | {
      readonly status: 'open'
      readonly title: string
      readonly nodes: Readonly<Record<string, unknown>>
    }
  | { readonly status: 'closed' | 'off' | 'too large' }

type SurfaceChanged = { readonly surface: string; readonly change: SurfaceChange }

const surfaceChange = (event: HomeGatewaySurfaceChanged): SurfaceChange =>
  event.off
    ? { status: 'off' }
    : event.closed
      ? { status: 'closed' }
      : event.too_large_bytes !== undefined
        ? { status: 'too large' }
        : { status: 'open', title: event.title ?? '', nodes: event.nodes ?? {} }

type CourierEvent =
  | { readonly _tag: 'Frame'; readonly frame: CourierFrame }
  | { readonly _tag: 'Ended'; readonly ended: HomeGatewayCourierEnded }

export type Link = Omit<Socket, 'send'> & {
  readonly openTerminal: (terminalId: string, request: TerminalRequest, sink: TerminalSink) => OpenTerminal
  readonly watchArtifact: (artifactId: string, changed: (change: ArtifactChange) => void) => () => void
  readonly watchSurface: (surface: string, changed: (change: SurfaceChange) => void) => () => void
  readonly openCard: (card: CardOf, sink: CardSink) => OpenCard
  /** Reads what a module keeps under `names`, for as long as the caller does not stop, across dropped connections. */
  readonly readModuleData: (
    module: string,
    names: ReadonlyArray<string>,
    from: DataFrom,
    changed: (data: ModuleData | null) => void,
  ) => () => void
  /** Tells what the home has now of a module, for what this phone kept of it, and null while that may be old. */
  readonly followModule: (module: string, changed: (read: ReadNow | null) => void) => Following
  readonly openChat: (chat: LinkedChat) => () => void
  readonly closeFile: (file: string) => void
}

type LinkedChat = { readonly sessionId: string; readonly end: ChatEnd }

// The credit a phone grants each terminal: four Cloud Relay messages in flight, and always room for a whole screen.
export const terminalCreditBytes = 256 << 10

type Pending = {
  readonly reply: Promise<Reply>
  readonly resolve: (reply: Reply) => void
  readonly reject: (error: Error) => void
}

const phoneAddress = (home: Home): string =>
  `${home.cloud.replace(/^http/, 'ws')}/v1/homes/${home.homeId}/device`

const closedByHome = 4000

const tooOldForHandshake = (homeName: string) =>
  `attn on ${homeName} is too old for this app’s secure connection; update attn on ${homeName} to the latest version`

const closeReason = (
  home: Home,
  url: string,
  event: CloseEvent,
  ready: boolean,
  pairing: boolean,
): string => {
  if (pairing && event.code === 4403)
    return `this pairing code no longer works; show a new one in Settings → Phones on ${home.homeName}`
  switch (event.code) {
    case closedByHome:
      return `${home.homeName} ended this pairing; to use it again, pair from Settings → Phones`
    case 4403:
      return `${home.homeName} no longer allows this phone; pair it again from Settings → Phones`
    case 4400:
      return `the Cloud Relay refused a malformed frame: ${event.reason}`
    case 4401:
      return 'the Cloud Relay refused this phone’s signature'
    default:
      return ready
        ? `the connection to ${home.homeName} dropped (close code ${event.code})`
        : `could not reach ${home.homeName} at ${url} (close code ${event.code})`
  }
}

const openSocket = (
  noiseCrypto: NoiseCrypto,
  home: Home,
  keys: PhoneKeys,
  pairing: Pairing | undefined,
  onEvent: (event: LinkEvent) => void,
  onTerminal: (event: TerminalEvent) => void,
  onArtifact: (event: ArtifactChanged) => void,
  onSurface: (event: SurfaceChanged) => void,
  onModule: (event: HomeGatewayModuleChanged) => void,
  onCourier: (event: CourierEvent) => void,
  onEnd: (reason: string, final: boolean, revoked: boolean) => void,
): Socket => {
  const url = phoneAddress(home)
  const socket = new WebSocket(`${url}?device_sign_pub=${toBase64Url(keys.signPub)}`)
  socket.binaryType = 'arraybuffer'
  let ended = false
  let connId = 0
  let finishHandshake: ((reply: Uint8Array) => Promise<Transport>) | undefined
  let transport: Transport | undefined
  let refusal: string | undefined
  let homeAnswersPing = false
  let homeJoinsParts = false
  let welcomed = false
  let heldParts: Array<Uint8Array> = []
  const pending = new Map<string, Pending>()
  const asks = new Map<string, HomeGatewayAsk>()
  const seeds = new Map<string, HomeGatewaySeed>()
  let deadline: ReturnType<typeof setTimeout> | undefined
  let pongDeadline: ReturnType<typeof setTimeout> | undefined

  const armDeadline = () => {
    clearTimeout(deadline)
    deadline = setTimeout(
      () => end(`${home.homeName} did not answer at ${url} within ${connectTimeoutMs / 1000} s`),
      connectTimeoutMs,
    )
  }
  const heartbeat = setInterval(() => {
    if (pongDeadline !== undefined) return
    const pinged = transport && homeAnswersPing ? home.homeName : `the Cloud Relay for ${home.homeName}`
    pongDeadline = setTimeout(
      () => end(`${pinged}: no answer for ${pongDeadlineMs / 1000} s; reconnecting`),
      pongDeadlineMs,
    )
    if (transport && homeAnswersPing) inOrder(() => sendHomeGateway({ cmd: 'ping' }))
    else socket.send('ping')
  }, pingIntervalMs)
  const answered = () => {
    clearTimeout(pongDeadline)
    pongDeadline = undefined
  }

  const failPending = (reason: string) => {
    for (const request of pending.values()) request.reject(new Error(reason))
    pending.clear()
  }
  const end = (reason: string, revoked = false) => {
    if (ended) return
    ended = true
    clearTimeout(deadline)
    clearTimeout(pongDeadline)
    clearInterval(heartbeat)
    socket.close()
    failPending(refusal ?? reason)
    onEnd(refusal ?? reason, revoked || refusal !== undefined, revoked && refusal === undefined)
  }
  let queue: Promise<void> = Promise.resolve()
  const inOrder = (task: () => Promise<void> | void) => {
    queue = queue.then(async () => {
      if (ended) return
      try {
        await task()
      } catch (error) {
        end(`talking to ${home.homeName} failed: ${error instanceof Error ? error.message : String(error)}`)
      }
    })
  }

  const send = (type: number, payload: Uint8Array) => socket.send(encodeFrame(type, connId, payload))
  const sendHomeGateway = async (message: object) => {
    const bytes = new TextEncoder().encode(JSON.stringify(message))
    for (const frame of homeJoinsParts ? partsOf(bytes) : [bytes]) {
      const sending = transport
      if (!sending) return
      const sealed = await sending.send.encrypt(frame)
      if (ended) return
      send(FrameType.data, sealed)
    }
  }

  const authPayload = (nonce: Uint8Array): Uint8Array => {
    const signature = signChallenge(keys, home.homeId, nonce)
    return pairing ? concatBytes(signature, relayToken(pairing.secret)) : signature
  }

  const handshake = async () => {
    const first: Readonly<Record<string, string>> = pairing
      ? { pairing_id: pairing.pairingId, device_name: keys.name }
      : { profile_id: home.profileId }
    const started = await startHandshake(
      noiseCrypto,
      {
        kind: pairing ? HandshakeKind.pair : HandshakeKind.paired,
        staticPrivate: keys.noiseSecret,
        homeStaticPublic: fromBase64Url(home.homeNoisePub),
        phoneSignPub: keys.signPub,
        ...(pairing ? { qrSecret: pairing.secret } : {}),
      },
      first,
    )
    if (ended) return
    transport = undefined
    heldParts = []
    homeAnswersPing = false
    homeJoinsParts = false
    welcomed = false
    failPending(`the connection to ${home.homeName} started over`)
    asks.clear()
    seeds.clear()
    answered()
    finishHandshake = started.finish
    send(FrameType.data, started.firstFrame)
  }

  const settle = (reply: Reply) => {
    const request = pending.get(reply.request_id)
    pending.delete(reply.request_id)
    request?.resolve(reply)
  }

  const receive = (plaintext: Uint8Array) => {
    if (plaintext[0] !== FrameKind.part) return receiveWhole(plaintext)
    const last = plaintext[1]
    if (last !== 0 && last !== 1) throw new Error(`a part frame of ${plaintext.length} bytes is malformed`)
    heldParts.push(plaintext.subarray(2))
    if (last === 0) return
    const message = concatBytes(...heldParts)
    heldParts = []
    receiveWhole(message)
  }

  const receiveWhole = (message: Uint8Array) => {
    switch (message[0]) {
      case FrameKind.output:
        return onTerminal(decodeOutputFrame(message))
      case FrameKind.courier:
        return onCourier({ _tag: 'Frame', frame: decodeCourierFrame(message) })
      case FrameKind.chatRows:
        return settle(decodeChatRowsFrame(message))
      case FrameKind.fileChunk:
        return settle(decodeFileChunkFrame(message))
      default:
        return receiveMessage(message)
    }
  }

  const receiveMessage = (message: Uint8Array) => {
    const event = decodeHomeGatewayEvent(new TextDecoder().decode(message))
    switch (event?.event) {
      case 'welcome':
        clearTimeout(deadline)
        welcomed = true
        homeAnswersPing = event.api >= homePingApi
        homeJoinsParts = event.api >= homeChatApi
        return onEvent({
          _tag: 'Welcomed',
          api: event.api,
          homeName: event.home_name,
          profileName: event.profile.name,
          ...(event.push_key ? { pushKey: { id: event.push_key.id, key: event.push_key.key } } : {}),
          ...(event.push_prefs ? { pushPrefs: event.push_prefs } : {}),
        })
      case 'terminal_screen':
        return onTerminal({ _tag: 'Screen', screen: event, ansi: fromBase64(event.ansi) })
      case 'terminal_resized':
        return onTerminal({
          _tag: 'Resized',
          terminalId: event.terminal_id,
          cols: event.cols,
          rows: event.rows,
        })
      case 'terminal_ended':
        return onTerminal({ _tag: 'Ended', terminalId: event.terminal_id })
      case 'terminal_error':
        return onTerminal({ _tag: 'Failed', terminalId: event.terminal_id, message: event.message })
      case 'sessions':
        return onEvent({
          _tag: 'Sessions',
          sessions: event.sessions,
          crewBetweenSessions: event.crew_between_sessions ?? [],
          forBots: event.for_bots ?? [],
          board: event.board ?? false,
          queueHoldsAsks: event.queue_holds_asks ?? false,
          queueOrder: event.queue_order ?? null,
          queueFolds: event.queue_fold ?? false,
        })
      case 'refused':
        refusal = `${home.homeName} refused this phone: ${event.message}`
        return
      case 'pong':
        return answered()
      case 'ask':
        asks.set(event.ask.id, event.ask)
        return
      case 'asks':
        for (const id of asks.keys()) if (!event.ids.includes(id)) asks.delete(id)
        return onEvent({ _tag: 'Asks', asks: event.ids.flatMap((id) => asks.get(id) ?? []) })
      case 'garden_seeds':
        for (const seed of event.seeds) seeds.set(seed.id, seed)
        return
      case 'garden': {
        const open = new Set(event.ids)
        for (const id of seeds.keys()) if (!open.has(id)) seeds.delete(id)
        return onEvent({ _tag: 'Garden', seeds: event.ids.flatMap((id) => seeds.get(id) ?? []) })
      }
      case 'seed_changed':
        return onEvent({ _tag: 'SeedChanged', seedId: event.seed_id })
      case 'plan_review_changed':
        return onEvent({ _tag: 'PlanReviewChanged', plan: event.plan })
      case 'chat_drafts':
        return onEvent({ _tag: 'ChatDrafts', drafts: event.drafts })
      case 'chat_draft':
        return onEvent({ _tag: 'ChatDraftChanged', draft: event.draft })
      case 'push_prefs':
        return onEvent({ _tag: 'PushPrefs', pushPrefs: event.push_prefs })
      case 'artifact_changed':
        return onArtifact({
          artifactId: event.artifact_id,
          version: event.version,
          withdrawn: event.withdrawn ?? false,
          receiver: event.receiver ?? false,
        })
      case 'surface_changed':
        return onSurface({ surface: event.surface, change: surfaceChange(event) })
      case 'module_changed':
        return onModule(event)
      case 'courier_ended':
        return onCourier({ _tag: 'Ended', ended: event })
      case 'seed_body_chunk':
      case 'seed_body_mismatch':
      case 'seed_detail':
      case 'seed_error':
      case 'garden_search_result':
      case 'seed_lookup_result':
      case 'seed_result':
      case 'sessions_closed_result':
      case 'submit_result':
      case 'chat_approve_result':
      case 'chat_result':
      case 'chat_rows_result':
      case 'chat_draft_save_result':
      case 'ask_answer_result':
      case 'ask_dismiss_result':
      case 'queue_fold_set_result':
      case 'session_close_result':
      case 'session_reopen_result':
      case 'session_settle_result':
      case 'ask_command_open_result':
      case 'ask_image_chunk':
      case 'ask_image_error':
      case 'chat_picture_chunk':
      case 'chat_picture_error':
      case 'file_opened':
      case 'file_error':
      case 'notebook_result':
      case 'file_comment_result':
      case 'file_comments_result':
      case 'plan_read':
      case 'plan_review_send_result':
      case 'session_files_result':
      case 'share_file_result':
      case 'share_send_result':
      case 'share_discard_result':
      case 'attachment_put_result':
      case 'attachment_discard_result':
      case 'chat_file_bring_result':
      case 'artifact_chunk':
      case 'artifact_error':
      case 'artifact_comment_result':
      case 'surface_action_result':
      case 'module_result':
      case 'crew_start_result':
      case 'pairing_revoke_result':
      case 'push_bell_set_result':
      case 'push_bell_clear_result':
      case 'push_prefs_set_result':
      case 'harness_logo_result':
      case 'chat_models_result':
        return settle(event)
      case 'unserved': {
        const request = pending.get(event.request_id)
        pending.delete(event.request_id)
        return request?.reject(
          new Error(`attn on ${home.homeName} does not serve ${event.cmd}; update attn there`),
        )
      }
      case undefined:
        return
      default:
        return event satisfies never
    }
  }

  const onData = async (payload: Uint8Array) => {
    if (finishHandshake) {
      const finish = finishHandshake
      finishHandshake = undefined
      if (payload.length === 0) return
      const finished = await finish(payload)
      if (ended) return
      transport = finished
      return sendHomeGateway({ cmd: 'hello', api: HOME_GATEWAY_API_VERSION, device_id: keys.id })
    }
    if (!transport) return
    const plaintext = await transport.recv.decrypt(payload)
    if (!ended) receive(plaintext)
  }

  socket.onmessage = (message: MessageEvent) => {
    if (typeof message.data === 'string') {
      if (message.data === 'pong') answered()
      return
    }
    const frame = decodeFrame(new Uint8Array(message.data as ArrayBuffer))
    inOrder(() => {
      switch (frame.type) {
        case FrameType.challenge:
          return send(FrameType.auth, authPayload(frame.payload))
        case FrameType.ready:
          connId = frame.connId
          return
        case FrameType.presence:
          if (frame.payload[0] === 1) {
            armDeadline()
            return handshake()
          }
          clearTimeout(deadline)
          answered()
          finishHandshake = undefined
          transport = undefined
          heldParts = []
          welcomed = false
          failPending(`${home.homeName} went offline`)
          return onEvent({ _tag: 'HomeOffline' })
        case FrameType.data:
          return onData(frame.payload)
      }
    })
  }
  socket.onclose = (event) =>
    inOrder(() => {
      if (event.code === closedByHome && finishHandshake) refusal = tooOldForHandshake(home.homeName)
      end(
        closeReason(home, url, event, connId !== 0, pairing !== undefined),
        event.code === closedByHome || event.code === 4403,
      )
    })
  armDeadline()

  return {
    close: () => {
      ended = true
      clearTimeout(deadline)
      clearTimeout(pongDeadline)
      clearInterval(heartbeat)
      socket.close()
      failPending(`the connection to ${home.homeName} closed`)
    },
    request: (command, requestId = crypto.randomUUID()) => {
      if (ended || !transport || !welcomed)
        return Promise.reject(new Error(`${home.homeName} is not connected`))
      const asked = pending.get(requestId)
      if (asked) return asked.reply
      let settling: Pick<Pending, 'resolve' | 'reject'> | undefined
      const reply = new Promise<Reply>((resolve, reject) => {
        settling = { resolve, reject }
      })
      pending.set(requestId, { reply, ...settling! })
      inOrder(() => sendHomeGateway({ ...command, request_id: requestId }))
      return reply
    },
    send: (message) => {
      if (ended || !transport || !welcomed) return false
      inOrder(() => sendHomeGateway(message))
      return true
    },
  }
}

type Attached = { request: TerminalRequest; readonly sink: TerminalSink }

const olderHome = (homeName: string) =>
  `attn on ${homeName} is too old to open terminals from a phone; update it to the latest attn`

const tooOldForChats = (homeName: string) =>
  `attn on ${homeName} is too old to open chats from a phone; update it to the latest attn`

export const runLink = (
  noiseCrypto: NoiseCrypto,
  home: Home,
  keys: PhoneKeys,
  onEvent: (event: LinkEvent) => void,
  memory?: ModuleMemory,
): Link => {
  let retryMs = firstRetryMs
  let retry: ReturnType<typeof setTimeout> | undefined
  let socket: Socket | undefined
  let closed = false
  let api = 0
  const terminals = new Map<string, Attached>()
  const watching = <Change>(
    minApi: number,
    open: (id: string) => object,
    close: (id: string) => object,
    opensFor: 'the first watcher' | 'each watcher',
  ) => {
    const watched = new Map<string, Set<(change: Change) => void>>()
    const openOne = (id: string) => api >= minApi && socket?.send(open(id))
    return {
      openAll: () => {
        for (const id of watched.keys()) openOne(id)
      },
      tell: (id: string, change: Change) => {
        for (const changed of watched.get(id) ?? []) changed(change)
      },
      clear: () => watched.clear(),
      watch: (id: string, changed: (change: Change) => void) => {
        const watchers = watched.get(id) ?? new Set()
        watched.set(id, watchers)
        watchers.add(changed)
        if (watchers.size === 1 || opensFor === 'each watcher') openOne(id)
        return () => {
          if (!watchers.delete(changed) || watchers.size > 0 || watched.get(id) !== watchers) return
          watched.delete(id)
          if (api >= minApi) socket?.send(close(id))
        }
      },
    }
  }
  const artifacts = watching<ArtifactChange>(
    homeArtifactsApi,
    (id) => ({ cmd: 'artifact_open', artifact_id: id }),
    (id) => ({ cmd: 'artifact_close', artifact_id: id }),
    'the first watcher',
  )
  const surfaces = watching<SurfaceChange>(
    homeSurfacesApi,
    (id) => ({ cmd: 'surface_open', surface: id }),
    (id) => ({ cmd: 'surface_close', surface: id }),
    'each watcher',
  )

  const cards = moduleCards((command) => api >= homeCardsApi && socket?.send(command), memory)
  const chats = new Set<LinkedChat>()
  const connectChat = ({ end }: LinkedChat) => {
    if (api >= homeChatApi && socket) end.connected(socket)
    else if (api > 0) end.unserved(tooOldForChats(home.homeName))
  }
  const disconnectChats = (reason: string) => {
    for (const { end } of chats) end.disconnected(reason)
  }

  const attach = (terminalId: string, attached: Attached) =>
    api >= homeTerminalApi &&
    socket?.send({
      cmd: 'terminal_attach',
      terminal_id: terminalId,
      cols: attached.request.cols,
      rows: attached.request.rows,
      credit: terminalCreditBytes,
    }) &&
    socket.send({ cmd: 'terminal_focus', terminal_id: terminalId })

  const onTerminal = (event: TerminalEvent) => {
    const terminalId = event._tag === 'Screen' ? event.screen.terminal_id : event.terminalId
    const sink = terminals.get(terminalId)?.sink
    if (!sink) return
    switch (event._tag) {
      case 'Output':
        return sink.output(event.data)
      case 'Screen':
        return sink.screen(event.screen, event.ansi)
      case 'Resized':
        return sink.resized(event.cols, event.rows)
      case 'Ended':
        return sink.ended()
      case 'Failed':
        return sink.failed(event.message)
    }
  }

  const attempt = () => {
    socket = openSocket(
      noiseCrypto,
      home,
      keys,
      undefined,
      (event) => {
        if (event._tag === 'HomeOffline') {
          api = 0
          cards.lost()
          disconnectChats(`${home.homeName} went offline`)
        }
        if (event._tag === 'Sessions') {
          const online = new Set(
            [...event.sessions, ...event.forBots].flatMap(({ id, offline }) => (offline ? [] : [id])),
          )
          for (const { sessionId, end } of chats) end.reachable(online.has(sessionId))
        }
        if (event._tag === 'Garden' || event._tag === 'SeedChanged') cards.gardenChanged()
        if (event._tag !== 'Welcomed') return onEvent(event)
        retryMs = firstRetryMs
        api = event.api
        onEvent(event)
        for (const [terminalId, attached] of terminals) {
          if (api < homeTerminalApi) attached.sink.failed(olderHome(home.homeName))
          else attach(terminalId, attached)
        }
        artifacts.openAll()
        surfaces.openAll()
        cards.tellAll()
        for (const chat of chats) connectChat(chat)
      },
      onTerminal,
      ({ artifactId, ...change }) => artifacts.tell(artifactId, change),
      ({ surface, change }) => surfaces.tell(surface, change),
      cards.changed,
      (event) => {
        for (const { end } of chats) {
          if (event._tag === 'Frame') end.received(event.frame)
          else end.ended(event.ended)
        }
      },
      (reason, final, revoked) => {
        api = 0
        if (closed) return
        cards.lost()
        disconnectChats(reason)
        if (final) return onEvent({ _tag: 'Closed', reason, revoked })
        onEvent({ _tag: 'Lost', reason })
        if (closed) return
        retry = setTimeout(attempt, retryMs)
        retryMs = Math.min(retryMs * 2, maxRetryMs)
      },
    )
  }
  attempt()
  return {
    close: () => {
      closed = true
      clearTimeout(retry)
      terminals.clear()
      artifacts.clear()
      surfaces.clear()
      cards.clear()
      socket?.close()
      disconnectChats(`the connection to ${home.homeName} closed`)
      chats.clear()
    },
    request: (command, requestId) => socket!.request(command, requestId),
    closeFile: (file) => void socket?.send({ cmd: 'file_close', file }),
    openChat: (chat) => {
      chats.add(chat)
      connectChat(chat)
      return () => {
        if (chats.delete(chat)) chat.end.closed()
      }
    },
    watchArtifact: artifacts.watch,
    watchSurface: (surface, changed) => {
      const ofCard = cardSurface(surface)
      if (ofCard === null) return surfaces.watch(surface, changed)
      return cards.watchSurface(ofCard, (nodes) =>
        changed(nodes === null ? { status: 'closed' } : { status: 'open', title: '', nodes }),
      )
    },
    openCard: cards.openCard,
    readModuleData: cards.readData,
    followModule: cards.follow,
    openTerminal: (terminalId, request, sink) => {
      const attached: Attached = { request, sink }
      terminals.set(terminalId, attached)
      if (api > 0 && api < homeTerminalApi) sink.failed(olderHome(home.homeName))
      else attach(terminalId, attached)
      const current = () => terminals.get(terminalId) === attached
      return {
        input: (data) =>
          current() && (socket?.send({ cmd: 'terminal_input', terminal_id: terminalId, data }) ?? false),
        grant: (bytes) => {
          if (current()) socket?.send({ cmd: 'terminal_credit', terminal_id: terminalId, bytes })
        },
        resize: (next) => {
          if (!current()) return
          attached.request = next
          socket?.send({ cmd: 'terminal_resize', terminal_id: terminalId, cols: next.cols, rows: next.rows })
        },
        close: () => {
          if (!current()) return
          terminals.delete(terminalId)
          socket?.send({ cmd: 'terminal_detach', terminal_id: terminalId })
        },
      }
    },
  }
}

export const pairWithHome = (
  noiseCrypto: NoiseCrypto,
  home: Home,
  keys: PhoneKeys,
  pairing: Pairing,
): Promise<{ homeName: string; profileName: string }> =>
  new Promise((resolve, reject) => {
    const { close } = openSocket(
      noiseCrypto,
      home,
      keys,
      pairing,
      (event) => {
        if (event._tag === 'Welcomed') {
          close()
          resolve(event)
        } else if (event._tag === 'HomeOffline') {
          close()
          reject(new Error(`${home.homeName} is offline; open attn on it and scan again`))
        }
      },
      () => {},
      () => {},
      () => {},
      () => {},
      () => {},
      (reason) => reject(new Error(reason)),
    )
  })
