import { chacha20poly1305 } from '@noble/ciphers/chacha.js'
import { x25519 } from '@noble/curves/ed25519.js'
import { hkdf } from '@noble/hashes/hkdf.js'
import { hmac } from '@noble/hashes/hmac.js'
import { sha256 } from '@noble/hashes/sha2.js'
import { ml_kem768 } from '@noble/post-quantum/ml-kem.js'
import { fromBase64 } from '../bytes'
import { BROUGHT_FILES_FOLDER } from '../goValues.generated'

const text = new TextEncoder()
const join = (...parts: ReadonlyArray<Uint8Array>) => {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0))
  let at = 0
  for (const part of parts) {
    out.set(part, at)
    at += part.length
  }
  return out
}

class Cipher {
  private n = 0n
  constructor(private readonly key: Uint8Array) {}
  private nonce() {
    const nonce = new Uint8Array(12)
    new DataView(nonce.buffer).setBigUint64(4, this.n++, true)
    return nonce
  }
  seal(plaintext: Uint8Array, ad = new Uint8Array(0)) {
    return chacha20poly1305(this.key, this.nonce(), ad).encrypt(plaintext)
  }
  open(ciphertext: Uint8Array, ad = new Uint8Array(0)) {
    return chacha20poly1305(this.key, this.nonce(), ad).decrypt(ciphertext)
  }
}

const kdf = (ck: Uint8Array, ikm: Uint8Array) => {
  const temp = hmac(sha256, ck, ikm)
  const one = hmac(sha256, temp, Uint8Array.of(1))
  const two = hmac(sha256, temp, join(one, Uint8Array.of(2)))
  return [one, two, hmac(sha256, temp, join(two, Uint8Array.of(3)))] as const
}

const homeAnswersHybridPairedHandshake = (homeStatic: Uint8Array, prologue: Uint8Array, msg1: Uint8Array) => {
  let h = sha256(text.encode('Noise_IKpsk2_25519_ChaChaPoly_SHA256'))
  let ck = h
  let k: Cipher | undefined
  const mixHash = (data: Uint8Array) => (h = sha256(join(h, data)))
  const mixKey = (ikm: Uint8Array) => {
    const [nextCk, key] = kdf(ck, ikm)
    ck = nextCk
    k = new Cipher(key)
  }
  const mixKeyAndHash = (ikm: Uint8Array) => {
    const [nextCk, tempH, key] = kdf(ck, ikm)
    ck = nextCk
    mixHash(tempH)
    k = new Cipher(key)
  }
  const decryptAndHash = (data: Uint8Array) => {
    const out = k!.open(data, h)
    mixHash(data)
    return out
  }
  const encryptAndHash = (data: Uint8Array) => {
    const out = k!.seal(data, h)
    mixHash(out)
    return out
  }
  mixHash(prologue)
  mixHash(x25519.getPublicKey(homeStatic))
  const re = msg1.subarray(0, 32)
  mixHash(re)
  mixKey(re)
  mixKey(x25519.getSharedSecret(homeStatic, re))
  const rs = decryptAndHash(msg1.subarray(32, 80))
  mixKey(x25519.getSharedSecret(homeStatic, rs))
  const claim = JSON.parse(new TextDecoder().decode(decryptAndHash(msg1.subarray(80))))
  const ek = Uint8Array.from(atob(claim.mlkem_ek.replaceAll('-', '+').replaceAll('_', '/')), (c) =>
    c.charCodeAt(0),
  )
  const { cipherText, sharedSecret } = ml_kem768.encapsulate(ek)
  const e = x25519.utils.randomSecretKey()
  const ePub = x25519.getPublicKey(e)
  mixHash(ePub)
  mixKey(ePub)
  mixKey(x25519.getSharedSecret(e, re))
  mixKey(x25519.getSharedSecret(e, rs))
  mixKeyAndHash(hkdf(sha256, sharedSecret, undefined, text.encode('attn-cloud/v1 noise psk'), 32))
  const reply = join(cipherText, ePub, encryptAndHash(new Uint8Array(0)))
  const [toHome, toPhone] = kdf(ck, new Uint8Array(0))
  return { reply, recv: new Cipher(toHome), send: new Cipher(toPhone) }
}

export const frame = (type: number, connId: number, payload: Uint8Array = new Uint8Array(0)) => {
  const out = new Uint8Array(6 + payload.length)
  out[0] = 1
  out[1] = type
  new DataView(out.buffer).setUint32(2, connId)
  out.set(payload, 6)
  return out.buffer
}

const imageChunkBytes = 40 << 10
const maxAttachmentBytes = 50 << 20
const chatPictureMaxBytes = 20 << 20
const canonicalUuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/

const bytesStartWith = (bytes: Uint8Array, prefix: ReadonlyArray<number>): boolean =>
  bytes.length >= prefix.length && prefix.every((byte, at) => bytes[at] === byte)

const asciiAt = (bytes: Uint8Array, offset: number, expected: string): boolean => {
  if (bytes.length < offset + expected.length) return false
  for (let i = 0; i < expected.length; i++) if (bytes[offset + i] !== expected.charCodeAt(i)) return false
  return true
}

const isRasterPicture = (mediaType: string): boolean =>
  mediaType === 'image/png' ||
  mediaType === 'image/jpeg' ||
  mediaType === 'image/webp' ||
  mediaType === 'image/gif'

const isBinaryByte = (byte: number): boolean =>
  byte <= 0x08 || byte === 0x0b || (byte >= 0x0e && byte <= 0x1a) || (byte >= 0x1c && byte <= 0x1f)

const sniffMediaType = (bytes: Uint8Array, name: string): string => {
  const sample = bytes.subarray(0, 512)
  if (bytesStartWith(sample, [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])) return 'image/png'
  if (bytesStartWith(sample, [0xff, 0xd8, 0xff])) return 'image/jpeg'
  if (asciiAt(sample, 0, 'GIF87a') || asciiAt(sample, 0, 'GIF89a')) return 'image/gif'
  if (asciiAt(sample, 0, 'RIFF') && asciiAt(sample, 8, 'WEBP')) return 'image/webp'
  if (asciiAt(sample, 0, '%PDF-')) return 'application/pdf'
  const head = new TextDecoder().decode(sample).trimStart()
  if (head.startsWith('<?xml')) return 'text/xml; charset=utf-8'
  if (!sample.some(isBinaryByte)) return 'text/plain; charset=utf-8'
  const lower = name.toLowerCase()
  if (lower.endsWith('.pdf')) return 'application/pdf'
  if (lower.endsWith('.svg')) return 'image/svg+xml'
  return 'application/octet-stream'
}

const readPngDimensions = (bytes: Uint8Array): { readonly width: number; readonly height: number } | null => {
  if (bytes.length < 24 || !bytesStartWith(bytes, [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]))
    return null
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  return { width: view.getUint32(16), height: view.getUint32(20) }
}

const sha256Hex = (bytes: Uint8Array): string =>
  Array.from(sha256(bytes), (byte) => byte.toString(16).padStart(2, '0')).join('')

const stringList = (value: unknown): ReadonlyArray<string> =>
  Array.isArray(value) ? value.filter((item): item is string => typeof item === 'string') : []

const hasAskAttachments = (message: { readonly [field: string]: unknown }): boolean => {
  if (stringList(message.attachments).length > 0) return true
  if (!Array.isArray(message.answers)) return false
  return message.answers.some(
    (item) =>
      typeof item === 'object' &&
      item !== null &&
      stringList((item as { readonly attachments?: unknown }).attachments).length > 0,
  )
}

export type FakeAttachment = {
  readonly id: string
  readonly owner: { readonly kind: 'chat' | 'ask'; readonly id: string }
  readonly name: string
  bytes: Uint8Array
  state: 'staged' | 'ready' | 'committed' | 'discarded'
  mediaType?: string
  width?: number
  height?: number
  broughtPath?: string
}

export type FakeAskAnswer = {
  readonly askId: string
  readonly answers: ReadonlyArray<{ readonly [field: string]: unknown }>
  readonly note?: string
  readonly attachments: ReadonlyArray<string>
}

type Listener = {
  onmessage?: ((event: { data: ArrayBuffer | string }) => void) | undefined
  onclose?: ((event: { code: number }) => void) | undefined
}

export class FakeCloudRelay {
  readonly homeStatic = x25519.utils.randomSecretKey()
  readonly sockets: Array<FakeSocket> = []
  homeOnline = true
  homeAnswersPings = true
  handshake: 'answers' | 'refuses' | 'predates hybrid handshakes' = 'answers'
  homePings = 0
  largestFromPhone = 0
  welcomeApi: number | undefined
  pushKey: { readonly id: string; readonly key: string } | undefined
  onCommand:
    | ((socket: FakeSocket, message: { readonly cmd: string; readonly [field: string]: unknown }) => void)
    | undefined
  readonly images = new Map<string, { mimeType: string; bytes: Uint8Array }>()
  readonly heldImageRequests: Array<() => void> = []
  holdImageReplies = false
  readonly attachments = new Map<string, FakeAttachment>()
  readonly heldAttachmentRequests: Array<() => void> = []
  holdAttachmentReplies = false
  attachmentDiscardError: string | undefined
  chatFileBringError: string | undefined
  answerAsks = false
  readonly askAnswers: Array<FakeAskAnswer> = []
  readonly commands: Array<{ readonly cmd: string; readonly [field: string]: unknown }> = []

  get homeNoisePub() {
    return x25519.getPublicKey(this.homeStatic)
  }

  sessions(socket: FakeSocket, sessions: ReadonlyArray<object>) {
    socket.toPhone({ event: 'sessions', sessions })
  }
}

export class FakeSocket implements Listener {
  binaryType = 'arraybuffer'
  onmessage?: Listener['onmessage']
  onclose?: Listener['onclose']
  closed = false
  private readonly connId = 7
  private readonly signPub: Uint8Array
  private transport: ReturnType<typeof homeAnswersHybridPairedHandshake> | undefined
  private heldParts: ReadonlyArray<Uint8Array> = []

  constructor(
    readonly url: string,
    private readonly cloudRelay: FakeCloudRelay,
  ) {
    const key = new URL(url).searchParams.get('device_sign_pub')!
    this.signPub = Uint8Array.from(atob(key.replaceAll('-', '+').replaceAll('_', '/')), (c) =>
      c.charCodeAt(0),
    )
    this.deliver(frame(1, 0, new Uint8Array(32)))
  }

  private deliver(data: ArrayBuffer | string) {
    queueMicrotask(() => !this.closed && this.onmessage?.({ data }))
  }

  toPhone(message: object) {
    this.toPhoneBytes(text.encode(JSON.stringify(message)))
  }

  toPhoneBytes(message: Uint8Array) {
    this.deliver(frame(5, this.connId, this.transport!.send.seal(message)))
  }

  toPhoneInParts(message: object, ...cuts: ReadonlyArray<number>) {
    const bytes = text.encode(JSON.stringify(message))
    const ends = [...cuts, bytes.length]
    return ends.map(
      (end, i) => () =>
        this.toPhoneBytes(
          join(Uint8Array.of(0x05, i === ends.length - 1 ? 1 : 0), bytes.subarray(ends[i - 1] ?? 0, end)),
        ),
    )
  }

  homeGoesAway() {
    this.transport = undefined
    this.heldParts = []
    this.deliver(frame(8, this.connId, Uint8Array.of(0)))
  }

  homeComesBack() {
    this.deliver(frame(8, this.connId, Uint8Array.of(1)))
  }

  output(terminalId: string, seq: number, data: string) {
    const id = text.encode(terminalId)
    const message = join(Uint8Array.of(1, id.length), id, new Uint8Array(4), text.encode(data))
    new DataView(message.buffer).setUint32(2 + id.length, seq)
    this.toPhoneBytes(message)
  }

  send(data: Uint8Array | string) {
    if (typeof data === 'string') {
      if (data === 'ping') this.deliver('pong')
      return
    }
    const type = data[1]
    const payload = data.subarray(6)
    if (type === 2) {
      this.deliver(frame(3, this.connId))
      this.deliver(frame(8, this.connId, Uint8Array.of(this.cloudRelay.homeOnline ? 1 : 0)))
      return
    }
    if (!this.transport) {
      if (this.cloudRelay.handshake !== 'answers') {
        if (this.cloudRelay.handshake === 'refuses') this.deliver(frame(5, this.connId))
        queueMicrotask(() => this.close(4000))
        return
      }
      this.transport = homeAnswersHybridPairedHandshake(
        this.cloudRelay.homeStatic,
        join(text.encode('attn-cloud/v1 noise\n'), this.signPub),
        payload.subarray(1),
      )
      this.deliver(frame(5, this.connId, this.transport.reply))
      return
    }
    const opened = this.transport.recv.open(payload)
    this.cloudRelay.largestFromPhone = Math.max(this.cloudRelay.largestFromPhone, payload.length)
    if (opened[0] === 0x05) this.heldParts = [...this.heldParts, opened.subarray(2)]
    if (opened[0] === 0x05 && opened[1] === 0) return
    const whole = opened[0] === 0x05 ? join(...this.heldParts) : opened
    this.heldParts = []
    const message = JSON.parse(new TextDecoder().decode(whole))
    this.cloudRelay.commands.push(message)
    if (message.cmd === 'hello') {
      this.toPhone({
        event: 'welcome',
        api: this.cloudRelay.welcomeApi ?? message.api,
        home_name: 'Mac',
        profile: { id: 'p', name: 'personal' },
        ...(this.cloudRelay.pushKey ? { push_key: this.cloudRelay.pushKey } : {}),
      })
      this.cloudRelay.sessions(this, [])
    }
    if (message.cmd === 'ask_image' || message.cmd === 'chat_picture') {
      const reply = () => this.answerImage(message)
      if (this.cloudRelay.holdImageReplies) this.cloudRelay.heldImageRequests.push(reply)
      else reply()
    }
    if (message.cmd === 'attachment_put') this.answerAttachmentPut(message)
    if (message.cmd === 'attachment_discard') this.answerAttachmentDiscard(message)
    if (message.cmd === 'chat_file_bring') this.answerChatFileBring(message)
    if (message.cmd === 'ask_answer' && (this.cloudRelay.answerAsks || hasAskAttachments(message)))
      this.answerAskAnswer(message)
    if (message.cmd === 'ping') {
      this.cloudRelay.homePings++
      if (this.cloudRelay.homeAnswersPings) this.toPhone({ event: 'pong' })
    }
    this.cloudRelay.onCommand?.(this, message)
  }

  private deliverAttachmentReply(response: object) {
    const reply = () => this.toPhone(response)
    if (this.cloudRelay.holdAttachmentReplies) this.cloudRelay.heldAttachmentRequests.push(reply)
    else reply()
  }

  private answerAttachmentPut(message: { readonly [field: string]: unknown }) {
    const request_id = String(message.request_id)
    const fail = (error: string) =>
      this.deliverAttachmentReply({
        event: 'attachment_put_result',
        request_id,
        next_offset: 0,
        error,
      })
    const ownerRaw = message.owner as { readonly kind?: unknown; readonly id?: unknown } | undefined
    if (!ownerRaw || (ownerRaw.kind !== 'chat' && ownerRaw.kind !== 'ask') || typeof ownerRaw.id !== 'string')
      return fail('invalid attachment owner')
    const owner: FakeAttachment['owner'] = { kind: ownerRaw.kind, id: ownerRaw.id }
    const id = String(message.attachment_id)
    if (!canonicalUuid.test(id))
      return fail(`quick capture and attachment IDs must be canonical UUIDs: ${JSON.stringify(id)}`)
    const name = String(message.name)
    const offset = Number(message.offset)
    const isLast = Boolean(message.is_last)
    if (!Number.isInteger(offset) || offset < 0)
      return fail(`offset must be nonnegative, asked for ${offset}`)
    let data: Uint8Array
    try {
      data = fromBase64(String(message.data_base64))
    } catch {
      return fail('invalid file base64')
    }
    const end = offset + data.length
    if (end > maxAttachmentBytes)
      return fail(`the file is larger than ${maxAttachmentBytes >> 20} MiB, the most that a phone can attach`)
    let held = this.cloudRelay.attachments.get(id)
    if (!held) {
      if (offset !== 0) return fail(`next_offset=0, asked for ${offset}`)
      held = { id, owner, name, bytes: new Uint8Array(0), state: 'staged' }
      this.cloudRelay.attachments.set(id, held)
    }
    if (held.owner.kind !== owner.kind || held.owner.id !== owner.id)
      return fail(`attachment ${id} belongs to another owner`)
    if (held.name !== name) return fail(`attachment ${id} already has a different name`)
    if (held.state === 'discarded') return fail(`attachment ${id} was discarded; upload with a new identity`)

    const allHere = held.state !== 'staged'
    if (owner.kind === 'chat' && end > chatPictureMaxBytes) {
      const mediaType = allHere
        ? (held.mediaType ?? '')
        : sniffMediaType(held.bytes.length > 0 ? held.bytes : data, name)
      if (isRasterPicture(mediaType))
        return fail(`chat pictures can be at most ${chatPictureMaxBytes >> 20} MiB`)
    }

    const size = held.bytes.length
    if (offset > size) return fail(`next_offset=${size}, asked for ${offset}`)
    const overlap = Math.min(size - offset, data.length)
    for (let i = 0; i < overlap; i++) {
      if (held.bytes[offset + i] !== data[i])
        return fail(`attachment ${id} conflicting bytes at offset ${offset}`)
    }
    if (allHere) {
      if (data.length > overlap) return fail(`attachment ${id} conflicting bytes at offset ${offset}`)
      return this.deliverAttachmentReply({
        event: 'attachment_put_result',
        request_id,
        next_offset: held.bytes.length,
        bytes: held.bytes.length,
        media_type: held.mediaType,
        ...(held.width !== undefined ? { width: held.width } : {}),
        ...(held.height !== undefined ? { height: held.height } : {}),
      })
    }
    if (data.length > overlap) held.bytes = join(held.bytes, data.subarray(overlap))
    if (!isLast) {
      return this.deliverAttachmentReply({
        event: 'attachment_put_result',
        request_id,
        next_offset: held.bytes.length,
      })
    }
    if (end !== held.bytes.length) return fail(`final chunk ends at ${end}, next_offset=${held.bytes.length}`)
    const mediaType = sniffMediaType(held.bytes, name)
    held.mediaType = mediaType
    if (owner.kind === 'chat' && isRasterPicture(mediaType)) {
      const dims = readPngDimensions(held.bytes)
      if (dims) {
        held.width = dims.width
        held.height = dims.height
      }
    }
    held.state = 'ready'
    return this.deliverAttachmentReply({
      event: 'attachment_put_result',
      request_id,
      next_offset: held.bytes.length,
      bytes: held.bytes.length,
      media_type: held.mediaType,
      ...(held.width !== undefined ? { width: held.width } : {}),
      ...(held.height !== undefined ? { height: held.height } : {}),
    })
  }

  private answerAttachmentDiscard(message: { readonly [field: string]: unknown }) {
    const request_id = String(message.request_id)
    if (this.cloudRelay.attachmentDiscardError !== undefined) {
      return this.deliverAttachmentReply({
        event: 'attachment_discard_result',
        request_id,
        error: this.cloudRelay.attachmentDiscardError,
      })
    }
    const id = String(message.attachment_id)
    if (!canonicalUuid.test(id)) {
      return this.deliverAttachmentReply({
        event: 'attachment_discard_result',
        request_id,
        error: `quick capture and attachment IDs must be canonical UUIDs: ${JSON.stringify(id)}`,
      })
    }
    const held = this.cloudRelay.attachments.get(id)
    if (!held) return this.deliverAttachmentReply({ event: 'attachment_discard_result', request_id })
    if (held.state === 'committed') {
      return this.deliverAttachmentReply({
        event: 'attachment_discard_result',
        request_id,
        error: `attachment ${id} was already sent and cannot be removed`,
      })
    }
    held.state = 'discarded'
    held.bytes = new Uint8Array(0)
    return this.deliverAttachmentReply({ event: 'attachment_discard_result', request_id })
  }

  private answerChatFileBring(message: { readonly [field: string]: unknown }) {
    const request_id = String(message.request_id)
    const fail = (error: string) =>
      this.deliverAttachmentReply({ event: 'chat_file_bring_result', request_id, error })
    if (this.cloudRelay.chatFileBringError !== undefined) return fail(this.cloudRelay.chatFileBringError)
    const sessionId = String(message.session_id)
    const id = String(message.attachment_id)
    if (!canonicalUuid.test(id))
      return fail(`quick capture and attachment IDs must be canonical UUIDs: ${JSON.stringify(id)}`)
    const held = this.cloudRelay.attachments.get(id)
    if (!held || held.state === 'staged' || held.state === 'discarded')
      return fail(`attachment ${id} is not finalized`)
    if (held.owner.kind !== 'chat' || held.owner.id !== sessionId)
      return fail(`attachment ${id} does not belong to chat ${sessionId}`)
    if (held.state === 'committed') return fail(`attachment ${id} was already sent and cannot be brought`)
    if (held.mediaType !== undefined && isRasterPicture(held.mediaType))
      return fail(`attachment ${id} is a chat picture and cannot be brought as a file`)
    held.broughtPath ??= `/home/attn/.attn/${BROUGHT_FILES_FOLDER}/p/${sha256Hex(held.bytes)}/${held.name}`
    return this.deliverAttachmentReply({
      event: 'chat_file_bring_result',
      request_id,
      path: held.broughtPath,
    })
  }

  private answerAskAnswer(message: { readonly [field: string]: unknown }) {
    const request_id = String(message.request_id)
    const ask_id = String(message.ask_id)
    const answers = Array.isArray(message.answers)
      ? (message.answers as ReadonlyArray<{ readonly [field: string]: unknown }>)
      : []
    const noteAttachments = stringList(message.attachments)
    const referenced = [...noteAttachments, ...answers.flatMap((answer) => stringList(answer.attachments))]
    for (const id of referenced) {
      const held = this.cloudRelay.attachments.get(id)
      if (!held || held.state !== 'ready') {
        return this.toPhone({
          event: 'ask_answer_result',
          request_id,
          ask_id,
          error: `attachment ${id} is not finalized`,
        })
      }
      if (held.owner.kind !== 'ask' || held.owner.id !== ask_id) {
        return this.toPhone({
          event: 'ask_answer_result',
          request_id,
          ask_id,
          error: `attachment ${id} does not belong to ask ${ask_id}`,
        })
      }
    }
    for (const id of referenced) this.cloudRelay.attachments.get(id)!.state = 'committed'
    this.cloudRelay.askAnswers.push({
      askId: ask_id,
      answers,
      ...(typeof message.note === 'string' ? { note: message.note } : {}),
      attachments: noteAttachments,
    })
    return this.toPhone({ event: 'ask_answer_result', request_id, ask_id })
  }

  private answerImage(
    message: { request_id: string; offset: number } & (
      | { cmd: 'ask_image'; ask_id: string; src: string }
      | { cmd: 'chat_picture'; session_id: string; picture_id: string }
    ),
  ) {
    const [owner, name] =
      message.cmd === 'ask_image' ? [message.ask_id, message.src] : [message.session_id, message.picture_id]
    const image = this.cloudRelay.images.get(`${owner}\n${name}`)
    if (!image) {
      this.toPhone({
        event: `${message.cmd}_error`,
        request_id: message.request_id,
        message: `no copy of ${name}`,
      })
      return
    }
    const chunk = image.bytes.subarray(message.offset, message.offset + imageChunkBytes)
    this.toPhone({
      event: `${message.cmd}_chunk`,
      request_id: message.request_id,
      offset: message.offset,
      size: image.bytes.length,
      mime_type: image.mimeType,
      data_base64: btoa(String.fromCharCode(...chunk)),
    })
  }

  close(code = 1000) {
    if (this.closed) return
    this.closed = true
    queueMicrotask(() => this.onclose?.({ code }))
  }
}

export const socketsOf = (cloudRelay: FakeCloudRelay) =>
  class extends FakeSocket {
    constructor(url: string) {
      super(url, cloudRelay)
      cloudRelay.sockets.push(this)
    }
  }
