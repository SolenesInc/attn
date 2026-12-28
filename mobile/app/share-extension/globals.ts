type Native = {
  readonly randomBytes: (count: number) => Uint8Array
  readonly x25519PublicKey: (privateKey: Uint8Array) => Uint8Array
  readonly x25519SharedSecret: (privateKey: Uint8Array, publicKey: Uint8Array) => Uint8Array
  readonly seal: (key: Uint8Array, nonce: Uint8Array, ad: Uint8Array, plaintext: Uint8Array) => Uint8Array
  readonly open: (key: Uint8Array, nonce: Uint8Array, ad: Uint8Array, sealed: Uint8Array) => Uint8Array
  readonly utf8: (text: string) => Uint8Array
  readonly text: (utf8: Uint8Array) => string
  readonly btoa: (binary: string) => string
  readonly atob: (base64: string) => string
  readonly startTimer: (id: number, ms: number, repeats: boolean) => void
  readonly stopTimer: (id: number) => void
  readonly openSocket: (id: number, url: string) => void
  readonly sendText: (id: number, text: string) => void
  readonly sendBytes: (id: number, bytes: Uint8Array) => void
  readonly closeSocket: (id: number) => void
  readonly readFile: (file: number, offset: number, length: number) => string
  readonly showed: (view: string) => void
  readonly progressed: (sent: number, whole: number) => void
  readonly ended: (outcome: string) => void
  readonly closed: () => void
}

declare global {
  var native: Native
}

const bytesOf = (array: ArrayBufferView) => new Uint8Array(array.buffer, array.byteOffset, array.byteLength)

const timers = new Map<number, { readonly run: () => void; readonly repeats: boolean }>()
let lastId = 0

const timer =
  (repeats: boolean) =>
  (run: () => void, ms = 0) => {
    const id = ++lastId
    timers.set(id, { run, repeats })
    native.startTimer(id, ms, repeats)
    return id
  }

const stopTimer = (id: number | undefined) => {
  if (id !== undefined && timers.delete(id)) native.stopTimer(id)
}

const sockets = new Map<number, PhoneSocket>()

class PhoneSocket {
  binaryType = 'arraybuffer'
  onmessage?: (event: { readonly data: ArrayBuffer | string }) => void
  onclose?: (event: { readonly code: number; readonly reason: string }) => void
  private readonly id = ++lastId

  constructor(url: string) {
    sockets.set(this.id, this)
    native.openSocket(this.id, url)
  }

  send(data: Uint8Array | string) {
    if (typeof data === 'string') native.sendText(this.id, data)
    else native.sendBytes(this.id, data)
  }

  close() {
    native.closeSocket(this.id)
  }
}

const randomUUID = () => {
  const bytes = native.randomBytes(16)
  bytes[6] = (bytes[6]! & 0x0f) | 0x40
  bytes[8] = (bytes[8]! & 0x3f) | 0x80
  const text = Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('')
  return `${text.slice(0, 8)}-${text.slice(8, 12)}-${text.slice(12, 16)}-${text.slice(16, 20)}-${text.slice(20)}`
}

const getRandomValues = <T extends ArrayBufferView>(array: T): T => {
  bytesOf(array).set(native.randomBytes(array.byteLength))
  return array
}

Object.assign(globalThis, {
  WebSocket: PhoneSocket,
  setTimeout: timer(false),
  setInterval: timer(true),
  clearTimeout: stopTimer,
  clearInterval: stopTimer,
  btoa: native.btoa,
  atob: native.atob,
  crypto: { getRandomValues, randomUUID },
  TextEncoder: class {
    encode(text: string) {
      return native.utf8(text)
    }
  },
  TextDecoder: class {
    decode(utf8: Uint8Array) {
      return native.text(utf8)
    }
  },
})

Object.assign(globalThis, {
  timerFired: (id: number) => {
    const fired = timers.get(id)
    if (fired?.repeats === false) timers.delete(id)
    fired?.run()
  },
  socketReceived: (id: number, data: Uint8Array | string) =>
    sockets.get(id)?.onmessage?.({
      data: typeof data === 'string' ? data : (data.buffer as ArrayBuffer),
    }),
  socketClosed: (id: number, code: number, reason: string) => {
    const socket = sockets.get(id)
    sockets.delete(id)
    socket?.onclose?.({ code, reason })
  },
})

export {}
