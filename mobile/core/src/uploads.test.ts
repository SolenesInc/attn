import { ed25519, x25519 } from '@noble/curves/ed25519.js'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { draftAnswers, draftNoteAttachments, emptyAnswer, emptyDraft, type PhoneAsk } from './asks/ask'
import { toBase64, toBase64Url } from './bytes'
import { broughtName } from './files'
import { runLink, type Link } from './link'
import type { PhoneKeys } from './phoneKeys'
import { FakeCloudRelay, socketsOf } from './test/fakeCloudRelay'
import * as nobleCrypto from './test/nobleCrypto'
import {
  UploadAborted,
  UploadRefused,
  bringChatFile,
  discardAttachment,
  isChatPictureMediaType,
  maxAttachmentBytes,
  maxChatPictureBytes,
  uploadAttachment,
  uploadChunkBytes,
} from './uploads'

const signSecret = ed25519.utils.randomSecretKey()
const keys: PhoneKeys = {
  signSecret,
  signPub: ed25519.getPublicKey(signSecret),
  noiseSecret: x25519.utils.randomSecretKey(),
  id: 'device',
  name: 'Test iPhone',
}

const uuid = (n: number) => `00000000-0000-4000-8000-${String(n).padStart(12, '0')}`

const makePng = (width: number, height: number, size: number): Uint8Array => {
  const bytes = new Uint8Array(Math.max(size, 24))
  bytes.set([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a], 0)
  const view = new DataView(bytes.buffer)
  view.setUint32(16, width)
  view.setUint32(20, height)
  for (let i = 24; i < bytes.length; i++) bytes[i] = (i * 31 + (i >> 8)) & 0xff
  return bytes
}

const makePdf = (size: number): Uint8Array => {
  const bytes = new Uint8Array(Math.max(size, 8))
  bytes.set(new TextEncoder().encode('%PDF-1.7'), 0)
  for (let i = 8; i < bytes.length; i++) bytes[i] = (i * 17 + (i >> 7)) & 0xff
  return bytes
}

const readerFor = (bytes: Uint8Array) => {
  const calls: Array<{ readonly offset: number; readonly length: number }> = []
  return {
    calls,
    readChunk: (offset: number, length: number) => {
      calls.push({ offset, length })
      return Promise.resolve(toBase64(bytes.subarray(offset, offset + length)))
    },
  }
}

describe('isChatPictureMediaType', () => {
  it.each([
    ['image/png', true],
    ['image/jpeg; charset=binary', true],
    ['IMAGE/WEBP', true],
    ['image/gif', true],
    ['image/svg+xml', false],
    ['application/pdf', false],
    ['', false],
  ])('%s -> %s', (mediaType, expected) => {
    expect(isChatPictureMediaType(mediaType)).toBe(expected)
  })
})

describe('home gateway attachment client', () => {
  let cloudRelay: FakeCloudRelay
  let link: Link

  beforeEach(async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval'] })
    cloudRelay = new FakeCloudRelay()
    vi.stubGlobal('WebSocket', socketsOf(cloudRelay))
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
  })

  afterEach(() => {
    link.close()
    vi.unstubAllGlobals()
    vi.useRealTimers()
  })

  describe('uploadAttachment', () => {
    it('streams 192 KiB chunks, reports monotonic progress, and returns finalized chat image dimensions', async () => {
      const id = uuid(1)
      const png = makePng(640, 480, uploadChunkBytes * 2 + 12_345)
      const reader = readerFor(png)
      const progress: Array<readonly [number, number]> = []

      const uploading = uploadAttachment(link, {
        owner: { kind: 'chat', id: 's-1' },
        attachmentId: id,
        name: 'photo.png',
        size: png.length,
        isImage: true,
        readChunk: reader.readChunk,
        onProgress: (sent, total) => progress.push([sent, total]),
      })
      await vi.advanceTimersByTimeAsync(1)
      const result = await uploading

      expect(result).toEqual({
        attachmentId: id,
        bytes: png.length,
        mediaType: 'image/png',
        width: 640,
        height: 480,
      })
      expect(reader.calls).toEqual([
        { offset: 0, length: uploadChunkBytes },
        { offset: uploadChunkBytes, length: uploadChunkBytes },
        { offset: uploadChunkBytes * 2, length: 12_345 },
      ])
      expect(progress).toEqual([
        [0, png.length],
        [uploadChunkBytes, png.length],
        [uploadChunkBytes * 2, png.length],
        [png.length, png.length],
      ])
      expect(Buffer.compare(cloudRelay.attachments.get(id)!.bytes, png)).toBe(0)
      expect(cloudRelay.largestFromPhone).toBeLessThanOrEqual(64 << 10)
    })

    it('uploads empty 0-byte files without reading chunks and reports progress once', async () => {
      const id = uuid(2)
      const emptyReader = vi.fn(() => '')
      const progress: Array<readonly [number, number]> = []
      const done = uploadAttachment(link, {
        owner: { kind: 'ask', id: 'a-1' },
        attachmentId: id,
        name: 'empty.txt',
        size: 0,
        readChunk: emptyReader,
        onProgress: (sent, total) => progress.push([sent, total]),
      })
      await vi.advanceTimersByTimeAsync(1)
      expect(await done).toEqual({
        attachmentId: id,
        bytes: 0,
        mediaType: 'text/plain; charset=utf-8',
      })
      expect(emptyReader).not.toHaveBeenCalled()
      expect(progress).toEqual([[0, 0]])
    })

    it('enforces 50 MiB and 20 MiB chat picture limits before reading chunks or sending commands', async () => {
      const readChunk = vi.fn(() => '')
      await expect(
        uploadAttachment(link, {
          owner: { kind: 'ask', id: 'a-1' },
          attachmentId: uuid(3),
          name: 'movie.bin',
          size: maxAttachmentBytes + 1,
          readChunk,
        }),
      ).rejects.toBeInstanceOf(UploadRefused)

      await expect(
        uploadAttachment(link, {
          owner: { kind: 'chat', id: 's-1' },
          attachmentId: uuid(4),
          name: 'huge.png',
          size: maxChatPictureBytes + 1,
          isImage: true,
          readChunk,
        }),
      ).rejects.toBeInstanceOf(UploadRefused)

      await expect(
        uploadAttachment(link, {
          owner: { kind: 'chat', id: 's-1' },
          attachmentId: uuid(5),
          name: 'bad.bin',
          size: -1,
          readChunk,
        }),
      ).rejects.toBeInstanceOf(UploadRefused)

      expect(readChunk).not.toHaveBeenCalled()
      expect(cloudRelay.commands.filter((c) => c.cmd === 'attachment_put')).toEqual([])

      const startedChunks: Array<string> = []
      for (const [owner, id, isImage] of [
        [{ kind: 'chat', id: 's-1' } as const, uuid(6), false],
        [{ kind: 'ask', id: 'a-1' } as const, uuid(7), true],
      ] as const) {
        const controller = new AbortController()
        await expect(
          uploadAttachment(link, {
            owner,
            attachmentId: id,
            name: isImage ? 'huge.png' : 'big.pdf',
            size: maxChatPictureBytes + 1,
            isImage,
            signal: controller.signal,
            readChunk: () => {
              startedChunks.push(id)
              controller.abort()
              return ''
            },
          }),
        ).rejects.toBeInstanceOf(UploadAborted)
      }
      expect(startedChunks).toEqual([uuid(6), uuid(7)])
    })

    it('surfaces home attachment_put refusals as UploadRefused', async () => {
      const refused = uploadAttachment(link, {
        owner: { kind: 'chat', id: 's-1' },
        attachmentId: 'not-a-uuid',
        name: 'bad.txt',
        size: 4,
        readChunk: () => toBase64(new Uint8Array([1, 2, 3, 4])),
      }).catch((error: unknown) => error)
      await vi.advanceTimersByTimeAsync(1)
      expect(await refused).toBeInstanceOf(UploadRefused)
    })

    it('resumes across a reconnect from offset 0 by skipping chunks already stored on the home', async () => {
      const id = uuid(8)
      const pdf = makePdf(uploadChunkBytes * 2 + 50_000)
      const firstReader = readerFor(pdf)
      let putCount = 0
      cloudRelay.onCommand = (_socket, message) => {
        if (message.cmd === 'attachment_put') {
          putCount++
          if (putCount === 1) cloudRelay.holdAttachmentReplies = true
        }
      }

      const firstAttempt = uploadAttachment(link, {
        owner: { kind: 'chat', id: 's-1' },
        attachmentId: id,
        name: 'report.pdf',
        size: pdf.length,
        readChunk: firstReader.readChunk,
      }).catch((error: unknown) => error)

      await vi.advanceTimersByTimeAsync(1)
      expect(cloudRelay.heldAttachmentRequests).toHaveLength(1)
      expect(cloudRelay.attachments.get(id)!.bytes.length).toBe(uploadChunkBytes * 2)

      const socket = cloudRelay.sockets[0]!
      socket.homeGoesAway()
      await vi.advanceTimersByTimeAsync(1)
      const firstError = await firstAttempt
      expect(firstError).toBeInstanceOf(Error)
      expect(firstError).not.toBeInstanceOf(UploadRefused)
      expect(firstError).not.toBeInstanceOf(UploadAborted)

      cloudRelay.onCommand = undefined
      cloudRelay.holdAttachmentReplies = false
      cloudRelay.heldAttachmentRequests.length = 0
      socket.homeComesBack()
      await vi.advanceTimersByTimeAsync(1)

      const retryReader = readerFor(pdf)
      const retryProgress: Array<readonly [number, number]> = []
      const resumed = uploadAttachment(link, {
        owner: { kind: 'chat', id: 's-1' },
        attachmentId: id,
        name: 'report.pdf',
        size: pdf.length,
        readChunk: retryReader.readChunk,
        onProgress: (sent, total) => retryProgress.push([sent, total]),
      })
      await vi.advanceTimersByTimeAsync(1)

      expect(await resumed).toEqual({
        attachmentId: id,
        bytes: pdf.length,
        mediaType: 'application/pdf',
      })
      expect(retryReader.calls).toEqual([
        { offset: 0, length: uploadChunkBytes },
        { offset: uploadChunkBytes * 2, length: 50_000 },
      ])
      expect(retryProgress).toEqual([
        [0, pdf.length],
        [uploadChunkBytes * 2, pdf.length],
        [pdf.length, pdf.length],
      ])
      expect(Buffer.compare(cloudRelay.attachments.get(id)!.bytes, pdf)).toBe(0)
    })

    it('returns finalized metadata immediately when replaying from offset zero after a lost final reply (D8)', async () => {
      const id = uuid(9)
      const png = makePng(320, 240, uploadChunkBytes + 8_192)
      let putCount = 0
      cloudRelay.onCommand = (_socket, message) => {
        if (message.cmd === 'attachment_put') {
          putCount++
          if (putCount === 1) cloudRelay.holdAttachmentReplies = true
        }
      }

      const firstAttempt = uploadAttachment(link, {
        owner: { kind: 'chat', id: 's-1' },
        attachmentId: id,
        name: 'diagram.png',
        size: png.length,
        isImage: true,
        readChunk: readerFor(png).readChunk,
      }).catch((error: unknown) => error)

      await vi.advanceTimersByTimeAsync(1)
      expect(cloudRelay.attachments.get(id)!.state).toBe('ready')
      expect(cloudRelay.heldAttachmentRequests).toHaveLength(1)

      const socket = cloudRelay.sockets[0]!
      socket.homeGoesAway()
      await vi.advanceTimersByTimeAsync(1)
      expect(await firstAttempt).toBeInstanceOf(Error)

      cloudRelay.onCommand = undefined
      cloudRelay.holdAttachmentReplies = false
      cloudRelay.heldAttachmentRequests.length = 0
      socket.homeComesBack()
      await vi.advanceTimersByTimeAsync(1)

      const replayReader = readerFor(png)
      const replayProgress: Array<readonly [number, number]> = []
      const replayed = uploadAttachment(link, {
        owner: { kind: 'chat', id: 's-1' },
        attachmentId: id,
        name: 'diagram.png',
        size: png.length,
        isImage: true,
        readChunk: replayReader.readChunk,
        onProgress: (sent, total) => replayProgress.push([sent, total]),
      })
      await vi.advanceTimersByTimeAsync(1)

      expect(await replayed).toEqual({
        attachmentId: id,
        bytes: png.length,
        mediaType: 'image/png',
        width: 320,
        height: 240,
      })
      expect(replayReader.calls).toEqual([{ offset: 0, length: uploadChunkBytes }])
      expect(replayProgress).toEqual([
        [0, png.length],
        [png.length, png.length],
      ])
    })

    it('honors AbortSignal before start and mid-transfer, and supports explicit discard', async () => {
      const preAborted = new AbortController()
      preAborted.abort()
      const readChunk = vi.fn(() => '')
      await expect(
        uploadAttachment(link, {
          owner: { kind: 'chat', id: 's-1' },
          attachmentId: uuid(10),
          name: 'a.pdf',
          size: 100,
          readChunk,
          signal: preAborted.signal,
        }),
      ).rejects.toBeInstanceOf(UploadAborted)
      expect(readChunk).not.toHaveBeenCalled()

      const id = uuid(11)
      const pdf = makePdf(uploadChunkBytes * 2)
      cloudRelay.holdAttachmentReplies = true
      const controller = new AbortController()
      const reader = readerFor(pdf)
      const aborted = uploadAttachment(link, {
        owner: { kind: 'chat', id: 's-1' },
        attachmentId: id,
        name: 'long.pdf',
        size: pdf.length,
        readChunk: reader.readChunk,
        signal: controller.signal,
      }).catch((error: unknown) => error)

      await vi.advanceTimersByTimeAsync(1)
      expect(cloudRelay.heldAttachmentRequests).toHaveLength(1)
      controller.abort()
      expect(await aborted).toBeInstanceOf(UploadAborted)
      expect(reader.calls).toHaveLength(1)
      expect(cloudRelay.commands.filter((c) => c.cmd === 'attachment_discard')).toEqual([])

      cloudRelay.holdAttachmentReplies = false
      cloudRelay.heldAttachmentRequests.length = 0
      const discarded = discardAttachment(link, id)
      await vi.advanceTimersByTimeAsync(1)
      await discarded
      expect(cloudRelay.attachments.get(id)!.state).toBe('discarded')

      const reuploadDiscarded = uploadAttachment(link, {
        owner: { kind: 'chat', id: 's-1' },
        attachmentId: id,
        name: 'long.pdf',
        size: pdf.length,
        readChunk: readerFor(pdf).readChunk,
      }).catch((error: unknown) => error)
      await vi.advanceTimersByTimeAsync(1)
      expect(await reuploadDiscarded).toBeInstanceOf(UploadRefused)
    })
  })

  describe('bringChatFile', () => {
    const uploadPdf = async (attachmentId: string, sessionId = 's-1', name = 'report.pdf') => {
      const pdf = makePdf(4096)
      const done = uploadAttachment(link, {
        owner: { kind: 'chat', id: sessionId },
        attachmentId,
        name,
        size: pdf.length,
        readChunk: readerFor(pdf).readChunk,
      })
      await vi.advanceTimersByTimeAsync(1)
      await done
    }

    it('returns the brought path and immediately discards the temporary home upload', async () => {
      const id = uuid(12)
      await uploadPdf(id)
      const bringing = bringChatFile(link, 's-1', id)
      await vi.advanceTimersByTimeAsync(1)
      const path = await bringing

      expect(broughtName(path)).toBe('report.pdf')
      expect(cloudRelay.attachments.get(id)!.state).toBe('discarded')
      expect(cloudRelay.commands.filter((c) => c.cmd === 'attachment_discard')).toMatchObject([
        { attachment_id: id },
      ])
    })

    it('does not fail a successful bring when post-bring cleanup discard fails', async () => {
      const id = uuid(13)
      await uploadPdf(id)
      cloudRelay.attachmentDiscardError = 'storage busy'

      const bringing = bringChatFile(link, 's-1', id)
      await vi.advanceTimersByTimeAsync(1)
      const path = await bringing

      expect(broughtName(path)).toBe('report.pdf')
      expect(cloudRelay.commands.filter((c) => c.cmd === 'attachment_discard')).toHaveLength(1)
    })

    it('keeps the home upload for retry on transfer failure or dropped reply (D8)', async () => {
      const id = uuid(14)
      await uploadPdf(id)

      cloudRelay.chatFileBringError = 'outpost unreachable'
      const failedBring = bringChatFile(link, 's-1', id).catch((error: unknown) => error)
      await vi.advanceTimersByTimeAsync(1)
      expect(await failedBring).toBeInstanceOf(UploadRefused)
      expect(cloudRelay.attachments.get(id)!.state).toBe('ready')
      expect(cloudRelay.commands.filter((c) => c.cmd === 'attachment_discard')).toEqual([])

      cloudRelay.chatFileBringError = undefined
      cloudRelay.holdAttachmentReplies = true
      const droppedBring = bringChatFile(link, 's-1', id).catch((error: unknown) => error)
      await vi.advanceTimersByTimeAsync(1)
      expect(cloudRelay.heldAttachmentRequests).toHaveLength(1)
      const cachedPath = cloudRelay.attachments.get(id)!.broughtPath!
      expect(broughtName(cachedPath)).toBe('report.pdf')

      const socket = cloudRelay.sockets[0]!
      socket.homeGoesAway()
      await vi.advanceTimersByTimeAsync(1)
      expect(await droppedBring).toBeInstanceOf(Error)
      expect(cloudRelay.attachments.get(id)!.state).toBe('ready')
      expect(cloudRelay.commands.filter((c) => c.cmd === 'attachment_discard')).toEqual([])

      cloudRelay.holdAttachmentReplies = false
      cloudRelay.heldAttachmentRequests.length = 0
      socket.homeComesBack()
      await vi.advanceTimersByTimeAsync(1)

      const retried = bringChatFile(link, 's-1', id)
      await vi.advanceTimersByTimeAsync(1)
      expect(await retried).toBe(cachedPath)
      expect(cloudRelay.attachments.get(id)!.state).toBe('discarded')
    })
  })

  describe('ask attachment upload and ask_answer submission', () => {
    it('uploads ask attachments, submits ask_answer via FakeCloudRelay, and surfaces discard refusal once committed', async () => {
      const shotId = uuid(15)
      const logId = uuid(16)
      const shot = makePng(100, 80, 512)
      const log = makePdf(1024)
      const p1 = uploadAttachment(link, {
        owner: { kind: 'ask', id: 'a-1' },
        attachmentId: shotId,
        name: 'shot.png',
        size: shot.length,
        readChunk: readerFor(shot).readChunk,
      })
      const p2 = uploadAttachment(link, {
        owner: { kind: 'ask', id: 'a-1' },
        attachmentId: logId,
        name: 'debug.pdf',
        size: log.length,
        readChunk: readerFor(log).readChunk,
      })
      await vi.advanceTimersByTimeAsync(1)
      const [shotPut, logPut] = await Promise.all([p1, p2])
      expect(shotPut.width).toBeUndefined()
      expect(logPut.mediaType).toBe('application/pdf')

      const ask: PhoneAsk = {
        id: 'a-1',
        sessionId: 's-1',
        subject: 'Attach a screenshot',
        parts: [
          {
            markdown: null,
            amendedAt: null,
            question: {
              key: 'shot',
              kind: 'file',
              prompt: 'Screenshot',
              context: null,
              choices: [],
              recommended: null,
              default: null,
              when: [],
              number: null,
            },
          },
        ],
        createdAt: 0,
        seedSlug: null,
        seedTitle: null,
        crewMember: null,
        bot: null,
        chief: false,
        stranded: false,
        re: null,
        reply: null,
        tooLarge: null,
        files: [],
        commands: [],
        runsAt: null,
        commandBlocks: null,
      }
      const draft = {
        ...emptyDraft,
        answers: {
          shot: {
            ...emptyAnswer('shot'),
            attachments: [
              {
                id: shotId,
                name: 'shot.png',
                size: shot.length,
                mediaType: 'image/png',
                isImage: true,
                localUri: 'file:///uploads/shot.png',
                status: 'ready' as const,
                progress: shot.length,
                error: null,
              },
            ],
          },
        },
        note: 'See debug log',
        attachments: [
          {
            id: logId,
            name: 'debug.pdf',
            size: log.length,
            mediaType: 'application/pdf',
            isImage: false,
            localUri: 'file:///uploads/debug.pdf',
            status: 'ready' as const,
            progress: log.length,
            error: null,
          },
        ],
      }

      const answerReply = link.request({
        cmd: 'ask_answer',
        ask_id: ask.id,
        answers: draftAnswers(ask, draft),
        note: draft.note,
        attachments: draftNoteAttachments(draft),
      })
      await vi.advanceTimersByTimeAsync(1)
      expect(await answerReply).toMatchObject({ event: 'ask_answer_result', ask_id: 'a-1' })
      expect(cloudRelay.askAnswers).toEqual([
        {
          askId: 'a-1',
          answers: [{ key: 'shot', picked: [], attachments: [shotId] }],
          note: 'See debug log',
          attachments: [logId],
        },
      ])

      const discardCommitted = discardAttachment(link, shotId).catch((error: unknown) => error)
      await vi.advanceTimersByTimeAsync(1)
      expect(await discardCommitted).toBeInstanceOf(UploadRefused)
    })
  })
})
