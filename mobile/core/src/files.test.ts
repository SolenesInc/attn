import { ed25519, x25519 } from '@noble/curves/ed25519.js'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { toBase64Url } from './bytes'
import {
  FileRefused,
  broughtFilesIn,
  broughtName,
  fetchFile,
  fileChunkBytes,
  fileChunkWindow,
  formatBroughtFile,
  isFileLink,
  withBroughtNames,
} from './files'
import type { HomeGatewayFileOpened } from './homeGateway/generated'
import { runLink, type Link } from './link'
import type { PhoneKeys } from './phoneKeys'
import { FakeCloudRelay, socketsOf } from './test/fakeCloudRelay'
import * as nobleCrypto from './test/nobleCrypto'

const signSecret = ed25519.utils.randomSecretKey()
const keys: PhoneKeys = {
  signSecret,
  signPub: ed25519.getPublicKey(signSecret),
  noiseSecret: x25519.utils.randomSecretKey(),
  id: 'device',
  name: 'Test iPhone',
}

const run = Uint8Array.from({ length: fileChunkBytes * 9 + 7 }, (_, i) => (i * 7) % 256)
const link = { shownBy: { ask_id: 'a-1' }, target: 'run.mp4' }

let cloudRelay: FakeCloudRelay
let connection: Link
let held: Array<() => void>
let holds: boolean

const chunkFrame = (requestId: string, bytes: Uint8Array) => {
  const id = new TextEncoder().encode(requestId)
  const frame = new Uint8Array(2 + id.length + bytes.length)
  frame.set([0x06, id.length])
  frame.set(id, 2)
  frame.set(bytes, 2 + id.length)
  return frame
}

const closed = () => cloudRelay.commands.filter(({ cmd }) => cmd === 'file_close').map(({ file }) => file)
const readFrom = () =>
  cloudRelay.commands.filter(({ cmd }) => cmd === 'file_chunk').map(({ offset }) => offset)

beforeEach(async () => {
  vi.useFakeTimers()
  held = []
  holds = false
  cloudRelay = new FakeCloudRelay()
  cloudRelay.onCommand = (socket, message) => {
    const request_id = message['request_id'] as string
    if (message.cmd === 'file_open')
      socket.toPhone(
        message['target'] === 'run.mp4'
          ? {
              event: 'file_opened',
              request_id,
              file: 'f-1',
              name: 'run.mp4',
              kind: 'hologram',
              media_type: 'video/mp4',
              bytes: run.length,
              version: 'v-1',
            }
          : { event: 'file_error', request_id, message: 'no link here leads to that file' },
      )
    if (message.cmd === 'file_chunk') {
      const offset = Number(message['offset'])
      const length = Number(message['length'])
      const answer = () => socket.toPhoneBytes(chunkFrame(request_id, run.subarray(offset, offset + length)))
      if (holds) held.push(answer)
      else answer()
    }
  }
  vi.stubGlobal('WebSocket', socketsOf(cloudRelay))
  connection = runLink(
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
  await vi.advanceTimersByTimeAsync(1)
})

afterEach(() => {
  connection.close()
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

const saving = (already = 0) => {
  const saved = Array.from(run.subarray(0, already))
  let opened: HomeGatewayFileOpened | undefined
  return {
    saved,
    opened: () => opened,
    to: (file: HomeGatewayFileOpened) => {
      opened = file
      return { bytes: already, append: (bytes: Uint8Array) => void saved.push(...bytes) }
    },
  }
}

const never = new AbortController().signal

describe('a phone saves a file from its home', () => {
  it('writes the chunks in order with a window of them on their way, and closes the file', async () => {
    holds = true
    const save = saving()
    const progress: Array<number> = []
    const done = fetchFile(connection, link, save.to, (bytes) => progress.push(bytes), never)
    await vi.advanceTimersByTimeAsync(1)
    let most = 0
    while (held.length > 0) {
      most = Math.max(most, held.length)
      held.pop()!()
      await vi.advanceTimersByTimeAsync(1)
    }
    await done
    await vi.advanceTimersByTimeAsync(1)
    expect(most).toBe(fileChunkWindow)
    expect(Buffer.compare(Uint8Array.from(save.saved), run)).toBe(0)
    expect(progress.at(0)).toBe(0)
    expect(progress.at(-1)).toBe(run.length)
    expect(save.opened()?.kind).toBe('unknown')
    expect(closed()).toEqual(['f-1'])
  })

  it('goes on from the bytes an earlier try saved', async () => {
    const save = saving(fileChunkBytes * 8 + 3)
    await Promise.all([fetchFile(connection, link, save.to, () => {}, never), vi.advanceTimersByTimeAsync(1)])
    expect(readFrom()[0]).toBe(fileChunkBytes * 8 + 3)
    expect(Buffer.compare(Uint8Array.from(save.saved), run)).toBe(0)
  })

  it('reads no more and closes the file when the person leaves', async () => {
    holds = true
    const left = new AbortController()
    const save = saving()
    const outcome = fetchFile(connection, link, save.to, () => {}, left.signal).catch((error: Error) => error)
    await vi.advanceTimersByTimeAsync(1)
    left.abort()
    held.shift()!()
    await vi.advanceTimersByTimeAsync(1)
    expect(await outcome).toBeInstanceOf(Error)
    expect(save.saved).toHaveLength(0)
    expect(readFrom()).toHaveLength(fileChunkWindow)
    expect(closed()).toEqual(['f-1'])
  })

  it('gives the sentence the home refused the link with', async () => {
    const refused = fetchFile(connection, { ...link, target: '/etc/passwd' }, saving().to, () => {}, never)
    await Promise.all([
      expect(refused).rejects.toThrow(new FileRefused('no link here leads to that file')),
      vi.advanceTimersByTimeAsync(1),
    ])
  })
})

describe('links', () => {
  it.each([
    ['plan.md', true],
    ['../out/run.mp4', true],
    ['/tmp/a b.txt', true],
    ['file:///tmp/a.txt', true],
    ['store.go:141', true],
    ['src/main.go:42:7', true],
    ['https://attn.codes/a.md', false],
    ['http://localhost:4300', false],
    ['mailto:someone@example.com', false],
    ['attn://artifact/art-1', false],
    ['//cdn.example/a.png', false],
    ['#heading', false],
    ['', false],
  ])('%s leads to a file: %s', (target, leads) => {
    expect(isFileLink(target)).toBe(leads)
  })

  const hash = '0f'.repeat(32)
  it('shows a brought file by its name, in a path and in the words of a message', () => {
    const brought = `/home/v/.attn/file-cache/files/p-1/${hash}/my report.pdf`
    const withTicks = `/home/v/.attn/file-cache/files/p-1/${hash}/my\`report.pdf`
    expect(broughtName(brought)).toBe('my report.pdf')
    expect(broughtName('/work/report.pdf')).toBeNull()
    expect(broughtName(`/home/v/.attn/file-cache/files/p-1/short/report.pdf`)).toBeNull()
    expect(withBroughtNames(`Read \`${brought}\` and \`main.go\``)).toBe('Read my report.pdf and `main.go`')
    expect(formatBroughtFile(brought)).toBe(`\`${brought}\``)
    expect(formatBroughtFile(withTicks)).toBe(`\`\`${withTicks}\`\``)
    expect(broughtFilesIn(`Read ${formatBroughtFile(withTicks)}`)).toEqual([
      { name: 'my`report.pdf', path: withTicks, start: 5, end: 5 + formatBroughtFile(withTicks).length },
    ])
    expect(withBroughtNames(`\`\`\`\n\`${brought}\`\n\`\`\``)).toBe(`\`\`\`\n\`${brought}\`\n\`\`\``)
    expect(withBroughtNames(`    \`${brought}\``)).toBe(`    \`${brought}\``)
    expect(withBroughtNames(`Check \`myFn\n\n\`${brought}\``)).toBe('Check `myFn\n\nmy report.pdf')
    expect(withBroughtNames(`Use \\\` and \`${brought}\``)).toBe('Use \\` and my report.pdf')
    expect(withBroughtNames(`\`\`\`\r\ncode\r\n\`\`\`\r\n\r\n\`${brought}\``)).toBe(
      '```\r\ncode\r\n```\r\n\r\nmy report.pdf',
    )
  })
})
