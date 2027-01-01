import type { ChatPage, CourierFrame } from '../homeGateway/decode'
import type {
  HomeGatewayChatApprovalChoice,
  HomeGatewayChatStopTarget,
  HomeGatewayCourierEnded,
} from '../homeGateway/generated'
import type { Command, Reply } from '../link'
import { newCourier } from './courier'
import { holdsRows, readPage, waits, type ChatRow, type FoldedRow, type Page } from './rows'
import type { ChatCallAct, ChatCallRow, ChatState } from './rows.generated'
import { applyLoad, extendedBack, repairOf, repaired, shownRows, type Timeline } from './timeline'
import { readTree, type ChatTree } from './tree'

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

type Older = { readonly more: boolean; readonly reading: boolean; readonly failed?: string }

/** The branch that ends at a place, read beside the live one. */
export type Looked = { readonly place: number; readonly rows: ReadonlyArray<ChatRow>; readonly older: Older }

export type ChatView = {
  readonly status: ChatStatus
  readonly conversation?: string
  readonly state?: ChatState
  readonly rows: ReadonlyArray<ChatRow>
  readonly older: Older
  /** Absent until it was read, and in a chat without branches. */
  readonly tree?: ChatTree
  readonly treeFailed?: string
  /** The last branch read since the user looks. It is of an earlier place while the one asked for is on its way. */
  readonly looked?: Looked
  readonly looking?: { readonly place: number; readonly failed?: string }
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

/** Names the agent only when it changes, and leaves the model empty to change the effort of the one it has. */
export type ModelPick = {
  readonly agent?: string
  readonly model: string
  readonly effort?: string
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
  /** Stops one call alone, or lets the agent go on while it runs, as the `can` of its row offers. */
  readonly act: (call: string, act: ChatCallAct, requestId: string) => Promise<void>
  readonly continue: () => Promise<void>
  readonly dismissFailure: (requestId: string, target?: 'run' | 'pick') => Promise<void>
  readonly pickModel: (requestId: string, pick: ModelPick) => Promise<void>
  /** Reads the branch to a place, until the user looks elsewhere or, with null, at the latest place again. */
  readonly look: (place: number | null) => void
  readonly readTree: () => void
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
  /** The place whose branch the row stands in, when it is not in the live one. */
  place: number | undefined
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

  let tree: ChatTree | undefined
  let treeFailed: string | undefined
  let treeWanted = false
  let treeReading: object | undefined
  let treeSeen = { branches: '', idle: false }

  let look: { readonly place: number; reading: object | undefined; failed: string | undefined } | undefined
  let looked: { place: number; rows: ReadonlyArray<ChatRow>; start: number | undefined } | undefined
  let lookOlderWanted = false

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

  const readBranches = async () => {
    if (!home || !treeWanted || treeReading) return
    treeWanted = false
    treeFailed = undefined
    const mine = (treeReading = {})
    let reply: Reply | undefined
    try {
      reply = await request({ cmd: 'chat_tree' })
    } catch {}
    if (treeReading !== mine) return
    treeReading = undefined
    if (reply === undefined) {
      treeWanted = true
      return
    }
    try {
      tree = readTree(pageIn(reply).page)
    } catch (error) {
      treeFailed = reasonOf(error)
    }
    void readBranches()
    changed()
  }
  const refreshTree = () => {
    treeWanted = true
    void readBranches()
  }

  const noticeTree = (fresh: boolean) => {
    if (!held) return
    const { place, branches, status: runs, model } = held.window.state
    if (place === undefined) {
      tree = undefined
      treeSeen = { branches: '', idle: false }
      return
    }
    const seen = { branches: `${place}/${branches}/${model?.harness}`, idle: runs === 'idle' }
    if (fresh || seen.branches !== treeSeen.branches || (seen.idle && !treeSeen.idle)) refreshTree()
    treeSeen = seen
  }

  const readLook = async () => {
    if (!home || !look || look.reading || look.failed !== undefined) return
    const asked = look
    const known = looked?.place === asked.place ? looked : undefined
    if (known?.start === undefined) lookOlderWanted = false
    if (known && !lookOlderWanted) return
    const mine = (asked.reading = {})
    const { place } = asked
    const got = await read({ place, ...(known ? { to: known.start } : {}) })
    if (look !== asked || asked.reading !== mine) return
    asked.reading = undefined
    if (got._tag === 'Lost') return
    if (got._tag === 'Failed') asked.failed = got.reason
    else {
      const { rows, before } = got.page
      looked = { place, rows: known ? [...rows, ...known.rows] : rows, start: before }
      lookOlderWanted = false
    }
    refreshUnfolded()
    changed()
  }

  const rangeOf = (row: FoldedRow) => {
    const from = row._tag === 'work' ? row.from : row.entry
    return { from, to: row.to, work: row.id }
  }

  const readUnfolding = async (row: FoldedRow, unfolding: Unfolding) => {
    if (!home) return
    const mine = (unfolding.reading = {})
    unfolding.readAs = JSON.stringify(row)
    const got = await read({
      ...rangeOf(row),
      ...(unfolding.place === undefined ? {} : { place: unfolding.place }),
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
    const among = (rows: ReadonlyArray<ChatRow>, place: number | undefined) =>
      rows.filter(holdsRows).map((row) => [row.id, { row, place }] as const)
    const folds = new Map([
      ...(looked ? among(looked.rows, looked.place) : []),
      ...among(shownRows(held), undefined),
      ...[...unfoldings.values()].flatMap(({ rows, place }) => among(rows, place)),
    ])
    for (const [id, unfolding] of unfoldings) {
      const found = folds.get(id)
      if (!found) {
        if (!held.missing) unfoldings.delete(id)
        continue
      }
      unfolding.place = found.place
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
    if (treeReading) treeWanted = true
    treeReading = undefined
    if (look) look = { place: look.place, reading: undefined, failed: undefined }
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
    noticeTree(frame.fresh)
    refreshUnfolded()
    void readHistory()
    void readBranches()
    void readLook()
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
        void readBranches()
        void readLook()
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
      ...(tree ? { tree } : {}),
      ...(treeFailed === undefined ? {} : { treeFailed }),
      ...(look && looked
        ? {
            looked: {
              place: looked.place,
              rows: looked.rows,
              older: {
                more: looked.start !== undefined,
                reading: lookOlderWanted && look.failed === undefined,
                ...(looked.place !== look.place || look.failed === undefined ? {} : { failed: look.failed }),
              },
            },
          }
        : {}),
      ...(look && looked?.place !== look.place
        ? { looking: { place: look.place, ...(look.failed === undefined ? {} : { failed: look.failed }) } }
        : {}),
    }),
    readOlder: () => {
      if (look) {
        look.failed = undefined
        lookOlderWanted = looked?.start !== undefined
        void readLook()
        return changed()
      }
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
          place: undefined,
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
    act: (call, act, requestId) =>
      ask({ cmd: act === 'stop' ? 'chat_call_stop' : 'chat_background', call }, requestId),
    continue: () => ask({ cmd: 'chat_continue' }),
    dismissFailure: (requestId, target) =>
      ask({ cmd: 'chat_dismiss_failure', ...(target === undefined ? {} : { target }) }, requestId),
    pickModel: (requestId, pick) => ask({ cmd: 'chat_model', ...pick }, requestId),
    look: (place) => {
      if ((look?.place ?? null) === place) return
      look = place === null ? undefined : { place, reading: undefined, failed: undefined }
      if (!look) looked = undefined
      if (place === 0) looked = { place, rows: [], start: undefined }
      if (look) refreshTree()
      lookOlderWanted = false
      refreshUnfolded()
      void readLook()
      changed()
    },
    readTree: () => {
      refreshTree()
      changed()
    },
  }
}
