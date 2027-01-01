import { ed25519, x25519 } from '@noble/curves/ed25519.js'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { fromBase64, toBase64, toBase64Url } from './bytes'
import type { PhoneKeys } from './phoneKeys'
import {
  openSharing,
  sharedFileBytes,
  type SharedFile,
  type SharePairing,
  type ShareView,
  type RecentUse,
} from './share'
import { FakeCloudRelay, type FakeSocket, socketsOf } from './test/fakeCloudRelay'
import * as nobleCrypto from './test/nobleCrypto'
import { byteDifference } from './test/sameBytes'

const signSecret = ed25519.utils.randomSecretKey()
const keys: PhoneKeys = {
  signSecret,
  signPub: ed25519.getPublicKey(signSecret),
  noiseSecret: x25519.utils.randomSecretKey(),
  id: 'device',
  name: 'Test iPad',
}

const session = (id: string, more: object = {}) => ({
  id,
  title: id,
  agent: 'claude',
  state: 'idle',
  offline: false,
  ...more,
})

let cloudRelay: FakeCloudRelay
let view: ShareView
let roster: { sessions: ReadonlyArray<object>; crew_between_sessions?: ReadonlyArray<object> }
let taken: Map<string, Uint8Array>
let sends: Array<{ readonly [field: string]: unknown }>
let answersFiles: boolean

const pairing = (more: Partial<SharePairing> = {}): SharePairing => ({
  id: 'home/p',
  cloud: 'https://cloud.example',
  homeId: 'home',
  homeNoisePub: toBase64Url(cloudRelay.homeNoisePub),
  homeName: 'Studio',
  profileId: 'p',
  profileName: 'Personal',
  ...more,
})

const takeFile = (socket: FakeSocket, message: { readonly [field: string]: unknown }) => {
  const id = String(message.file_id)
  const data = fromBase64(String(message.data_base64))
  const offset = Number(message.offset)
  const had = taken.get(id) ?? new Uint8Array(0)
  if (offset > had.length)
    return socket.toPhone({
      event: 'share_file_result',
      request_id: message.request_id,
      next_offset: had.length,
      error: 'a gap',
    })
  const next = new Uint8Array(offset + data.length)
  next.set(had.subarray(0, offset))
  next.set(data, offset)
  taken.set(id, next)
  if (answersFiles)
    socket.toPhone({ event: 'share_file_result', request_id: message.request_id, next_offset: next.length })
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval'] })
  cloudRelay = new FakeCloudRelay()
  view = { homes: [], agents: [] }
  roster = { sessions: [session('one')] }
  taken = new Map()
  sends = []
  answersFiles = true
  vi.stubGlobal('WebSocket', socketsOf(cloudRelay))
  cloudRelay.onCommand = (socket, message) => {
    if (message.cmd === 'hello') socket.toPhone({ event: 'sessions', ...roster })
    if (message.cmd === 'share_file') takeFile(socket, message)
    if (message.cmd === 'share_send') {
      sends.push(message)
      socket.toPhone({ event: 'share_send_result', request_id: message.request_id })
    }
    if (message.cmd === 'share_discard')
      socket.toPhone({ event: 'share_discard_result', request_id: message.request_id })
  }
})

afterEach(() => {
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

const settle = (ms = 1) => vi.advanceTimersByTimeAsync(ms)

const open = async (pairings = [pairing()], recent: ReadonlyArray<RecentUse> = []) => {
  const sharing = openSharing(nobleCrypto, pairings, keys, recent, (next) => (view = next))
  await settle()
  return sharing
}

const fileOf = (name: string, bytes: Uint8Array): SharedFile & { readonly reads: Array<number> } => {
  const reads: Array<number> = []
  return {
    name,
    size: bytes.length,
    reads,
    readBase64: (offset, length) => {
      reads.push(length)
      return toBase64(bytes.subarray(offset, offset + length))
    },
  }
}

const twoPieces = 200_000

const noise = (length: number) => Uint8Array.from({ length }, (_, i) => (i * 31 + (i >> 8)) & 255)

describe('the agents to pick from', () => {
  it('puts the Chief first, then what was used last, then the rest, and sleeping members at the end', async () => {
    roster = {
      sessions: [
        session('one'),
        session('two', { terminal_id: 't-2' }),
        session('sh', { agent: 'shell' }),
        session('chief-day', { chief: true, crew_member: 'chief', crew_member_name: 'Gandalf' }),
      ],
      crew_between_sessions: [
        { crew_member: 'sam', crew_member_name: 'Sam' },
        { crew_member: 'pippin', crew_member_name: 'Pippin' },
      ],
    }
    await open(
      [pairing()],
      [
        { pairing: 'home/p', used: 'home/p/member/pippin' },
        { pairing: 'home/p', used: 't-2' },
      ],
    )
    expect(view.agents.map(({ name }) => name)).toEqual(['Gandalf', 'Pippin', 'two', 'one', 'Sam'])
    expect(view.agents.find(({ name }) => name === 'Sam')!.detail).toContain('asleep')
  })

  it('names the profile only when the phone is paired with several', async () => {
    await open()
    expect(view.agents[0]!.detail).not.toContain('Personal')
    await open([pairing(), pairing({ id: 'home/q', profileName: 'Work' })])
    expect(view.agents.map(({ detail }) => detail)).toEqual([
      expect.stringContaining('Personal on Studio'),
      expect.stringContaining('Work on Studio'),
    ])
  })

  it('tells two agents with one name apart by the agents above each, closed ones too', async () => {
    const sessions = [
      session('lead', { title: 'Plan the release' }),
      session('one', { title: 'Check the prices', dispatcher_session_id: 'lead' }),
      session('two', {
        title: 'Check the prices',
        dispatcher_session_id: 'gone',
        closed_dispatchers: [
          { id: 'gone', title: 'Import the list', agent: 'claude', dispatcher_session_id: 'lead' },
        ],
      }),
    ]
    roster = { sessions }
    await open()
    expect(view.agents.map(({ detail }) => detail).join()).not.toContain('from')
    roster = { sessions, queue_order: { revision: 1, places: [] } } as typeof roster
    await open()
    expect(view.agents.map(({ name, detail }) => [name, detail.split(' · ').at(-1)])).toEqual([
      ['Plan the release', expect.not.stringContaining('from')],
      ['Check the prices', 'from Plan the release'],
      ['Check the prices', 'from Import the list, Plan the release'],
    ])
  })
})

describe('sending', () => {
  it('sends each file whole and in order, then the text, once', async () => {
    const sharing = await open()
    const drawing = fileOf('Sketch.png', noise(twoPieces))
    const empty = fileOf('empty.txt', new Uint8Array(0))
    const progress: Array<number> = []
    const outcome = sharing.send(
      { agentId: view.agents[0]!.id, text: 'Build this.', files: [drawing, empty] },
      (sent) => progress.push(sent),
    )
    await settle()
    expect(await outcome).toEqual({ status: 'sent' })
    const received = [...taken.values()]
    expect(received).toHaveLength(2)
    expect(byteDifference(received[0]!, noise(twoPieces))).toBeNull()
    expect(byteDifference(received[1]!, new Uint8Array(0))).toBeNull()
    expect(sends).toMatchObject([{ session_id: 'one', text: 'Build this.', file_ids: [...taken.keys()] }])
    expect(progress.at(-1)).toBe(twoPieces)
    expect(Math.max(...drawing.reads)).toBeLessThan(256 * 1024)
  })

  it('reaches a crew member by who it is, not by the session it has now', async () => {
    roster = { sessions: [session('day', { crew_member: 'sam', crew_member_name: 'Sam' })] }
    const sharing = await open()
    const outcome = sharing.send({ agentId: view.agents[0]!.id, text: 'hi', files: [] }, () => {})
    await settle()
    await outcome
    expect(sends[0]).toMatchObject({ crew_member: 'sam' })
    expect(sends[0]).not.toHaveProperty('session_id')
  })

  it('goes on where it was when the home went away in the middle of a file', async () => {
    const sharing = await open()
    const drawing = noise(twoPieces)
    answersFiles = false
    const outcome = sharing.send(
      { agentId: view.agents[0]!.id, text: '', files: [fileOf('Sketch.png', drawing)] },
      () => {},
    )
    await settle()
    const socket = cloudRelay.sockets[0]!
    socket.homeGoesAway()
    await settle()
    answersFiles = true
    socket.homeComesBack()
    await settle(5_000)
    expect(await outcome).toEqual({ status: 'sent' })
    const received = [...taken.values()]
    expect(received).toHaveLength(1)
    expect(byteDifference(received[0]!, drawing)).toBeNull()
    expect(sends).toHaveLength(1)
  })

  it('says that nothing was sent when the Mac stays away, and sends the same share on the next try', async () => {
    const sharing = await open()
    const socket = cloudRelay.sockets[0]!
    socket.homeGoesAway()
    await settle()
    const shared = { agentId: view.agents[0]!.id, text: 'hi', files: [fileOf('a.txt', noise(10))] }
    const first = sharing.send(shared, () => {})
    await settle(25_000)
    expect(await first).toEqual({
      status: 'not sent',
      message: 'Studio is asleep or offline.',
      mayHaveArrived: false,
    })
    expect(sends).toEqual([])
    socket.homeComesBack()
    await settle(5_000)
    const again = sharing.send(shared, () => {})
    await settle()
    expect(await again).toEqual({ status: 'sent' })
  })

  it('repeats the same share when only the answer was lost', async () => {
    const sharing = await open()
    const answer = cloudRelay.onCommand!
    cloudRelay.onCommand = (socket, message) =>
      message.cmd === 'share_send' ? void sends.push(message) : answer(socket, message)
    const shared = { agentId: view.agents[0]!.id, text: 'hi', files: [] }
    const first = sharing.send(shared, () => {})
    await settle()
    cloudRelay.sockets[0]!.homeGoesAway()
    await settle(25_000)
    expect(await first).toMatchObject({ status: 'not sent', mayHaveArrived: true })
    const whileAway = sharing.send(shared, () => {})
    await settle(25_000)
    expect(await whileAway).toMatchObject({ status: 'not sent', mayHaveArrived: true })
    cloudRelay.onCommand = answer
    cloudRelay.sockets[0]!.homeComesBack()
    await settle(5_000)
    const again = sharing.send(shared, () => {})
    await settle()
    expect(await again).toEqual({ status: 'sent' })
    expect(new Set(sends.map((send) => send.share_id)).size).toBe(1)
  })

  it('refuses a file over the limit by name, before it sends any', async () => {
    const sharing = await open()
    const large = { name: 'film.pdf', size: sharedFileBytes + 1, readBase64: () => '' }
    expect(
      await sharing.send(
        { agentId: view.agents[0]!.id, text: '', files: [fileOf('a.txt', noise(3)), large] },
        () => {},
      ),
    ).toMatchObject({ status: 'not sent', message: expect.stringContaining('film.pdf is larger than 50 MB') })
    expect(taken.size).toBe(0)
  })

  it('passes on why the home refused', async () => {
    const sharing = await open()
    cloudRelay.onCommand = (socket, message) =>
      message.cmd === 'share_send' &&
      socket.toPhone({
        event: 'share_send_result',
        request_id: message.request_id,
        error: 'That agent closed.',
      })
    const outcome = sharing.send({ agentId: view.agents[0]!.id, text: 'hi', files: [] }, () => {})
    await settle()
    expect(await outcome).toMatchObject({ status: 'not sent', message: 'That agent closed.' })
  })

  it('asks for an update of a Mac that does not take shares yet, and lists none of its agents', async () => {
    cloudRelay.welcomeApi = 49
    await open()
    expect(view.agents).toEqual([])
    expect(view.homes).toMatchObject([
      { status: 'refused', message: expect.stringContaining('Update attn on Studio') },
    ])
  })
})

describe('closing', () => {
  const cancelled = async (finish: boolean) => {
    const sharing = await open()
    const answer = cloudRelay.onCommand!
    if (!finish)
      cloudRelay.onCommand = (socket, message) =>
        message.cmd === 'share_send'
          ? socket.toPhone({ event: 'share_send_result', request_id: message.request_id, error: 'no' })
          : answer(socket, message)
    const outcome = sharing.send(
      { agentId: view.agents[0]!.id, text: '', files: [fileOf('a.txt', noise(9))] },
      () => {},
    )
    await settle()
    await outcome
    const closing = sharing.close()
    await settle()
    await closing
    return cloudRelay.commands.filter(({ cmd }) => cmd === 'share_discard')
  }

  it('takes back the files of a share that was not sent', async () => {
    expect(await cancelled(false)).toMatchObject([{ file_ids: [...taken.keys()] }])
    expect(cloudRelay.sockets.every(({ closed }) => closed)).toBe(true)
    expect(vi.getTimerCount()).toBe(0)
  })

  it('leaves the files of a share that was sent', async () => {
    expect(await cancelled(true)).toEqual([])
  })
})
