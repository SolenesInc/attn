import { it as effectIt } from '@effect/vitest'
import { toBase64Url } from 'attn-phone-core/bytes'
import { fileChunkBytes } from 'attn-phone-core/files'
import {
  HomeGatewayFileKind,
  HomeGatewayFileOpenedEvent,
  type HomeGatewayFileOpened,
} from 'attn-phone-core/homeGateway/generated'
import { homeFilesApi } from 'attn-phone-core/link'
import { FakeCloudRelay, socketsOf } from 'attn-phone-core/test/fakeCloudRelay'
import * as nobleCrypto from 'attn-phone-core/test/nobleCrypto'
import { byteDifference } from 'attn-phone-core/test/sameBytes'
import { Effect, Fiber, Queue, Stream } from 'effect'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { Phone, type FileNews } from './Phone'
import { fileKeptMs, folderOf, readCachedLogo, saveLogoPng, saving } from './savedFiles'

const phoneFiles = () => {
  const held = new Map<string, Array<number>>()
  const opened = new Map<string, number>()
  return {
    paths: () => [...held.keys()],
    bytesOf: (path: string) => held.get(path),
    put: (path: string, bytes: Array<number>) => void held.set(path, bytes),
    opened,
    held: (path: string) => held.get(path)?.length ?? -1,
    append: (path: string, bytes: Uint8Array) => void held.set(path, [...(held.get(path) ?? []), ...bytes]),
    remove: (path: string) => void held.delete(path),
    rename: (path: string, to: string) => {
      if (held.has(to)) throw new Error(`“${path}” couldn’t be moved to “${to}”`)
      held.set(to, held.get(path)!)
      held.delete(path)
    },
    uri: (path: string) => `file:///${path}`,
    openedAt: (folder: string, at: number) => void opened.set(folder, at),
    read: async (path: string, atMost: number) => Uint8Array.from((held.get(path) ?? []).slice(0, atMost)),
  }
}

const report: HomeGatewayFileOpened = {
  event: HomeGatewayFileOpenedEvent.FileOpened,
  request_id: 'r-1',
  file: 'f-1',
  name: 'report.pdf',
  kind: HomeGatewayFileKind.PDF,
  media_type: 'application/pdf',
  bytes: 4,
  version: 'v-1',
}
const link = { shownBy: { ask_id: 'a-1' }, target: 'report.pdf' }
const now = 1_800_000_000_000

describe('a file saved on the phone', () => {
  it('goes on from the part that a dropped transfer left, and is whole at the next opening', () => {
    const files = phoneFiles()
    saving(files, 'home', link, report).part.append(new Uint8Array(3))

    const resumed = saving(files, 'home', link, report)
    expect(resumed.part.bytes).toBe(3)
    resumed.part.append(new Uint8Array(1))
    const saved = resumed.finish(now)
    expect(saved.keptUntil).toBe(now + fileKeptMs)
    expect(files.paths()).toEqual([saved.path])

    const again = saving(files, 'home', link, report)
    expect(again.part.bytes).toBe(report.bytes)
    again.finish(now + 5)
    expect([...files.opened.values()]).toEqual([now + 5])
  })

  it('starts again when the saved part is longer than the file', () => {
    const files = phoneFiles()
    saving(files, 'home', link, report).part.append(new Uint8Array(5))

    const { part, finish } = saving(files, 'home', link, report)
    expect(part.bytes).toBe(0)
    part.append(Uint8Array.of(1, 2, 3, 4))
    expect(files.bytesOf(finish(now).path)).toEqual([1, 2, 3, 4])
  })

  it('puts a finished file in the place of one with a wrong size', () => {
    const files = phoneFiles()
    const { path } = saving(files, 'home', link, { ...report, bytes: 0 }).finish(now)
    files.put(path, [9, 9, 9, 9, 9, 9])

    const { part, finish } = saving(files, 'home', link, report)
    part.append(Uint8Array.of(1, 2, 3, 4))
    finish(now)
    expect(files.bytesOf(path)).toEqual([1, 2, 3, 4])
    expect(files.paths()).toEqual([path])
  })

  it('keeps another version of the file, another link and another home apart', () => {
    const files = phoneFiles()
    const pathOf = (...[pairing, from, opened]: [string, typeof link, HomeGatewayFileOpened]) => {
      const { part, finish } = saving(files, pairing, from, opened)
      if (part.bytes === 0) part.append(new Uint8Array(opened.bytes))
      return finish(now).path
    }
    const paths = [
      pathOf('home', link, report),
      pathOf('home', link, { ...report, version: 'v-2' }),
      pathOf('home', { ...link, target: 'old/report.pdf' }, report),
      pathOf('work', link, report),
    ]
    expect(new Set(paths).size).toBe(4)
    expect(paths.map((path) => path.split('/')[0])).toEqual(['home', 'home', 'home', 'work'].map(folderOf))
  })

  it('saves an empty file', () => {
    const files = phoneFiles()
    const saved = saving(files, 'home', link, { ...report, bytes: 0 }).finish(now)
    expect(files.held(saved.path)).toBe(0)
  })

  it.each([
    ['../../secrets', 'text/plain', '_.._secrets'],
    ['.env', 'text/plain', 'env'],
    ['..', 'text/plain', 'file'],
    ['shot.png', 'image/jpeg', 'shot.jpg'],
    ['shot.png', 'image/png', 'shot.png'],
  ])('saves %s of type %s as %s', (name, media_type, savedAs) => {
    const files = phoneFiles()
    const { path } = saving(files, 'home', link, { ...report, name, media_type, bytes: 0 }).finish(now)
    expect(path.split('/').slice(2)).toEqual([savedAs])
  })
})

const run = Uint8Array.from({ length: fileChunkBytes * 9 + 7 }, (_, i) => (i * 7) % 256)

const chunkFrame = (requestId: string, bytes: Iterable<number>) => {
  const id = new TextEncoder().encode(requestId)
  return Uint8Array.from([0x06, id.length, ...id, ...bytes])
}

type OpenedFileStream = {
  readonly until: (seen: (news: FileNews) => boolean) => Effect.Effect<FileNews>
  readonly leave: Effect.Effect<void>
}

const onPairedPhone = <E>(
  body: (world: {
    readonly files: ReturnType<typeof phoneFiles>
    readonly open: (target: string) => Effect.Effect<OpenedFileStream>
    readonly holdChunks: () => void
    readonly releaseChunks: (atMost?: number) => void
  }) => Effect.Effect<void, E>,
) =>
  Effect.gen(function* () {
    const files = phoneFiles()
    const cloudRelay = new FakeCloudRelay()
    cloudRelay.welcomeApi = homeFilesApi
    let holds = false
    const held: Array<() => void> = []
    cloudRelay.onCommand = (socket, message) => {
      const request_id = String(message['request_id'])
      if (message.cmd === 'file_open')
        socket.toPhone({
          event: 'file_opened',
          request_id,
          file: request_id,
          name: 'run.mp4',
          kind: 'video',
          media_type: 'video/mp4',
          bytes: run.length,
          version: 'v-1',
        })
      if (message.cmd === 'file_chunk') {
        const offset = Number(message['offset'])
        const bytes = run.slice(offset, offset + Number(message['length']))
        const answer = () => socket.toPhoneBytes(chunkFrame(request_id, bytes))
        if (holds) held.push(answer)
        else answer()
      }
    }
    vi.stubGlobal('WebSocket', socketsOf(cloudRelay))
    vi.stubGlobal('expo', {
      modules: {
        AttnCrypto: nobleCrypto,
        AttnKeychain: { get: async () => null, set: async () => {} },
        AttnFiles: files,
      },
    })
    yield* Effect.scoped(
      Effect.gen(function* () {
        const phone = yield* Phone
        const online = yield* Queue.unbounded<void>()
        yield* phone
          .link({
            id: 'home',
            cloud: 'https://cloud.example',
            homeId: 'home',
            homeNoisePub: toBase64Url(cloudRelay.homeNoisePub),
            homeName: 'Mac',
            profileId: 'p',
            pairedAt: 1,
          })
          .pipe(
            Stream.runForEach((event) =>
              event._tag === 'Welcomed' ? Queue.offer(online, undefined) : Effect.void,
            ),
            Effect.forkScoped,
          )
        yield* Queue.take(online)
        yield* body({
          files,
          holdChunks: () => void (holds = true),
          releaseChunks: (atMost = Infinity) => {
            if (atMost === Infinity) holds = false
            for (const answer of held.splice(0, atMost)) answer()
          },
          open: (target) =>
            Effect.gen(function* () {
              const told = yield* Queue.unbounded<FileNews>()
              const screen = yield* phone.openFile('home', { shownBy: { ask_id: 'a-1' }, target }).pipe(
                Stream.runForEach((news) => Queue.offer(told, news)),
                Effect.forkDetach,
              )
              const until = (seen: (news: FileNews) => boolean): Effect.Effect<FileNews> =>
                Effect.filterOrElse(Queue.take(told), seen, () => until(seen))
              return { until, leave: Fiber.interrupt(screen) }
            }),
        })
      }),
    ).pipe(Effect.provide(Phone.layer))
  })

const received =
  (bytes: number) =>
  (news: FileNews): boolean =>
    news._tag === 'Receiving' && news.received === bytes
const ended = (news: FileNews) => news._tag !== 'Receiving'

describe('a file on its way to the phone', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  effectIt.live('goes on whole for every screen that shows it, when one of them closes', () =>
    onPairedPhone(({ files, open, holdChunks, releaseChunks }) =>
      Effect.gen(function* () {
        holdChunks()
        const first = yield* open('run.mp4')
        yield* first.until(received(0))
        releaseChunks(1)
        yield* first.until(received(fileChunkBytes))
        const second = yield* open('run.mp4')
        const third = yield* open('run.mp4')
        yield* second.until(received(fileChunkBytes))
        yield* first.leave
        releaseChunks()

        const saved = yield* second.until(ended)
        if (saved._tag !== 'Saved') throw new Error(`the second screen heard ${JSON.stringify(saved)}`)
        expect(yield* third.until(ended)).toEqual(saved)
        expect(files.paths()).toEqual([saved.file.path])
        const savedBytes = files.bytesOf(saved.file.path)
        expect(savedBytes).toBeDefined()
        expect(byteDifference(Uint8Array.from(savedBytes!), run)).toBeNull()
      }),
    ),
  )

  effectIt.live('stops arriving when its screen is left', () =>
    onPairedPhone(({ files, open, holdChunks, releaseChunks }) =>
      Effect.gen(function* () {
        holdChunks()
        const left = yield* open('left.mp4')
        yield* left.until(received(0))
        releaseChunks(1)
        yield* left.until(received(fileChunkBytes))
        yield* left.leave
        releaseChunks()

        const next = yield* open('next.mp4')
        yield* next.until(ended)
        const parts = files.paths().filter((path) => path.endsWith('.part'))
        expect(parts.map((path) => files.held(path))).toEqual([fileChunkBytes])
      }),
    ),
  )

  effectIt.live('says in a sentence that the phone could not save it, and opens it at the next try', () =>
    onPairedPhone(({ files, open }) =>
      Effect.gen(function* () {
        vi.spyOn(console, 'error').mockImplementation(() => {})
        vi.spyOn(files, 'rename').mockImplementationOnce((path) => {
          throw new Error(`“${path}” couldn’t be moved`)
        })
        const failed = yield* Effect.flatMap(open('run.mp4'), ({ until }) => until(ended))
        expect(failed).toMatchObject({ _tag: 'Failed', refused: false })
        expect(failed).toHaveProperty('message', expect.stringMatching(/^[^“]*run\.mp4[^“]*$/))
        const retried = yield* Effect.flatMap(open('run.mp4'), ({ until }) => until(ended))
        expect(retried).toMatchObject({ _tag: 'Saved' })
      }),
    ),
  )
})

describe('a harness logo cached on the phone', () => {
  it('saves valid PNGs by content hash, reads them back on hit, and rejects invalid hashes or bytes', async () => {
    const files = phoneFiles()
    const hash = 'ABCDEF0123456789'
    const png = Uint8Array.of(0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00)

    expect(await readCachedLogo(files, hash, now)).toBeNull()
    expect(saveLogoPng(files, hash, png, now)).toBe(true)
    expect(files.paths()).toEqual(['logos/abcdef0123456789.png'])
    expect(files.opened.get('logos/abcdef0123456789.png')).toBe(now)

    expect(await readCachedLogo(files, hash, now + 50)).toEqual(png)
    expect(files.opened.get('logos/abcdef0123456789.png')).toBe(now + 50)

    for (const bad of ['', '../evil', 'logos/abc', 'not-hex!', 'a'.repeat(129)]) {
      expect(saveLogoPng(files, bad, png, now)).toBe(false)
      expect(await readCachedLogo(files, bad, now)).toBeNull()
    }
    expect(saveLogoPng(files, hash, new Uint8Array(0), now)).toBe(false)
    expect(saveLogoPng(files, hash, Uint8Array.of(1, 2, 3, 4, 5, 6, 7, 8), now)).toBe(false)
  })
})
