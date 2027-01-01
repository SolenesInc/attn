import { ed25519, x25519 } from '@noble/curves/ed25519.js'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { toBase64Url } from './bytes'
import type { PhoneKeys } from './phoneKeys'
import {
  pingIntervalMs,
  pongDeadlineMs,
  runLink,
  terminalCreditBytes,
  type Link,
  type LinkEvent,
} from './link'
import { FakeCloudRelay, socketsOf } from './test/fakeCloudRelay'
import * as nobleCrypto from './test/nobleCrypto'

let cloudRelay: FakeCloudRelay
let events: Array<LinkEvent>
let close: () => void
let link: Link

const signSecret = ed25519.utils.randomSecretKey()
const keys: PhoneKeys = {
  signSecret,
  signPub: ed25519.getPublicKey(signSecret),
  noiseSecret: x25519.utils.randomSecretKey(),
  id: 'device',
  name: 'Test iPhone',
}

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
    (event) => events.push(event),
  )
  close = link.close
  await vi.advanceTimersByTimeAsync(1)
}

const tags = () => events.map((event) => event._tag)

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval'] })
  cloudRelay = new FakeCloudRelay()
  events = []
  vi.stubGlobal('WebSocket', socketsOf(cloudRelay))
})

afterEach(() => {
  close()
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

describe('a phone keeps checking that its home still answers', () => {
  it('stays live for as long as the home answers its pings', async () => {
    await connect()
    expect(tags()).toEqual(['Welcomed', 'Sessions'])

    await vi.advanceTimersByTimeAsync(10 * pingIntervalMs)

    expect(cloudRelay.homePings).toBe(10)
    expect(tags()).toEqual(['Welcomed', 'Sessions'])
    expect(cloudRelay.sockets).toHaveLength(1)
  })

  it('reconnects when a home stops answering although its Cloud Relay still does', async () => {
    await connect()
    cloudRelay.homeAnswersPings = false

    await vi.advanceTimersByTimeAsync(pingIntervalMs + pongDeadlineMs - 1000)
    expect(tags()).toEqual(['Welcomed', 'Sessions'])

    await vi.advanceTimersByTimeAsync(1000)
    expect(events.at(-1)).toEqual({ _tag: 'Lost', reason: 'Mac: no answer for 10 s; reconnecting' })
    expect(cloudRelay.sockets[0]!.closed).toBe(true)

    cloudRelay.homeAnswersPings = true
    await vi.advanceTimersByTimeAsync(100)
    expect(cloudRelay.sockets).toHaveLength(2)
    expect(tags().slice(-2)).toEqual(['Welcomed', 'Sessions'])
  })

  it('pings only the Cloud Relay when the home serves api 1, which has no ping', async () => {
    cloudRelay.welcomeApi = 1
    cloudRelay.homeAnswersPings = false
    await connect()

    await vi.advanceTimersByTimeAsync(10 * pingIntervalMs)

    expect(cloudRelay.homePings).toBe(0)
    expect(tags()).toEqual(['Welcomed', 'Sessions'])
  })
})

describe('a phone that closes its link', () => {
  it('reports nothing the home sent once it has closed, even when that message was still being decrypted', async () => {
    await connect()
    expect(tags()).toEqual(['Welcomed', 'Sessions'])
    const release = nobleCrypto.holdDecryption()
    cloudRelay.sessions(cloudRelay.sockets[0]!, [])
    await vi.advanceTimersByTimeAsync(1)

    close()
    release()
    await vi.advanceTimersByTimeAsync(1)

    expect(tags()).toEqual(['Welcomed', 'Sessions'])
  })
})

describe('a terminal the phone opened', () => {
  const sink = () => {
    const shown: Array<string> = []
    return {
      shown,
      sink: {
        screen: (_: unknown, ansi: Uint8Array) => shown.push(`screen:${new TextDecoder().decode(ansi)}`),
        output: (data: Uint8Array) => shown.push(new TextDecoder().decode(data)),
        resized: (cols: number, rows: number) => shown.push(`resized:${cols}x${rows}`),
        ended: () => shown.push('ended'),
        failed: (message: string) => shown.push(`failed:${message}`),
      },
    }
  }
  const attachCommands = () =>
    cloudRelay.commands.filter(
      (command) => command.cmd === 'terminal_attach' || command.cmd === 'terminal_focus',
    )

  it('attaches with its size and credit, shows what the home sends, and attaches again after a reconnect', async () => {
    await connect()
    const { shown, sink: terminal } = sink()
    link.openTerminal('t1', { cols: 49, rows: 35 }, terminal)
    await vi.advanceTimersByTimeAsync(1)
    expect(attachCommands()).toEqual([
      { cmd: 'terminal_attach', terminal_id: 't1', cols: 49, rows: 35, credit: terminalCreditBytes },
      { cmd: 'terminal_focus', terminal_id: 't1' },
    ])

    const socket = cloudRelay.sockets[0]!
    socket.toPhone({
      event: 'terminal_screen',
      terminal_id: 't1',
      cols: 49,
      rows: 35,
      ansi: btoa('$ '),
      seq: 4,
    })
    socket.output('t1', 5, 'ls\r\n')
    socket.output('t2', 6, 'not this terminal')
    socket.toPhone({ event: 'terminal_resized', terminal_id: 't1', cols: 120, rows: 36 })
    await vi.advanceTimersByTimeAsync(1)
    expect(shown).toEqual(['screen:$ ', 'ls\r\n', 'resized:120x36'])

    cloudRelay.homeAnswersPings = false
    await vi.advanceTimersByTimeAsync(pingIntervalMs + pongDeadlineMs)
    cloudRelay.homeAnswersPings = true
    await vi.advanceTimersByTimeAsync(100)
    expect(cloudRelay.sockets).toHaveLength(2)
    expect(attachCommands()).toHaveLength(4)
    expect(attachCommands().at(-2)).toMatchObject({
      cmd: 'terminal_attach',
      terminal_id: 't1',
      cols: 49,
      rows: 35,
    })
  })

  it('tells the terminal why when the home is too old to open it', async () => {
    cloudRelay.welcomeApi = 3
    await connect()
    const { shown, sink: terminal } = sink()
    link.openTerminal('t1', { cols: 49, rows: 35 }, terminal)
    await vi.advanceTimersByTimeAsync(1)
    expect(attachCommands()).toEqual([])
    expect(shown).toEqual([
      'failed:attn on Mac is too old to open terminals from a phone; update it to the latest attn',
    ])
  })
})

describe('an artifact the phone holds open', () => {
  const artifactCommands = () =>
    cloudRelay.commands.filter(
      (command) => command.cmd === 'artifact_open' || command.cmd === 'artifact_close',
    )

  it('opens it once, hears its new versions and whether comments have a receiver, answers its comments, opens it again after a reconnect, and closes it when the last watcher stops', async () => {
    await connect()
    const heard: Array<unknown> = []
    const stopFirst = link.watchArtifact('art-1', (change) => heard.push(change))
    const stopSecond = link.watchArtifact('art-1', () => {})
    await vi.advanceTimersByTimeAsync(1)
    expect(artifactCommands()).toEqual([{ cmd: 'artifact_open', artifact_id: 'art-1' }])

    cloudRelay.sockets[0]!.toPhone({ event: 'artifact_changed', artifact_id: 'art-1', version: 2 })
    cloudRelay.sockets[0]!.toPhone({ event: 'artifact_changed', artifact_id: 'art-2', version: 5 })
    cloudRelay.sockets[0]!.toPhone({
      event: 'artifact_changed',
      artifact_id: 'art-1',
      version: 2,
      receiver: true,
    })
    await vi.advanceTimersByTimeAsync(1)
    expect(heard).toEqual([
      { version: 2, withdrawn: false, receiver: false },
      { version: 2, withdrawn: false, receiver: true },
    ])

    const commented = link.request({ cmd: 'artifact_comment', artifact_id: 'art-1' })
    await vi.advanceTimersByTimeAsync(1)
    const asked = cloudRelay.commands.find((command) => command.cmd === 'artifact_comment')!
    cloudRelay.sockets[0]!.toPhone({
      event: 'artifact_comment_result',
      request_id: asked.request_id,
      artifact_id: 'art-1',
    })
    await vi.advanceTimersByTimeAsync(1)
    await expect(commented).resolves.toMatchObject({ event: 'artifact_comment_result' })

    cloudRelay.homeAnswersPings = false
    await vi.advanceTimersByTimeAsync(pingIntervalMs + pongDeadlineMs)
    cloudRelay.homeAnswersPings = true
    await vi.advanceTimersByTimeAsync(100)
    expect(cloudRelay.sockets).toHaveLength(2)
    expect(artifactCommands()).toEqual([
      { cmd: 'artifact_open', artifact_id: 'art-1' },
      { cmd: 'artifact_open', artifact_id: 'art-1' },
    ])

    stopFirst()
    await vi.advanceTimersByTimeAsync(1)
    expect(artifactCommands()).toHaveLength(2)
    stopSecond()
    await vi.advanceTimersByTimeAsync(1)
    expect(artifactCommands().at(-1)).toEqual({ cmd: 'artifact_close', artifact_id: 'art-1' })
  })
})

describe('a surface the phone shows', () => {
  const surfaceCommands = () =>
    cloudRelay.commands.filter((command) => command.cmd === 'surface_open' || command.cmd === 'surface_close')
  const open = { cmd: 'surface_open', surface: 'sf-1' }

  it('gives each view of it the whole tree, opens it again after a reconnect, and closes it with the last view', async () => {
    await connect()
    const heard: Array<unknown> = []
    const stopFirst = link.watchSurface('sf-1', (change) => heard.push(change))
    const heardSecond: Array<unknown> = []
    const stopSecond = link.watchSurface('sf-1', (change) => heardSecond.push(change))
    await vi.advanceTimersByTimeAsync(1)
    expect(surfaceCommands()).toEqual([open, open])

    const nodes = { said: { k: 'text', p: { text: 'Hello' }, parent: '', at: 'a' } }
    const tell = (change: object) =>
      cloudRelay.sockets[0]!.toPhone({ event: 'surface_changed', surface: 'sf-1', ...change })
    tell({ title: 'Checks', nodes })
    tell({ too_large_bytes: 5_000_000 })
    tell({ off: true })
    tell({ closed: true })
    cloudRelay.sockets[0]!.toPhone({ event: 'surface_changed', surface: 'sf-2', closed: true })
    await vi.advanceTimersByTimeAsync(1)
    expect(heard).toEqual([
      { status: 'open', title: 'Checks', nodes },
      { status: 'too large' },
      { status: 'off' },
      { status: 'closed' },
    ])
    expect(heardSecond).toEqual(heard)

    cloudRelay.homeAnswersPings = false
    await vi.advanceTimersByTimeAsync(pingIntervalMs + pongDeadlineMs)
    cloudRelay.homeAnswersPings = true
    await vi.advanceTimersByTimeAsync(100)
    expect(surfaceCommands()).toEqual([open, open, open])

    stopFirst()
    stopSecond()
    await vi.advanceTimersByTimeAsync(1)
    expect(surfaceCommands().slice(3)).toEqual([{ cmd: 'surface_close', surface: 'sf-1' }])
  })

  it('fails an action whose answer the connection lost', async () => {
    await connect()
    const acted = link.request({ cmd: 'surface_action', surface: 'sf-1' })
    const lost = expect(acted).rejects.toThrow()
    cloudRelay.homeAnswersPings = false
    await vi.advanceTimersByTimeAsync(pingIntervalMs + pongDeadlineMs)
    await lost
  })
})

describe('the module cards a phone shows', () => {
  const cardCommands = () =>
    cloudRelay.commands.filter(({ cmd }) => cmd === 'card_watch' || cmd === 'card_unwatch')
  const sink = { shown: () => {}, fed: () => {} }

  it('names each module and its subjects once, again after a reconnect, and stops with the last card', async () => {
    await connect()
    const first = link.openCard({ module: 'poll', screen: 'vote', subject: { ask: 'a-1' } }, sink)
    const second = link.openCard({ module: 'poll', screen: 'vote', subject: { ask: 'a-1' } }, sink)
    await vi.advanceTimersByTimeAsync(1)
    const one = { cmd: 'card_watch', module: 'poll', subjects: [{ ask: 'a-1' }] }
    expect(cardCommands()).toEqual([one])

    const third = link.openCard({ module: 'poll', screen: 'vote', subject: { bot: 'b-1' } }, sink)
    await vi.advanceTimersByTimeAsync(1)
    const two = { ...one, subjects: [{ ask: 'a-1' }, { bot: 'b-1' }] }
    expect(cardCommands()).toEqual([one, two])

    cloudRelay.homeAnswersPings = false
    await vi.advanceTimersByTimeAsync(pingIntervalMs + pongDeadlineMs)
    cloudRelay.homeAnswersPings = true
    await vi.advanceTimersByTimeAsync(100)
    expect(cardCommands()).toEqual([one, two, two])

    first.close()
    third.close()
    await vi.advanceTimersByTimeAsync(1)
    expect(cardCommands().slice(3)).toEqual([one])
    second.close()
    await vi.advanceTimersByTimeAsync(1)
    expect(cardCommands().slice(4)).toEqual([{ cmd: 'card_unwatch', module: 'poll' }])
  })

  it('asks for the data that a card wants with its module, again after a reconnect, until the card closes', async () => {
    await connect()
    const first = link.openCard({ module: 'draw', screen: 'board' }, sink)
    const second = link.openCard({ module: 'draw', screen: 'board' }, sink)
    first.want([['items', 'p1']])
    await vi.advanceTimersByTimeAsync(1)
    const one = { cmd: 'card_watch', module: 'draw', wants: [['items', 'p1']] }
    expect(cardCommands()).toEqual([one])
    second.want([
      ['items', 'p1'],
      ['items', 'p2'],
    ])
    await vi.advanceTimersByTimeAsync(1)
    const both = { ...one, wants: [...one.wants, ['items', 'p2']] }
    expect(cardCommands()).toEqual([one, both])

    cloudRelay.homeAnswersPings = false
    await vi.advanceTimersByTimeAsync(pingIntervalMs + pongDeadlineMs)
    cloudRelay.homeAnswersPings = true
    await vi.advanceTimersByTimeAsync(100)
    expect(cardCommands()).toEqual([one, both, both])
    second.close()
    await vi.advanceTimersByTimeAsync(1)
    expect(cardCommands().slice(3)).toEqual([one])
  })

  it('tells a card which data its home withholds, also when it is fed all of it again', async () => {
    await connect()
    const fed = vi.fn()
    const card = link.openCard({ module: 'draw', screen: 'board' }, { shown: () => {}, fed })
    const page = { path: ['draw', 'items', 'p1'], withheld: true }
    cloudRelay.sockets[0]!.toPhone({ event: 'module_changed', module: 'draw', reset: true, changes: [page] })
    await vi.advanceTimersByTimeAsync(1)
    const told = { module: 'draw', reset: true, changes: [page] }
    card.feedAll()
    expect(fed.mock.calls).toEqual([[told], [told]])
    const given = { path: ['draw', 'items', 'p1'] }
    cloudRelay.sockets[0]!.toPhone({
      event: 'module_changed',
      module: 'draw',
      reset: false,
      changes: [given],
    })
    await vi.advanceTimersByTimeAsync(1)
    card.feedAll()
    expect(fed.mock.calls.at(-1)).toEqual([{ ...told, changes: [] }])
  })

  it('tells each card that seeds changed, so that it searches the garden again', async () => {
    await connect()
    const fed = vi.fn()
    const card = link.openCard({ module: 'poll', screen: 'vote' }, { shown: () => {}, fed })
    cloudRelay.sockets[0]!.toPhone({ event: 'seed_changed', seed_id: 's-1' })
    await vi.advanceTimersByTimeAsync(1)
    expect(fed.mock.calls).toEqual([[{ module: 'attn', reset: false, changes: [], garden: true }]])
    card.close()
    cloudRelay.sockets[0]!.toPhone({ event: 'seed_changed', seed_id: 's-1' })
    await vi.advanceTimersByTimeAsync(1)
    expect(fed).toHaveBeenCalledTimes(1)
  })
})

describe('the queue of a home', () => {
  it('reads its order and whether it is folded, and folds it', async () => {
    await connect()
    const socket = cloudRelay.sockets[0]!
    const queue_order = { revision: 4, places: [{ session_id: 'one', next: 1 }, { ask_id: 'a-1' }] }
    socket.toPhone({ event: 'sessions', sessions: [], queue_order, queue_fold: true })
    await vi.advanceTimersByTimeAsync(1)
    expect(events.at(-1)).toMatchObject({ _tag: 'Sessions', queueOrder: queue_order, queueFolds: true })

    const folded = link.request({ cmd: 'queue_fold_set', fold: false })
    await vi.advanceTimersByTimeAsync(1)
    const sent = cloudRelay.commands.find(({ cmd }) => cmd === 'queue_fold_set')!
    expect(sent['fold']).toBe(false)
    socket.toPhone({ event: 'queue_fold_set_result', request_id: sent['request_id'] })
    await expect(folded).resolves.toMatchObject({ event: 'queue_fold_set_result' })
  })
})

describe('a phone keeps its home’s garden', () => {
  const seed = (id: string, title: string) => ({
    id,
    slug: title.toLowerCase().replaceAll(' ', '-'),
    title,
    status: 'planted',
    claimed: false,
    ready: true,
    waits_for: [],
    state_changed_at: '2026-11-02T10:00:00Z',
  })
  const gardens = () =>
    events.flatMap((event) =>
      event._tag === 'Garden' ? [event.seeds.map((shown) => `${shown.id}:${shown.status}`)] : [],
    )

  it('shows the open seeds in the order the home lists them, keeping the ones a change leaves alone', async () => {
    await connect()
    const socket = cloudRelay.sockets[0]!
    socket.toPhone({ event: 'garden_seeds', seeds: [seed('s-1', 'Read seeds'), seed('s-2', 'Move seeds')] })
    socket.toPhone({ event: 'garden_seeds', seeds: [seed('s-3', 'Ship it')] })
    socket.toPhone({ event: 'garden', ids: ['s-3', 's-2', 's-1'] })
    socket.toPhone({ event: 'garden_seeds', seeds: [{ ...seed('s-2', 'Move seeds'), status: 'growing' }] })
    socket.toPhone({ event: 'garden', ids: ['s-3', 's-2'] })
    await vi.advanceTimersByTimeAsync(1)
    expect(gardens()).toEqual([
      ['s-3:planted', 's-2:planted', 's-1:planted'],
      ['s-3:planted', 's-2:growing'],
    ])
  })
})

describe('a phone that forgets its pairing', () => {
  it('hears that its home revoked it even when the relay closes before the reply finishes decrypting', async () => {
    await connect()
    const reply = link.request({ cmd: 'pairing_revoke' })
    await vi.advanceTimersByTimeAsync(1)
    const asked = cloudRelay.commands.find((command) => command.cmd === 'pairing_revoke')!

    const release = nobleCrypto.holdDecryption()
    cloudRelay.sockets[0]!.toPhone({ event: 'pairing_revoke_result', request_id: asked.request_id })
    await vi.advanceTimersByTimeAsync(1)
    cloudRelay.sockets[0]!.close(4403)
    await vi.advanceTimersByTimeAsync(1)
    release()
    await vi.advanceTimersByTimeAsync(1)

    await expect(reply).resolves.toMatchObject({ event: 'pairing_revoke_result' })
    expect(events.at(-1)).toEqual({
      _tag: 'Closed',
      reason: 'Mac no longer allows this phone; pair it again from Settings → Phones',
      revoked: true,
    })
  })
})

describe('a home that refuses a phone', () => {
  it('keeps the refusal message and marks the pairing unrevoked even when the relay closes before decrypt finishes', async () => {
    await connect()
    const release = nobleCrypto.holdDecryption()
    cloudRelay.sockets[0]!.toPhone({ event: 'refused', message: 'Phone access is off' })
    await vi.advanceTimersByTimeAsync(1)
    cloudRelay.sockets[0]!.close(4000)
    await vi.advanceTimersByTimeAsync(1)
    release()
    await vi.advanceTimersByTimeAsync(1)

    expect(events.at(-1)).toEqual({
      _tag: 'Closed',
      reason: 'Mac refused this phone: Phone access is off',
      revoked: false,
    })
  })

  it('marks a 4000 close without a refusal as revoked', async () => {
    await connect()
    cloudRelay.sockets[0]!.close(4000)
    await vi.advanceTimersByTimeAsync(1)

    expect(events.at(-1)).toEqual({
      _tag: 'Closed',
      reason: 'Mac ended this pairing; to use it again, pair from Settings → Phones',
      revoked: true,
    })
  })
})

describe('a phone whose handshake the home does not answer', () => {
  it('says to update attn on a home that closes at the handshake kind, and keeps the pairing', async () => {
    cloudRelay.handshake = 'predates hybrid handshakes'
    await connect()

    expect(events.at(-1)).toEqual({
      _tag: 'Closed',
      reason:
        'attn on Mac is too old for this app’s secure connection; update attn on Mac to the latest version',
      revoked: false,
    })
  })

  it('keeps the home’s own close meaning when the home refused the handshake first', async () => {
    cloudRelay.handshake = 'refuses'
    await connect()

    expect(events.at(-1)).toEqual({
      _tag: 'Closed',
      reason: 'Mac ended this pairing; to use it again, pair from Settings → Phones',
      revoked: true,
    })
  })
})

describe('a phone asks its home for a command the home does not serve', () => {
  it('fails that request naming the command and the home, and stays connected', async () => {
    await connect()
    const reply = link.request({ cmd: 'plant_seed_from_the_future' })
    const failed = expect(reply).rejects.toThrow(
      'attn on Mac does not serve plant_seed_from_the_future; update attn there',
    )
    await vi.advanceTimersByTimeAsync(1)
    const asked = cloudRelay.commands.find((command) => command.cmd === 'plant_seed_from_the_future')!

    cloudRelay.sockets[0]!.toPhone({
      event: 'unserved',
      request_id: asked.request_id,
      cmd: 'plant_seed_from_the_future',
    })
    await vi.advanceTimersByTimeAsync(1)

    await failed
    expect(tags()).toEqual(['Welcomed', 'Sessions'])
    expect(cloudRelay.sockets).toHaveLength(1)
  })
})

describe('a message larger than one frame', () => {
  const big = (seedId: string) => ({ event: 'seed_changed', seed_id: seedId })
  const received = () => events.filter((event) => event._tag === 'SeedChanged')

  it('reaches the phone as one message joined from its parts, with a character cut across two parts decoded whole', async () => {
    await connect()
    const message = big('a café on the way')
    const cut = new TextEncoder().encode(JSON.stringify(message)).indexOf(0xc3) + 1
    for (const part of cloudRelay.sockets[0]!.toPhoneInParts(message, 10, cut)) part()
    await vi.advanceTimersByTimeAsync(1)

    expect(received()).toEqual([{ _tag: 'SeedChanged', seedId: message.seed_id }])
  })

  it('handles a whole frame that comes between two parts at once', async () => {
    await connect()
    const socket = cloudRelay.sockets[0]!
    const message = big('held in two parts')
    const [first, last] = socket.toPhoneInParts(message, 20)
    first!()
    cloudRelay.sessions(socket, [])
    await vi.advanceTimersByTimeAsync(1)
    expect(tags()).toEqual(['Welcomed', 'Sessions', 'Sessions'])

    last!()
    await vi.advanceTimersByTimeAsync(1)
    expect(tags()).toEqual(['Welcomed', 'Sessions', 'Sessions', 'SeedChanged'])
  })

  it('drops a message held in part when the home goes away and comes back on the same socket, so the next message decodes', async () => {
    await connect()
    const socket = cloudRelay.sockets[0]!
    const [cutShort] = socket.toPhoneInParts(big('never finished'), 20)
    cutShort!()
    await vi.advanceTimersByTimeAsync(1)

    socket.homeGoesAway()
    await vi.advanceTimersByTimeAsync(1)
    socket.homeComesBack()
    await vi.advanceTimersByTimeAsync(1)
    expect(tags()).toEqual(['Welcomed', 'Sessions', 'HomeOffline', 'Welcomed', 'Sessions'])

    const next = big('after the home came back')
    for (const part of socket.toPhoneInParts(next, 20)) part()
    await vi.advanceTimersByTimeAsync(1)
    expect(received()).toEqual([{ _tag: 'SeedChanged', seedId: next.seed_id }])
    expect(cloudRelay.sockets).toHaveLength(1)
  })
})
