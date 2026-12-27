import type { ChatPage, CourierFrame } from '../homeGateway/decode'
import type {
  HomeGatewayChatApprovalChoice,
  HomeGatewayChatStopTarget,
  HomeGatewayCourierEnded,
} from '../homeGateway/generated'
import type { Command, Reply } from '../link'
import { newCourier } from './courier'
import { holdsRows, readPage, waits, type ChatRow, type FoldedRow, type Page } from './rows'
import type { ChatCallRow, ChatState } from './rows.generated'
import { applyLoad, extendedBack, repairOf, repaired, shownRows, type Timeline } from './timeline'

export type ChatStatus =
  | { readonly _tag: 'Opening' }
  | { readonly _tag: 'Live' }
  | { readonly _tag: 'Offline'; readonly reason: string }
  | { readonly _tag: 'Away'; readonly reason: string }
  | { readonly _tag: 'Ended'; readonly reason: string }
  | { readonly _tag: 'Failed'; readonly reason: string }
  | { readonly _tag: 'Unserved'; readonly reason: string }

export type Unfolded = {
  readonly rows: ReadonlyArray<ChatRow>
  readonly reading: boolean
  readonly failed?: string
}

export type ChatView = {
  readonly status: ChatStatus
  readonly conversation?: string
  readonly state?: ChatState
  readonly rows: ReadonlyArray<ChatRow>
  readonly older: { readonly more: boolean; readonly reading: boolean; readonly failed?: string }
  readonly unfolded: ReadonlyMap<string, Unfolded>
  readonly waiting: {
    readonly calls: ReadonlyArray<ChatCallRow>
    readonly known: boolean
    readonly failed?: string
  }
}

export type ChatAnswer = {
  readonly choice: `${HomeGatewayChatApprovalChoice}`
  readonly patterns?: ReadonlyArray<string>
  readonly words?: string
}

export type ChatHome = {
  readonly send: (message: Command) => void
  readonly request: (command: Command, requestId?: string) => Promise<Reply>
}

export type ChatEnd = {
  readonly connected: (home: ChatHome) => void
  readonly disconnected: (reason: string) => void
  readonly unserved: (reason: string) => void
  readonly reachable: (reachable: boolean) => void
  readonly received: (frame: CourierFrame) => void
  readonly ended: (ended: HomeGatewayCourierEnded) => void
  readonly closed: () => void
}

export type Chat = {
  readonly sessionId: string
  readonly end: ChatEnd
  readonly view: () => ChatView
  readonly readOlder: () => void
  readonly unfold: (rowId: string) => void
  readonly fold: (rowId: string) => void
  readonly readWaiting: () => void
  readonly reopen: () => void
  readonly answer: (call: string, answer: ChatAnswer) => Promise<void>
  readonly stop: (target: HomeGatewayChatStopTarget, requestId: string) => Promise<void>
  readonly continue: () => Promise<void>
  readonly bringBack: (goBack: number, requestId: string) => Promise<void>
}

// The home answered no. Any other rejection leaves open whether the home took the request.
export class ChatRefused extends Error {}

type Read =
  | { readonly _tag: 'Read'; readonly page: Page }
  | { readonly _tag: 'Failed'; readonly reason: string }
  | { readonly _tag: 'Lost' }

type Unfolding = {
  rows: ReadonlyArray<ChatRow>
  readAs: string | undefined
  reading: object | undefined
  failed: string | undefined
  /** The go-back whose turns the row stands among, when the rows it holds are not in the chat. */
  aside: number | undefined
}

const reasonOf = (error: unknown): string => (error instanceof Error ? error.message : String(error))

const refusalIn = (reply: Reply): string | undefined => {
  switch (reply.event) {
    case 'chat_approve_result':
    case 'chat_result':
      return reply.error
    default:
      return `the home answered with ${reply.event}`
  }
}

const pageIn = (reply: Reply): ChatPage => {
  if (reply.event === 'chat_rows_page') return reply
  throw new Error(reply.event === 'chat_rows_result' ? reply.error : `the home answered with ${reply.event}`)
}

export const newChat = (sessionId: string, changed: () => void): Chat => {
  let home: ChatHome | undefined
  let status: ChatStatus = { _tag: 'Opening' }
  let courier = newCourier()
  let held: Timeline | undefined
  let courierReplaced = false
  let reachable = true
  let triedWhileAway = false

  let reading: object | undefined
  let olderWanted = false
  let readFailed: string | undefined

  const unfoldings = new Map<string, Unfolding>()

  let waitingCalls: ReadonlyArray<ChatCallRow> = []
  let waitingWanted = false
  let waitingReading: object | undefined
  let waitingFailed: string | undefined
  let waitsSeen = ''

  const send = (message: Command) => home?.send({ ...message, session_id: sessionId })
  const request = (command: Command, requestId?: string): Promise<Reply> =>
    home
      ? home.request({ ...command, session_id: sessionId }, requestId)
      : Promise.reject(new Error('this chat’s home is not connected'))

  const read = async (query: object): Promise<Read> => {
    let reply: Reply
    try {
      reply = await request({ cmd: 'chat_rows', ...query })
    } catch {
      return { _tag: 'Lost' }
    }
    try {
      return { _tag: 'Read', page: readPage(pageIn(reply).page) }
    } catch (error) {
      return { _tag: 'Failed', reason: reasonOf(error) }
    }
  }

  const watch = () => {
    const resume = courier.applied()
    status = resume === undefined ? { _tag: 'Opening' } : { _tag: 'Live' }
    send({ cmd: 'chat_watch', courier: courier.id, ...(resume === undefined ? {} : { resume }) })
  }
  const watchAfresh = () => {
    courier = newCourier()
    watch()
  }

  const readHistory = async () => {
    if (!home || !held || reading || readFailed !== undefined) return
    const asked = held
    const repair = repairOf(asked)
    if (!repair && asked.start === undefined) olderWanted = false
    if (!repair && !olderWanted) return
    const mine = (reading = {})
    const got = await read(repair ? { from: repair.from, to: repair.to } : { to: asked.start })
    if (reading !== mine) return
    reading = undefined
    if (got._tag === 'Lost') return
    if (got._tag === 'Failed') readFailed = got.reason
    else if (repair) held = repaired(held, repair, got.page)
    else {
      held = extendedBack(held, asked, got.page)
      olderWanted = false
    }
    refreshUnfolded()
    void readHistory()
    changed()
  }

  const rangeOf = (row: FoldedRow) => {
    if (row._tag === 'went_back') return { from: 1 }
    const from = row._tag === 'work' ? row.from : row.entry
    return { from, to: row.to, work: row.id }
  }

  const readUnfolding = async (row: FoldedRow, unfolding: Unfolding) => {
    if (!home) return
    const mine = (unfolding.reading = {})
    unfolding.readAs = JSON.stringify(row)
    const got = await read({
      ...rangeOf(row),
      ...(unfolding.aside === undefined ? {} : { aside: unfolding.aside }),
    })
    if (unfolding.reading !== mine) return
    unfolding.reading = undefined
    if (got._tag === 'Read') unfolding.rows = got.page.rows
    else unfolding.readAs = undefined
    if (got._tag === 'Failed') unfolding.failed = got.reason
    if (unfoldings.get(row.id) !== unfolding) return
    if (got._tag === 'Read') refreshUnfolded()
    changed()
  }

  const refreshUnfolded = () => {
    if (!held || unfoldings.size === 0) return
    const among = (rows: ReadonlyArray<ChatRow>, aside: number | undefined) =>
      rows
        .filter(holdsRows)
        .map((row) => [row.id, { row, aside: row._tag === 'went_back' ? row.entry : aside }] as const)
    const folds = new Map([
      ...among(shownRows(held), undefined),
      ...[...unfoldings.values()].flatMap(({ rows, aside }) => among(rows, aside)),
    ])
    for (const [id, unfolding] of unfoldings) {
      const found = folds.get(id)
      if (!found) {
        if (!held.missing) unfoldings.delete(id)
        continue
      }
      unfolding.aside = found.aside
      const outdated = unfolding.readAs !== JSON.stringify(found.row)
      if (!unfolding.reading && unfolding.failed === undefined && outdated)
        void readUnfolding(found.row, unfolding)
    }
  }

  const readWaits = async () => {
    if (!home || !waitingWanted || waitingReading) return
    waitingWanted = false
    waitingFailed = undefined
    const mine = (waitingReading = {})
    const got = await read({ waiting: true })
    if (waitingReading !== mine) return
    waitingReading = undefined
    if (got._tag === 'Lost') {
      waitingWanted = true
      return
    }
    if (got._tag === 'Failed') waitingFailed = got.reason
    else waitingCalls = got.page.rows.filter(waits)
    void readWaits()
    changed()
  }
  const refreshWaits = () => {
    waitingWanted = true
    void readWaits()
  }

  const noticeWaits = (fresh: boolean) => {
    if (!held) return
    const { rows, state } = held.window
    const seen = JSON.stringify([
      waitingCalls.length > 0 && state.stopTarget,
      rows.flatMap((row) => (waits(row) ? [row.id] : [])),
      rows.flatMap((row) => ('waiting' in row && row.waiting ? [[row.id, row.waiting]] : [])),
    ])
    if (fresh || seen !== waitsSeen) refreshWaits()
    waitsSeen = seen
  }

  const allWaiting = (): ReadonlyArray<ChatCallRow> => {
    if (!held) return []
    const inWindow = new Set(held.window.rows.map((row) => row.id))
    return [...waitingCalls.filter((call) => !inWindow.has(call.id)), ...held.window.rows.filter(waits)].sort(
      (one, other) => one.entry - other.entry,
    )
  }

  const forgetReads = () => {
    reading = undefined
    readFailed = undefined
    if (waitingReading) waitingWanted = true
    waitingReading = undefined
    for (const unfolding of unfoldings.values()) {
      if (unfolding.reading) unfolding.readAs = undefined
      unfolding.reading = undefined
      unfolding.failed = undefined
    }
  }

  const received = (frame: CourierFrame) => {
    if (!home || frame.courier !== courier.id) return
    const before = held
    try {
      const outcome = courier.receive(frame, (load) => {
        held = applyLoad(held, load)
      })
      if (outcome === 'skipped') return
      if (outcome === 'missed one') return watch()
    } catch (error) {
      home.send({ cmd: 'courier_close', courier: courier.id })
      if (courierReplaced) {
        courier = newCourier()
        status = { _tag: 'Failed', reason: reasonOf(error) }
      } else {
        courierReplaced = true
        watchAfresh()
      }
      return changed()
    }
    home.send({ cmd: 'courier_ack', courier: courier.id, applied: frame.n })
    status = { _tag: 'Live' }
    triedWhileAway = false
    const startedOver = before !== undefined && before.story !== held?.story
    if (startedOver) {
      forgetReads()
      olderWanted = false
      waitingCalls = []
      unfoldings.clear()
    }
    noticeWaits(frame.fresh || startedOver)
    refreshUnfolded()
    void readHistory()
    changed()
  }

  const ask = async (command: Command, requestId?: string) => {
    const refusal = refusalIn(await request(command, requestId))
    if (refusal !== undefined) throw new ChatRefused(refusal)
  }

  return {
    sessionId,
    end: {
      connected: (next) => {
        home = next
        courierReplaced = false
        reachable = true
        triedWhileAway = false
        forgetReads()
        courier.reconnected()
        if (courier.applied() === undefined) watchAfresh()
        else watch()
        if (held) refreshWaits()
        refreshUnfolded()
        void readHistory()
        changed()
      },
      disconnected: (reason) => {
        home = undefined
        forgetReads()
        status = { _tag: 'Offline', reason }
        changed()
      },
      unserved: (reason) => {
        home = undefined
        status = { _tag: 'Unserved', reason }
        changed()
      },
      reachable: (now) => {
        reachable = now
        if (!now || status._tag !== 'Away') return
        watch()
        changed()
      },
      received,
      ended: ({ courier: id, reason, outpost }) => {
        if (!home || id !== courier.id) return
        if (outpost === undefined) status = { _tag: 'Ended', reason }
        else if (reachable && !triedWhileAway) {
          triedWhileAway = true
          watch()
        } else status = { _tag: 'Away', reason }
        changed()
      },
      closed: () => {
        home?.send({ cmd: 'courier_close', courier: courier.id })
        home = undefined
        forgetReads()
      },
    },
    view: () => ({
      status,
      ...(held ? { conversation: held.window.conversation, state: held.window.state } : {}),
      rows: held ? shownRows(held) : [],
      older: {
        more: held?.start !== undefined,
        reading: olderWanted && readFailed === undefined,
        ...(readFailed === undefined ? {} : { failed: readFailed }),
      },
      unfolded: new Map(
        [...unfoldings].map(([id, { rows, reading, failed }]) => [
          id,
          { rows, reading: reading !== undefined, ...(failed === undefined ? {} : { failed }) },
        ]),
      ),
      waiting: {
        calls: allWaiting(),
        known: held !== undefined && !waitingWanted && !waitingReading && waitingFailed === undefined,
        ...(waitingFailed === undefined ? {} : { failed: waitingFailed }),
      },
    }),
    readOlder: () => {
      readFailed = undefined
      olderWanted = held?.start !== undefined
      void readHistory()
      changed()
    },
    unfold: (rowId) => {
      const unfolding = unfoldings.get(rowId)
      if (unfolding) unfolding.failed = undefined
      else
        unfoldings.set(rowId, {
          rows: [],
          readAs: undefined,
          reading: undefined,
          failed: undefined,
          aside: undefined,
        })
      refreshUnfolded()
      changed()
    },
    fold: (rowId) => {
      if (unfoldings.delete(rowId)) changed()
    },
    readWaiting: refreshWaits,
    reopen: () => {
      if (!home || (status._tag !== 'Ended' && status._tag !== 'Failed')) return
      courierReplaced = false
      watchAfresh()
      changed()
    },
    answer: (call, answer) => ask({ cmd: 'chat_approve', call, ...answer }).finally(refreshWaits),
    stop: (target, requestId) => ask({ cmd: 'chat_stop', target }, requestId),
    continue: () => ask({ cmd: 'chat_continue' }),
    bringBack: (goBack, requestId) => ask({ cmd: 'chat_bring_back', go_back: goBack }, requestId),
  }
}
