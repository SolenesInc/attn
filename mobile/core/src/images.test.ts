import { ed25519, x25519 } from '@noble/curves/ed25519.js'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { toBase64Url } from './bytes'
import type { PhoneKeys } from './phoneKeys'
import { runLink, type Link } from './link'
import { FakeCloudRelay, socketsOf } from './test/fakeCloudRelay'
import * as nobleCrypto from './test/nobleCrypto'
import { ImageRefused, chunkWindow, fetchImageData } from './images'

const askImage = (src: string) => ({ cmd: 'ask_image', ask_id: 'a-1', src }) as const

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
  await vi.advanceTimersByTimeAsync(1)
}

const board = Uint8Array.from({ length: 300_000 }, (_, i) => (i * 7) % 256)

beforeEach(() => {
  vi.useFakeTimers()
  cloudRelay = new FakeCloudRelay()
  cloudRelay.images.set('a-1\nshots/board.png', { mimeType: 'image/png', bytes: board })
  vi.stubGlobal('WebSocket', socketsOf(cloudRelay))
})

afterEach(() => {
  link.close()
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

describe('a phone reads an image from its home in chunks', () => {
  it('assembles the image while keeping at most the window of chunk requests unanswered', async () => {
    await connect()
    cloudRelay.holdImageReplies = true
    const fetched = fetchImageData(link, askImage('shots/board.png'))
    await vi.advanceTimersByTimeAsync(1)
    expect(cloudRelay.heldImageRequests).toHaveLength(1)

    let mostUnanswered = 0
    while (cloudRelay.heldImageRequests.length > 0) {
      mostUnanswered = Math.max(mostUnanswered, cloudRelay.heldImageRequests.length)
      cloudRelay.heldImageRequests.shift()!()
      await vi.advanceTimersByTimeAsync(1)
    }

    const image = await fetched
    expect(mostUnanswered).toBe(chunkWindow)
    expect(image.mimeType).toBe('image/png')
    expect(Buffer.compare(image.bytes, board)).toBe(0)
  })

  it('assembles a picture of a chat by its id', async () => {
    cloudRelay.images.set('s-1\np-1', { mimeType: 'image/jpeg', bytes: board })
    await connect()
    const source = { cmd: 'chat_picture', session_id: 's-1', picture_id: 'p-1' } as const
    const image = await fetchImageData(link, source)
    expect(image.mimeType).toBe('image/jpeg')
    expect(Buffer.compare(image.bytes, board)).toBe(0)
    await expect(fetchImageData(link, { ...source, picture_id: 'p-2' })).rejects.toThrow(
      new ImageRefused('no copy of p-2'),
    )
  })

  it('fails with the reason the home gave when it cannot read the image', async () => {
    await connect()
    const failed = fetchImageData(link, askImage('gone.png'))
    await expect(failed).rejects.toThrow(new ImageRefused('no copy of gone.png'))
  })

  it('fails the load, as one to try again, when the connection drops mid-image', async () => {
    await connect()
    cloudRelay.holdImageReplies = true
    const fetched = fetchImageData(link, askImage('shots/board.png'))
    const outcome = fetched.then(
      () => 'loaded',
      (error: Error) => error,
    )
    await vi.advanceTimersByTimeAsync(1)
    cloudRelay.sockets[0]!.close()
    await vi.advanceTimersByTimeAsync(1)

    const error = await outcome
    expect(error).toBeInstanceOf(Error)
    expect(error).not.toBeInstanceOf(ImageRefused)
    expect((error as Error).message).toContain('Mac')
  })

  it('fails at once, instead of waiting forever, when asked while the link waits to reconnect', async () => {
    await connect()
    cloudRelay.sockets[0]!.close()
    await vi.advanceTimersByTimeAsync(1)

    await expect(fetchImageData(link, askImage('shots/board.png'))).rejects.toThrow('Mac is not connected')
  })
})
