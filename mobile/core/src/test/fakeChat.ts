import { constants, deflateRawSync } from 'node:zlib'
import type { FakeCloudRelay, FakeSocket } from './fakeCloudRelay'

type Row = { readonly _tag: string; readonly id: string; readonly entry?: number; readonly to?: number }
type Query = {
  readonly from?: number
  readonly to?: number
  readonly work?: string
  readonly place?: number
  readonly waiting?: boolean
}

const text = new TextEncoder()

const withId = (kind: number, id: string, rest: Uint8Array) =>
  Uint8Array.of(kind, id.length, ...text.encode(id), ...rest)

const dictionaryBytes = 8 << 10

const lastEntry = (row: Row) => row.to ?? row.entry ?? 0
const endsRun = (row: Row) => row._tag === 'turn' || row._tag === 'end'

// A home's side of one chat: its courier deflates each load as internal/courier does, a raw DEFLATE stream that every
// load ends in a sync flush, and its chat_rows answers from `log` as the daemon's timeline does, a whole run at
// a time.
export class FakeChat {
  log: ReadonlyArray<Row> = []
  readonly folds = new Map<string, ReadonlyArray<object>>()
  /** The branch to each place that is not in the live one. */
  readonly branches = new Map<number, ReadonlyArray<Row>>()
  places: ReadonlyArray<object> = []
  waiting: ReadonlyArray<object> = []
  holdPages = false
  readonly heldPages: Array<() => void> = []
  private sent = new Uint8Array(0)
  private n = 0

  constructor(
    private readonly cloudRelay: FakeCloudRelay,
    readonly sessionId: string,
    private readonly runsInAPage = 1,
  ) {}

  private commands(cmd: string) {
    return this.cloudRelay.commands.filter(
      (command) => command.cmd === cmd && command['session_id'] === this.sessionId,
    )
  }

  get socket(): FakeSocket {
    return this.cloudRelay.sockets.at(-1)!
  }
  get watches() {
    return this.commands('chat_watch').map(({ courier, resume }) => ({ courier: String(courier), resume }))
  }
  get courier() {
    return this.watches.at(-1)!.courier
  }
  get acks() {
    const mine = new Set<unknown>(this.watches.map((watch) => watch.courier))
    return this.cloudRelay.commands
      .filter((command) => command.cmd === 'courier_ack' && mine.has(command['courier']))
      .map(({ courier, applied }) => ({ courier, applied }))
  }
  get reads(): ReadonlyArray<Query> {
    const asked = new Set(['from', 'to', 'work', 'waiting', 'place'])
    return this.commands('chat_rows').map((command) =>
      Object.fromEntries(Object.entries(command).filter(([field]) => asked.has(field))),
    )
  }

  next(load: unknown): Uint8Array {
    const bytes = text.encode(JSON.stringify(load))
    const fresh = this.n === 0
    const deflated = deflateRawSync(bytes, {
      finishFlush: constants.Z_SYNC_FLUSH,
      ...(fresh ? {} : { dictionary: this.sent }),
    })
    this.sent = new Uint8Array(Buffer.concat([this.sent, bytes]).subarray(-dictionaryBytes))
    this.n++
    const header = new Uint8Array(5)
    new DataView(header.buffer).setUint32(0, this.n)
    header[4] = fresh ? 1 : 0
    return withId(0x03, this.courier, Uint8Array.of(...header, ...deflated))
  }
  startsAfresh() {
    this.n = 0
    this.sent = new Uint8Array(0)
  }
  shows(timeline: object) {
    this.socket.toPhoneBytes(this.next([{ _tag: 'timeline', timeline }]))
  }
  changes(...ops: ReadonlyArray<unknown>) {
    this.socket.toPhoneBytes(this.next([{ _tag: 'change', ops }]))
  }
  ends(reason: string, outpost?: string) {
    this.socket.toPhone({
      event: 'courier_ended',
      courier: this.courier,
      reason,
      ...(outpost === undefined ? {} : { outpost }),
    })
  }

  answers(socket: FakeSocket, message: Query & { readonly cmd: string; readonly [field: string]: unknown }) {
    if (message['session_id'] !== this.sessionId) return
    if (message.cmd !== 'chat_rows' && message.cmd !== 'chat_tree') return
    const held = message.cmd === 'chat_tree' ? { places: this.places } : this.page(message)
    const page = deflateRawSync(text.encode(JSON.stringify(held)))
    const reply = () => socket.toPhoneBytes(withId(0x04, String(message['request_id']), page))
    if (this.holdPages) this.heldPages.push(reply)
    else reply()
  }

  private page({ from, to = Infinity, work, waiting, place }: Query): object {
    if (waiting) return { rows: this.waiting }
    if (work !== undefined) return { rows: this.folds.get(work) ?? [] }
    const log = place === undefined ? this.log : (this.branches.get(place) ?? [])
    const through = log.filter((row) => lastEntry(row) <= to)
    if (from !== undefined) return { rows: through.filter((row) => lastEntry(row) >= from) }
    const ends = through.slice(0, -1).flatMap((row) => (endsRun(row) ? [lastEntry(row)] : []))
    const before = ends.at(-this.runsInAPage)
    return before === undefined
      ? { rows: through }
      : { rows: through.filter((row) => lastEntry(row) > before), before }
  }
}
