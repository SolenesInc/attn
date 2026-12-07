import { ed25519, x25519 } from '@noble/curves/ed25519.js'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { toBase64Url } from './bytes'
import { inlineReplyTimeoutMs, sendInlineReply } from './inlineReply'
import type { Home, PushKey } from './link'
import type { PhoneKeys } from './phoneKeys'
import { FakeCloudRelay, socketsOf } from './test/fakeCloudRelay'
import * as nobleCrypto from './test/nobleCrypto'

const signSecret = ed25519.utils.randomSecretKey()
const keys: PhoneKeys = {
  signSecret,
  signPub: ed25519.getPublicKey(signSecret),
  noiseSecret: x25519.utils.randomSecretKey(),
  id: 'device',
  name: 'Test Phone',
}

let cloudRelay: FakeCloudRelay

const target = (): Home => ({
  cloud: 'https://cloud.example',
  homeId: 'home',
  homeNoisePub: toBase64Url(cloudRelay.homeNoisePub),
  homeName: 'Mac',
  profileId: 'p',
})

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval'] })
  cloudRelay = new FakeCloudRelay()
  vi.stubGlobal('WebSocket', socketsOf(cloudRelay))
})

afterEach(() => {
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

describe('sendInlineReply', () => {
  it('sends ask_answer for a choice, reports ok, forwards rotated pushKey, and closes the socket', async () => {
    const pushKeys: Array<PushKey> = []
    cloudRelay.pushKey = { id: 'AAECAwQFBgc', key: toBase64Url(new Uint8Array(32).fill(9)) }
    cloudRelay.onCommand = (socket, message) => {
      if (message.cmd === 'ask_answer') {
        socket.toPhone({
          event: 'ask_answer_result',
          request_id: message.request_id,
          ask_id: message.ask_id,
        })
      }
    }

    const outcome = sendInlineReply(
      nobleCrypto,
      target(),
      keys,
      { kind: 'ask_choice', askId: 'a-1', questionKey: 'q1', choice: 'Postgres' },
      { onPushKey: (key) => pushKeys.push(key) },
    )
    await vi.advanceTimersByTimeAsync(1)

    expect(await outcome).toEqual({ status: 'ok' })
    expect(pushKeys).toEqual([cloudRelay.pushKey])
    expect(cloudRelay.commands.find((c) => c.cmd === 'ask_answer')).toMatchObject({
      cmd: 'ask_answer',
      ask_id: 'a-1',
      answers: [{ key: 'q1', picked: ['Postgres'] }],
    })
    expect(cloudRelay.sockets).toHaveLength(1)
    expect(cloudRelay.sockets[0]!.closed).toBe(true)
    expect(vi.getTimerCount()).toBe(0)
  })

  it('distinguishes gone: true from ordinary ask_answer refusals', async () => {
    cloudRelay.onCommand = (socket, message) => {
      if (message.cmd === 'ask_answer') {
        socket.toPhone({
          event: 'ask_answer_result',
          request_id: message.request_id,
          ask_id: message.ask_id,
          error: 'this ask was already answered or withdrawn',
          gone: true,
        })
      }
    }

    const gone = sendInlineReply(nobleCrypto, target(), keys, {
      kind: 'ask_text',
      askId: 'a-2',
      questionKey: 'tag',
      text: '  v1.2.3  ',
    })
    await vi.advanceTimersByTimeAsync(1)
    expect(await gone).toEqual({
      status: 'gone',
      message: 'this ask was already answered or withdrawn',
    })
    expect(cloudRelay.commands.find((c) => c.cmd === 'ask_answer')).toMatchObject({
      cmd: 'ask_answer',
      ask_id: 'a-2',
      answers: [{ key: 'tag', picked: [], text: 'v1.2.3' }],
    })

    cloudRelay.onCommand = (socket, message) => {
      if (message.cmd === 'ask_answer') {
        socket.toPhone({
          event: 'ask_answer_result',
          request_id: message.request_id,
          ask_id: message.ask_id,
          error: 'question q1 has no choice "Maybe"',
        })
      }
    }
    const refused = sendInlineReply(nobleCrypto, target(), keys, {
      kind: 'ask_choice',
      askId: 'a-3',
      questionKey: 'q1',
      choice: 'Maybe',
    })
    await vi.advanceTimersByTimeAsync(1)
    expect(await refused).toEqual({
      status: 'error',
      message: 'question q1 has no choice "Maybe"',
    })
    expect(vi.getTimerCount()).toBe(0)
  })

  it('sends submit_prompt for waiting replies and surfaces refusals', async () => {
    cloudRelay.onCommand = (socket, message) => {
      if (message.cmd === 'submit_prompt') {
        socket.toPhone({
          event: 'submit_result',
          request_id: message.request_id,
          delivered: true,
        })
      }
    }
    const ok = sendInlineReply(nobleCrypto, target(), keys, {
      kind: 'waiting_text',
      sessionId: 's-1',
      text: '  ship it  ',
    })
    await vi.advanceTimersByTimeAsync(1)
    expect(await ok).toEqual({ status: 'ok' })
    expect(cloudRelay.commands.find((c) => c.cmd === 'submit_prompt')).toMatchObject({
      cmd: 'submit_prompt',
      session_id: 's-1',
      text: 'ship it',
    })

    cloudRelay.onCommand = (socket, message) => {
      if (message.cmd === 'submit_prompt') {
        socket.toPhone({
          event: 'submit_result',
          request_id: message.request_id,
          delivered: false,
          message: 'the agent is busy',
        })
      }
    }
    const refused = sendInlineReply(nobleCrypto, target(), keys, {
      kind: 'waiting_text',
      sessionId: 's-1',
      text: 'ship it',
    })
    await vi.advanceTimersByTimeAsync(1)
    expect(await refused).toEqual({ status: 'error', message: 'the agent is busy' })
    expect(vi.getTimerCount()).toBe(0)
  })

  it('refuses empty or incomplete actions without opening a socket', async () => {
    for (const action of [
      { kind: 'waiting_text' as const, sessionId: 's-1', text: '   \n\t  ' },
      { kind: 'waiting_text' as const, sessionId: '', text: 'hello' },
      { kind: 'ask_text' as const, askId: 'a-1', questionKey: 'q1', text: '  ' },
      { kind: 'ask_choice' as const, askId: 'a-1', questionKey: 'q1', choice: ' ' },
      { kind: 'ask_choice' as const, askId: 'a-1', questionKey: '', choice: 'Yes' },
    ]) {
      const outcome = await sendInlineReply(nobleCrypto, target(), keys, action)
      expect(outcome.status).toBe('error')
    }
    expect(cloudRelay.sockets).toHaveLength(0)
    expect(vi.getTimerCount()).toBe(0)
  })

  it('returns error immediately when the home is offline, drops mid-flight, or refuses the handshake, with zero retries', async () => {
    cloudRelay.homeOnline = false
    const offline = sendInlineReply(nobleCrypto, target(), keys, {
      kind: 'waiting_text',
      sessionId: 's-1',
      text: 'hello',
    })
    await vi.advanceTimersByTimeAsync(1)
    expect(await offline).toEqual({ status: 'error', message: 'Mac is offline' })
    expect(cloudRelay.sockets).toHaveLength(1)
    expect(cloudRelay.sockets[0]!.closed).toBe(true)

    cloudRelay.homeOnline = true
    cloudRelay.onCommand = (socket, message) => {
      if (message.cmd === 'submit_prompt') socket.close(1006)
    }
    const lost = sendInlineReply(nobleCrypto, target(), keys, {
      kind: 'waiting_text',
      sessionId: 's-1',
      text: 'hello',
    })
    await vi.advanceTimersByTimeAsync(1)
    expect((await lost).status).toBe('error')
    await vi.advanceTimersByTimeAsync(30_000)
    expect(cloudRelay.sockets).toHaveLength(2)
    expect(vi.getTimerCount()).toBe(0)

    cloudRelay.handshake = 'refuses'
    cloudRelay.onCommand = undefined
    const revoked = sendInlineReply(nobleCrypto, target(), keys, {
      kind: 'waiting_text',
      sessionId: 's-1',
      text: 'hello',
    })
    await vi.advanceTimersByTimeAsync(1)
    expect((await revoked).status).toBe('error')
    expect(vi.getTimerCount()).toBe(0)
  })

  it('times out cleanly and closes the socket with no lingering timers', async () => {
    const pending = sendInlineReply(nobleCrypto, target(), keys, {
      kind: 'ask_choice',
      askId: 'a-slow',
      questionKey: 'q1',
      choice: 'Yes',
    })
    await vi.advanceTimersByTimeAsync(inlineReplyTimeoutMs)
    expect(await pending).toEqual({
      status: 'error',
      message: 'Mac did not answer within 10 s',
    })
    expect(cloudRelay.sockets).toHaveLength(1)
    expect(cloudRelay.sockets[0]!.closed).toBe(true)
    expect(vi.getTimerCount()).toBe(0)
  })
})
