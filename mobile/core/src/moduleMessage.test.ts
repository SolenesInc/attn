import { expect, it } from 'vitest'
import { fromBase64, toBase64 } from './bytes'
import {
  HomeGatewayShareDiscardResultEvent,
  HomeGatewayShareFileResultEvent,
  HomeGatewayShareSendResultEvent,
} from './homeGateway/generated'
import type { Command, Reply } from './link'
import { sendModuleMessage } from './moduleMessage'
import { byteDifference } from './test/sameBytes'

const png = Uint8Array.from({ length: 500_000 }, (_, i) => (i * 7) % 251)

const message = {
  module: 'draw',
  sessionId: 'one',
  text: 'What is this?',
  picture: Promise.resolve({ png: toBase64(png) }),
}

const homeThat = (says: { file?: string; send?: string | null }) => {
  const taken: number[] = []
  const seen: Command[] = []
  const request = async (command: Command): Promise<Reply> => {
    seen.push(command)
    if (command.cmd === 'share_file') {
      expect(command.offset).toBe(taken.length)
      for (const byte of fromBase64(String(command.data_base64))) taken.push(byte)
      return {
        event: HomeGatewayShareFileResultEvent.ShareFileResult,
        request_id: '',
        next_offset: taken.length,
        ...(says.file === undefined ? {} : { error: says.file }),
      }
    }
    if (command.cmd === 'share_discard')
      return { event: HomeGatewayShareDiscardResultEvent.ShareDiscardResult, request_id: '' }
    if (says.send === null) throw new Error('the link closed')
    return {
      event: HomeGatewayShareSendResultEvent.ShareSendResult,
      request_id: '',
      ...(says.send === undefined ? {} : { error: says.send }),
    }
  }
  return { request, seen, taken }
}

it('brings the whole picture before the message that carries it', async () => {
  const home = homeThat({})
  expect(await sendModuleMessage(home.request, message)).toEqual({ outcome: 'ok' })
  expect(byteDifference(Uint8Array.from(home.taken), png)).toBeNull()
  const files = home.seen.flatMap((c) => (c.cmd === 'share_file' ? [c] : []))
  expect(files.map((c) => c.is_last)).toEqual([false, false, true])
  expect(home.seen.at(-1)).toMatchObject({
    cmd: 'share_send',
    session_id: 'one',
    text: 'What is this?',
    module: 'draw',
    share_id: files[0]?.share_id,
    file_ids: [files[0]?.file_id],
  })
})

it('sends nothing without its picture, and says so', async () => {
  const home = homeThat({ file: 'the disk is full' })
  const ended = await sendModuleMessage(home.request, message)
  expect(ended).toMatchObject({ outcome: 'refused', reason: expect.stringContaining('the disk is full') })
  expect(home.seen.map((c) => c.cmd)).toEqual(['share_file', 'share_discard'])
})

it('tells a refused message, whose picture it discards, from one that may have arrived', async () => {
  const refused = homeThat({ send: 'the agent is closed' })
  expect(await sendModuleMessage(refused.request, message)).toEqual({
    outcome: 'refused',
    reason: 'the agent is closed',
  })
  expect(refused.seen.at(-1)?.cmd).toBe('share_discard')

  const silent = homeThat({ send: null })
  expect(await sendModuleMessage(silent.request, message)).toMatchObject({ outcome: 'unknown' })
  expect(silent.seen.at(-1)?.cmd).toBe('share_send')
})

it('sends the words without a picture when the person left the screen, and nothing when it failed', async () => {
  const left = homeThat({})
  const ended = await sendModuleMessage(left.request, { ...message, picture: Promise.resolve(undefined) })
  expect(ended).toEqual({ outcome: 'ok' })
  expect(left.seen).toEqual([
    expect.objectContaining({
      cmd: 'share_send',
      file_ids: [],
      text: expect.stringMatching(/^What is this\?\n\n.*no picture/),
    }),
  ])

  const failed = homeThat({})
  const picture = Promise.resolve({ unpictured: 'no memory' })
  expect(await sendModuleMessage(failed.request, { ...message, picture })).toMatchObject({
    outcome: 'refused',
  })
  expect(failed.seen).toEqual([])
})
