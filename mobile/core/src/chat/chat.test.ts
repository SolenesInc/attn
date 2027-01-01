import { readFileSync } from 'node:fs'
import { ed25519, x25519 } from '@noble/curves/ed25519.js'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { toBase64Url } from '../bytes'
import { runLink, type Link } from '../link'
import type { PhoneKeys } from '../phoneKeys'
import { FakeChat } from '../test/fakeChat'
import { FakeCloudRelay, socketsOf } from '../test/fakeCloudRelay'
import goFrames from '../test/goChatFrames.json'
import * as nobleCrypto from '../test/nobleCrypto'
import { ChatRefused, newChat, type Chat } from './chat'
import type { ChatRow } from './rows'

let cloudRelay: FakeCloudRelay
let link: Link

const signSecret = ed25519.utils.randomSecretKey()
const keys: PhoneKeys = {
  signSecret,
  signPub: ed25519.getPublicKey(signSecret),
  noiseSecret: x25519.utils.randomSecretKey(),
  id: 'device',
  name: 'Test iPhone',
}

const delivered = () => vi.advanceTimersByTimeAsync(1)
const reconnected = () => vi.advanceTimersByTimeAsync(100)

const connect = async () => {
  link = runLink(
    nobleCrypto,
    {
      cloud: 'https://cloud.example',
      homeId: 'home',
      homeNoisePub: toBase64Url(cloudRelay.homeNoisePub),
      homeName: 'Mac',
      profileId: 'p',
    },
    keys,
    () => {},
  )
  await delivered()
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval'] })
  cloudRelay = new FakeCloudRelay()
  vi.stubGlobal('WebSocket', socketsOf(cloudRelay))
})

afterEach(() => {
  link.close()
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

const homeWith = (...chats: ReadonlyArray<FakeChat>) => {
  cloudRelay.onCommand = (socket, message) => {
    for (const chat of chats) chat.answers(socket, message)
  }
}

const open = async (runsInAPage = 1) => {
  const home = new FakeChat(cloudRelay, 's', runsInAPage)
  homeWith(home)
  await connect()
  const chat = newChat('s', () => {})
  const close = link.openChat(chat)
  await delivered()
  return { home, chat, close }
}

const user = (entry: number) => ({ _tag: 'user', entry, id: `u${entry}`, text: 'go' })
const says = (entry: number, text = 'said') => ({ _tag: 'assistant', entry, id: `m${entry}`, text })
const work = (from: number, to: number) => ({
  _tag: 'work',
  from,
  to,
  id: `w${from}`,
  calls: { read: to - from + 1 },
  files: 0,
})
const turn = (entry: number) => ({ _tag: 'turn', entry, id: `end${entry}` })
const asks = (entry: number) => ({
  _tag: 'call',
  entry,
  id: `c${entry}`,
  kind: 'execute',
  name: 'sh',
  status: 'running',
  approval: { state: 'waiting' },
})

const idle = { status: 'idle', model: { harness: 'claude' } }
const working = (entry: number) => ({
  ...idle,
  status: 'working',
  stopTarget: { conversation: 'one', entry },
})
const timeline = (
  rows: ReadonlyArray<object>,
  before?: number,
  state: object = idle,
  conversation = 'one',
) => ({
  conversation,
  rows,
  state,
  ...(before === undefined ? {} : { before }),
})

const session = ({ offline }: { offline: boolean }) => ({
  id: 's',
  agent: 'claude',
  kind: 'chat',
  title: 'a chat',
  state: 'idle',
  offline,
})

const name = (row: ChatRow) =>
  row._tag === 'work' ? `work ${row.from}-${row.to}` : `${row._tag} ${row.entry}`
const shown = (chat: Chat) => chat.view().rows.map(name)
const applied = (home: FakeChat) => home.acks.map((ack) => ack.applied)
const upTo = (n: number) => Array.from({ length: n }, (_, i) => i + 1)

describe('a chat the phone follows', () => {
  const corpus: {
    runs: ReadonlyArray<{
      id: string
      first: object
      changes: ReadonlyArray<ReadonlyArray<unknown>>
      end: Timeline
    }>
  } = JSON.parse(
    readFileSync(
      new URL('../../../../native/crates/attn-app/tests/fixtures/chat/go-changes.json', import.meta.url),
      'utf8',
    ),
  )
  type Timeline = { conversation: string; rows: ReadonlyArray<object>; state: object }

  it.each(corpus.runs)('ends as Go’s timeline does: $id', async ({ first, changes, end }) => {
    const { home, chat } = await open()
    home.holdPages = true
    home.shows(first)
    for (const ops of changes) home.changes(...ops)
    await delivered()

    const view = chat.view()
    expect(view.status).toEqual({ _tag: 'Live' })
    expect(view.rows.slice(view.rows.length - end.rows.length)).toEqual(end.rows)
    expect(view.state).toEqual(end.state)
    expect(view.conversation).toBe(end.conversation)
    expect(applied(home)).toEqual(upTo(changes.length + 1))
  })

  const asSentTo = (id: string, base64: string) => {
    const frame = Uint8Array.from(atob(base64), (c) => c.charCodeAt(0))
    return Uint8Array.of(
      frame[0]!,
      id.length,
      ...new TextEncoder().encode(id),
      ...frame.subarray(2 + frame[1]!),
    )
  }

  it('reads the frames and pages a home sent', async () => {
    const { home, chat } = await open()
    for (const frame of goFrames.pages.frames) home.socket.toPhoneBytes(asSentTo(home.courier, frame))
    await delivered()

    expect(shown(chat)).toEqual(['user 1', 'work 2-3', 'assistant 4', 'turn 5'])
    expect(chat.view().state).toMatchObject({ status: 'idle', tokens: 15 })
    expect(applied(home)).toEqual(upTo(6))

    const calls = goFrames.pages.rows.at(-1)!
    cloudRelay.onCommand = (socket, message) =>
      message.cmd === 'chat_rows' &&
      socket.toPhoneBytes(asSentTo(String(message['request_id']), calls.base64))
    chat.unfold('w2')
    await delivered()
    expect(chat.view().unfolded.get('w2')).toEqual({ rows: calls.page.rows, reading: false })
  })

  it('resumes on the next connection where its last one stopped', async () => {
    const { home, chat } = await open()
    const [first, ...missed] = goFrames.resumed.frames
    home.socket.toPhoneBytes(asSentTo(home.courier, first!))
    await delivered()
    home.socket.close()
    await delivered()
    expect(chat.view().status).toMatchObject({ _tag: 'Offline' })
    await reconnected()

    const [opened, resumed] = home.watches
    expect(resumed).toEqual({ courier: opened!.courier, resume: 1 })
    for (const frame of missed) home.socket.toPhoneBytes(asSentTo(home.courier, frame))
    await delivered()
    expect(shown(chat)).toEqual(['user 1', 'assistant 2', 'turn 3'])
    expect(applied(home)).toEqual(upTo(4))
  })

  it('takes a batch once when the home, whose ack was lost, sends it again', async () => {
    const { home, chat } = await open()
    home.shows(timeline([user(1), says(2, 'on')], undefined, working(1)))
    const grew = home.next([{ _tag: 'change', ops: [['a', ['rows', 1, 'text'], 'ce']] }])
    home.socket.toPhoneBytes(grew)
    await delivered()
    home.socket.close()
    await reconnected()

    home.socket.toPhoneBytes(grew)
    home.changes(['a', ['rows', 1, 'text'], ' more'])
    await delivered()

    expect(chat.view().rows.at(-1)).toMatchObject({ text: 'once more' })
    expect(applied(home)).toEqual([1, 2, 3])
  })

  it('asks for the batch it missed and acks nothing past it until it comes', async () => {
    const { home, chat } = await open()
    home.shows(timeline([user(1)], undefined, working(1)))
    const [second, third, fourth] = [2, 3, 4].map((entry) =>
      home.next([{ _tag: 'change', ops: [['p', ['rows'], entry - 1, 0, [says(entry)]]] }]),
    )
    home.socket.toPhoneBytes(third!)
    home.socket.toPhoneBytes(fourth!)
    await delivered()
    expect(applied(home)).toEqual([1])
    expect(home.watches.slice(1)).toEqual([{ courier: home.courier, resume: 1 }])

    for (const again of [second, third, fourth]) home.socket.toPhoneBytes(again!)
    await delivered()
    expect(applied(home)).toEqual([1, 2, 3, 4])
    expect(shown(chat)).toEqual(['user 1', 'assistant 2', 'assistant 3', 'assistant 4'])
  })

  it('starts a new courier when a batch is corrupt, and stops at a second one until the chat is opened again', async () => {
    const { home, chat } = await open()
    home.shows(timeline([user(1)]))
    home.changes(['s', ['state', 'status'], 'working'], ['a', ['rows', 7, 'text'], 'x'])
    await delivered()

    const [first, second] = home.watches
    expect(applied(home)).toEqual([1])
    expect(cloudRelay.commands).toContainEqual({ cmd: 'courier_close', courier: first!.courier })
    expect(second!.courier).not.toBe(first!.courier)
    expect(second!.resume).toBeUndefined()
    expect(shown(chat)).toEqual(['user 1'])
    expect(chat.view().state?.status).toBe('idle')

    home.startsAfresh()
    const unreadable = home.next([])
    unreadable.fill(0xff, 2 + home.courier.length + 5)
    home.socket.toPhoneBytes(unreadable)
    await delivered()
    expect(chat.view().status).toMatchObject({ _tag: 'Failed' })
    expect(shown(chat)).toEqual(['user 1'])
    expect(home.watches).toHaveLength(2)

    chat.reopen()
    await delivered()
    home.startsAfresh()
    home.shows(timeline([user(1), says(2)]))
    await delivered()
    expect(chat.view().status).toEqual({ _tag: 'Live' })
    expect(shown(chat)).toEqual(['user 1', 'assistant 2'])
    expect(applied(home)).toEqual([1, 1])
  })

  it('starts over from a fresh timeline when the home let its courier go', async () => {
    const { home, chat } = await open()
    home.shows(timeline([user(1)]))
    home.changes(['p', ['rows'], 1, 0, [says(2)]])
    await delivered()
    home.socket.close()
    await reconnected()

    home.startsAfresh()
    home.shows(timeline([user(1), says(2), turn(3)]))
    home.changes(['p', ['rows'], 3, 0, [user(4)]])
    await delivered()

    expect(shown(chat)).toEqual(['user 1', 'assistant 2', 'turn 3', 'user 4'])
    expect(applied(home)).toEqual([1, 2, 1, 2])
  })

  it('reads a chat between a terminal’s output, whole or in parts', async () => {
    const { home, chat } = await open()
    const printed: Array<string> = []
    link.openTerminal(
      't',
      { cols: 80, rows: 24 },
      {
        screen: () => {},
        output: (data) => printed.push(new TextDecoder().decode(data)),
        resized: () => {},
        ended: () => {},
        failed: () => {},
      },
    )
    const batch = home.next([{ _tag: 'timeline', timeline: timeline([user(1)]) }])
    home.socket.output('t', 1, 'before ')
    home.socket.toPhoneBytes(Uint8Array.of(0x05, 0, ...batch.subarray(0, 50)))
    home.socket.toPhoneBytes(Uint8Array.of(0x05, 1, ...batch.subarray(50)))
    home.socket.output('t', 2, 'after')
    home.changes(['p', ['rows'], 1, 0, [says(2)]])
    await delivered()

    expect(printed.join('')).toBe('before after')
    expect(shown(chat)).toEqual(['user 1', 'assistant 2'])
    expect(applied(home)).toEqual([1, 2])
  })

  it('keeps showing a chat on another machine that went away, and follows it again when it is back', async () => {
    const { home, chat } = await open()
    home.shows(timeline([user(1)]))
    cloudRelay.sessions(home.socket, [session({ offline: true })])
    home.ends('oma is away', 'oma')
    await delivered()
    expect(chat.view().status).toEqual({ _tag: 'Away', reason: 'oma is away' })
    expect(shown(chat)).toEqual(['user 1'])

    cloudRelay.sessions(home.socket, [session({ offline: false })])
    await delivered()
    expect(home.watches.at(-1)).toEqual({ courier: home.courier, resume: 1 })
  })

  it('says that a home before API 35 is too old, and asks it for nothing', async () => {
    cloudRelay.welcomeApi = 34
    const { home, chat } = await open()
    expect(chat.view().status).toEqual({
      _tag: 'Unserved',
      reason: 'attn on Mac is too old to open chats from a phone; update it to the latest attn',
    })
    expect(home.watches).toEqual([])
  })
})

describe('the history of a chat the phone follows', () => {
  const log = [user(1), says(2), turn(3), user(4), work(5, 6), says(7), turn(8), user(9), says(10), turn(11)]

  it('reads no history on opening, then a page each time the screen asks, back to the start', async () => {
    const { home, chat } = await open()
    home.log = log
    home.shows(timeline(log.slice(7), 8))
    await delivered()
    expect(home.reads).toEqual([{ waiting: true }])
    expect(chat.view().older).toEqual({ more: true, reading: false })

    chat.readOlder()
    await delivered()
    expect(home.reads.slice(1)).toEqual([{ to: 8 }])
    expect(shown(chat)).toEqual(log.slice(3).map((row) => name(row as ChatRow)))

    chat.readOlder()
    await delivered()
    chat.readOlder()
    await delivered()
    expect(home.reads.slice(1)).toEqual([{ to: 8 }, { to: 3 }])
    expect(shown(chat)).toEqual(log.map((row) => name(row as ChatRow)))
    expect(chat.view().older).toEqual({ more: false, reading: false })
  })

  it('shows a finished turn once when the window let go of its start while it ran', async () => {
    const { home, chat } = await open()
    home.shows(timeline([user(1), says(2, 'looking'), says(3, 'still')], undefined, working(1)))
    await delivered()
    home.changes(['p', ['rows'], 0, 2, []], ['s', ['before'], 2], ['p', ['rows'], 1, 0, [says(4, 'answer')]])
    await delivered()
    expect(shown(chat)).toEqual(['user 1', 'assistant 2', 'assistant 3', 'assistant 4'])
    expect(home.reads).toEqual([{ waiting: true }])

    home.log = [user(1), says(2, 'looking'), says(3, 'still'), says(4, 'answer'), turn(5)]
    home.changes(
      ['p', ['rows'], 2, 0, [turn(5), user(6)]],
      ['s', ['state', 'stopTarget'], { conversation: 'one', entry: 6 }],
    )
    await delivered()
    expect(home.reads.slice(1)).toEqual([{ from: 1, to: 2 }])
    expect(shown(chat)).toEqual(['user 1', 'assistant 2', 'assistant 3', 'assistant 4', 'turn 5', 'user 6'])
  })

  it('reads what it missed when a resume finds the window has moved past what it held', async () => {
    const { home, chat } = await open()
    home.shows(timeline([user(1), says(2)], undefined, working(1)))
    await delivered()
    home.socket.close()
    await reconnected()

    home.log = log
    home.startsAfresh()
    home.shows(timeline(log.slice(7), 8))
    await delivered()

    expect(home.reads.filter((read) => !read.waiting)).toEqual([{ from: 1, to: 8 }])
    expect(shown(chat)).toEqual(log.map((row) => name(row as ChatRow)))
  })

  it('reads the entries of a fold that the window cut', async () => {
    const { home, chat } = await open()
    home.shows(timeline([user(1), work(2, 5), says(6), turn(7)]))
    await delivered()
    home.log = [user(1), work(2, 3)]
    home.changes(['s', ['rows'], [work(4, 5), says(6), turn(7), user(8)]], ['s', ['before'], 3])
    await delivered()
    expect(home.reads.slice(1)).toEqual([{ from: 2, to: 3 }])
    expect(shown(chat)).toEqual(['user 1', 'work 2-3', 'work 4-5', 'assistant 6', 'turn 7', 'user 8'])
  })

  it('drops a page of a conversation that has been replaced, and one asked on a lost connection', async () => {
    const { home, chat } = await open()
    home.log = log
    home.holdPages = true
    home.shows(timeline(log.slice(7), 8))
    chat.readOlder()
    await delivered()
    chat.readOlder()
    await delivered()
    home.changes(['s', ['conversation'], 'two'], ['s', ['rows'], [user(1)]], ['d', ['before']])
    await delivered()
    for (const answer of home.heldPages.splice(0)) answer()
    await delivered()
    expect(shown(chat)).toEqual(['user 1'])
    expect(chat.view().older).toEqual({ more: false, reading: false })
  })

  it('asks again on the next connection for a page the last one never brought', async () => {
    const { home, chat } = await open()
    home.log = log
    home.shows(timeline(log.slice(7), 8))
    await delivered()
    home.holdPages = true
    chat.readOlder()
    await delivered()
    home.socket.homeGoesAway()
    await delivered()
    expect(chat.view().status).toEqual({ _tag: 'Offline', reason: 'Mac went offline' })

    home.holdPages = false
    home.socket.homeComesBack()
    await delivered()
    expect(home.watches).toHaveLength(2)
    expect(shown(chat)).toEqual(log.slice(3).map((row) => name(row as ChatRow)))
  })

  it('reads a fold again as it grows, and drops it with its row', async () => {
    const { home, chat } = await open()
    home.shows(timeline([user(1), work(2, 3)], undefined, working(1)))
    await delivered()
    home.folds.set('w2', [says(2), says(3)])
    chat.unfold('w2')
    await delivered()
    expect(home.reads.at(-1)).toEqual({ from: 2, to: 3, work: 'w2' })
    expect(chat.view().unfolded.get('w2')?.rows.map(name)).toEqual(['assistant 2', 'assistant 3'])

    home.folds.set('w2', [says(2), says(3), says(4)])
    home.changes(['s', ['rows', 1, 'to'], 4])
    await delivered()
    expect(chat.view().unfolded.get('w2')?.rows.map(name)).toEqual([
      'assistant 2',
      'assistant 3',
      'assistant 4',
    ])

    home.changes(['p', ['rows'], 1, 1, []])
    await delivered()
    expect(chat.view().unfolded.size).toBe(0)
  })

  it('reads the tree when its branches change, and the branch to a place beside the live one', async () => {
    const { home, chat } = await open()
    const inTree = (place: number, branches: number) => ({ ...idle, place, branches })
    home.places = [
      { entry: 1, after: 0, said: 'one', goes_on: true },
      { entry: 4, after: 1, said: 'two', goes_on: false, why_not: 'gone' },
      { entry: 9, after: 1, said: 'three', added: 2, goes_on: true },
    ]
    home.branches.set(4, [user(1), says(2), turn(3), user(4), work(5, 6), says(7), turn(8)])
    home.folds.set('w5', [says(5), says(6)])
    home.shows(timeline([user(1), says(2), turn(3), user(9)], undefined, inTree(9, 2)))
    await delivered()
    const { tree } = chat.view()
    expect(tree!.rows.map(({ place, depth }) => [place.entry, depth])).toEqual([
      [1, 0],
      [4, 1],
      [9, 0],
    ])
    expect(tree!.places.get(4)).toMatchObject({ goesOn: false, whyNot: 'gone' })

    home.holdPages = true
    chat.look(4)
    await delivered()
    expect(chat.view()).toMatchObject({ looking: { place: 4 } })
    expect(chat.view().looked).toBeUndefined()
    home.holdPages = false
    for (const reply of home.heldPages.splice(0)) reply()
    await delivered()
    expect(chat.view().looking).toBeUndefined()
    expect(chat.view().looked!.rows.map(name)).toEqual(['user 4', 'work 5-6', 'assistant 7', 'turn 8'])
    expect(chat.view().looked!.older.more).toBe(true)
    chat.readOlder()
    chat.unfold('w5')
    await delivered()
    expect(chat.view().looked!.rows.map(name).slice(0, 4)).toEqual([
      'user 1',
      'assistant 2',
      'turn 3',
      'user 4',
    ])
    expect(home.reads.at(-1)).toEqual({ from: 5, to: 6, work: 'w5', place: 4 })
    expect(chat.view().unfolded.get('w5')!.rows.map(name)).toEqual(['assistant 5', 'assistant 6'])
    expect(chat.view().rows.map(name)).toEqual(['user 1', 'assistant 2', 'turn 3', 'user 9'])

    chat.look(null)
    expect(chat.view().looked).toBeUndefined()
    const trees = () => cloudRelay.commands.filter(({ cmd }) => cmd === 'chat_tree').length
    const before = trees()
    home.shows(timeline([user(1), says(2), turn(3), user(12)], undefined, inTree(12, 3)))
    await delivered()
    expect(trees()).toBe(before + 1)
    home.places = [{ entry: 4, after: 1, said: 'two', goes_on: true }]
    const model = { harness: 'codex' }
    home.shows(timeline([user(1), says(2), turn(3), user(12)], undefined, { ...inTree(12, 3), model }))
    await delivered()
    expect(chat.view().tree!.places.get(4)).toMatchObject({ goesOn: true })
  })

  it('reads the branch that the user looks at again after the connection was lost', async () => {
    const { home, chat } = await open()
    home.places = [{ entry: 1, after: 0, said: 'one', goes_on: true }]
    home.branches.set(1, [user(1), says(2), turn(3)])
    home.shows(timeline([user(1)], undefined, { ...idle, place: 1, branches: 1 }))
    await delivered()
    home.holdPages = true
    chat.look(1)
    await delivered()
    home.socket.close()
    home.holdPages = false
    await reconnected()
    await delivered()
    expect(chat.view().looked!.rows.map(name)).toEqual(['user 1', 'assistant 2', 'turn 3'])
  })

  it('reads a fold the home failed to read when the screen opens it again', async () => {
    const { home, chat } = await open()
    home.shows(timeline([user(1), work(2, 3)]))
    await delivered()
    cloudRelay.onCommand = (socket, message) =>
      message.cmd === 'chat_rows' &&
      socket.toPhone({ event: 'chat_rows_result', request_id: message['request_id'], error: 'oma is away' })
    chat.unfold('w2')
    await delivered()
    expect(chat.view().unfolded.get('w2')).toEqual({ rows: [], reading: false, failed: 'oma is away' })

    homeWith(home)
    home.folds.set('w2', [says(2), says(3)])
    chat.unfold('w2')
    await delivered()
    expect(chat.view().unfolded.get('w2')?.rows.map(name)).toEqual(['assistant 2', 'assistant 3'])
  })

  it('shows every call that waits: those in the window and those a subagent or an older run holds', async () => {
    const { home, chat } = await open()
    home.waiting = [asks(2)]
    expect(chat.view().waiting.known).toBe(false)
    home.shows(timeline([user(4), asks(5)], 3, working(4)))
    expect(chat.view().waiting.known).toBe(false)
    await delivered()
    const waiting = () => chat.view().waiting.calls.map((call) => call.id)
    expect(waiting()).toEqual(['c2', 'c5'])
    expect(chat.view().waiting.known).toBe(true)

    home.waiting = [asks(2), asks(5), asks(7)]
    home.changes([
      'p',
      ['rows'],
      2,
      0,
      [{ ...asks(6), approval: undefined, calls: { execute: 1 }, to: 7, waiting: 1 }],
    ])
    await delivered()
    expect(waiting()).toEqual(['c2', 'c5', 'c7'])

    home.waiting = [asks(2), asks(7)]
    home.changes(['s', ['rows', 1, 'approval', 'state'], 'allowed'])
    await delivered()
    expect(waiting()).toEqual(['c2', 'c7'])
  })

  it('does not take the calls that wait for known when the connection drops before the home names them', async () => {
    const { home, chat } = await open()
    home.waiting = [asks(2)]
    home.holdPages = true
    home.shows(timeline([user(4)], 3, working(4)))
    await delivered()
    home.socket.homeGoesAway()
    await delivered()
    expect(chat.view().waiting).toEqual({ calls: [], known: false })

    home.holdPages = false
    home.socket.homeComesBack()
    await delivered()
    expect(chat.view().waiting.calls.map((call) => call.id)).toEqual(['c2'])
    expect(chat.view().waiting.known).toBe(true)
  })
})

describe('a chat the phone drives', () => {
  const answering = (home: FakeChat, answer: (message: { cmd: string }) => object | undefined) => {
    cloudRelay.onCommand = (socket, message) => {
      home.answers(socket, message)
      const reply = answer(message)
      if (reply) socket.toPhone({ request_id: message['request_id'], ...reply })
    }
  }
  const sent = (cmd: string) => cloudRelay.commands.filter((command) => command.cmd === cmd)

  it('sends words too long for one frame whole, and a retry under the same request', async () => {
    const { home } = await open()
    const text = 'é'.repeat(100_000)
    const submit = () => link.request({ cmd: 'submit_prompt', session_id: 's', text }, 'words-1')
    const lost = submit().catch((error: unknown) => error)
    const again = submit().catch((error: unknown) => error)
    await delivered()
    expect(sent('submit_prompt')).toEqual([
      { cmd: 'submit_prompt', session_id: 's', text, request_id: 'words-1' },
    ])
    expect(cloudRelay.largestFromPhone).toBeLessThanOrEqual((64 << 10) - 6)

    home.socket.close()
    await delivered()
    expect(await lost).toBeInstanceOf(Error)
    expect(await again).toBe(await lost)

    await reconnected()
    answering(home, ({ cmd }) =>
      cmd === 'submit_prompt' ? { event: 'submit_result', delivered: true } : undefined,
    )
    await submit()
    expect(sent('submit_prompt').map((command) => command['request_id'])).toEqual(['words-1', 'words-1'])
  })

  it('stops the run its screen names, and says why the home refused', async () => {
    const { home, chat } = await open()
    home.shows(timeline([user(1)], undefined, working(1)))
    await delivered()
    const target = chat.view().state!.stopTarget!
    home.changes(['p', ['rows'], 0, 1, []], ['s', ['before'], 1])
    await delivered()
    expect(chat.view().state!.stopTarget).toEqual(target)

    home.changes(['s', ['state', 'stopTarget', 'entry'], 5])
    await delivered()
    expect(chat.view().state!.stopTarget).toEqual({ conversation: 'one', entry: 5 })

    answering(home, ({ cmd }) =>
      cmd === 'chat_stop' ? { event: 'chat_result', error: 'that run has ended' } : undefined,
    )
    await expect(chat.stop(target, 'stop-1')).rejects.toEqual(new ChatRefused('that run has ended'))
    expect(sent('chat_stop')).toEqual([{ cmd: 'chat_stop', session_id: 's', target, request_id: 'stop-1' }])
  })

  it('stops or moves the one call named, and says why the home refused', async () => {
    const { home, chat } = await open()
    answering(home, ({ cmd }) => {
      if (cmd === 'chat_background') return { event: 'chat_result' }
      if (cmd === 'chat_call_stop') return { event: 'chat_result', error: 'This call is no longer running.' }
      return undefined
    })
    await chat.act('c/build', 'background', 'move-1')
    await expect(chat.act('c/build', 'stop', 'stop-1')).rejects.toEqual(
      new ChatRefused('This call is no longer running.'),
    )
    const named = { session_id: 's', call: 'c/build' }
    expect(sent('chat_background')).toEqual([{ cmd: 'chat_background', ...named, request_id: 'move-1' }])
    expect(sent('chat_call_stop')).toEqual([{ cmd: 'chat_call_stop', ...named, request_id: 'stop-1' }])
    expect(sent('chat_stop')).toEqual([])
  })

  it.each([
    ['took', {}],
    ['refused', { error: 'already answered' }],
  ])('reads the waiting calls again when the home %s an answer', async (_, result) => {
    const { home, chat } = await open()
    home.waiting = [asks(2)]
    home.shows(timeline([], 3))
    await delivered()
    expect(chat.view().waiting.calls.map((call) => call.id)).toEqual(['c2'])

    home.waiting = []
    answering(home, ({ cmd }) =>
      cmd === 'chat_approve' ? { event: 'chat_approve_result', ...result } : undefined,
    )
    const answered = await chat.answer('c2', { choice: 'now' }).catch((error: unknown) => error)
    expect(answered).toEqual('error' in result ? new ChatRefused(result.error) : undefined)
    await delivered()
    expect(chat.view().waiting.calls).toEqual([])
    expect(sent('chat_approve')).toMatchObject([{ call: 'c2', choice: 'now' }])
  })

  it('shows only the chat now open after a switch', async () => {
    const { home: one, chat, close } = await open()
    const two = new FakeChat(cloudRelay, 's2')
    homeWith(one, two)
    one.holdPages = true
    one.shows(timeline([user(9)], 8))
    chat.readOlder()
    await delivered()
    chat.readOlder()
    await delivered()
    const late = one.next([{ _tag: 'change', ops: [['p', ['rows'], 1, 0, [says(10)]]] }])

    close()
    const next = newChat('s2', () => {})
    link.openChat(next)
    await delivered()
    expect(cloudRelay.commands).toContainEqual({ cmd: 'courier_close', courier: one.courier })
    two.shows(timeline([user(1)], undefined, idle, 'other'))
    one.socket.toPhoneBytes(late)
    for (const answer of one.heldPages) answer()
    await delivered()

    expect(shown(next)).toEqual(['user 1'])
    expect(shown(chat)).toEqual(['user 9'])
    expect(applied(two)).toEqual([1])
    expect(one.acks.filter((ack) => ack.courier === one.courier).map((ack) => ack.applied)).toEqual([1])
  })
})
