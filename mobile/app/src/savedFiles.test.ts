import {
  HomeGatewayFileKind,
  HomeGatewayFileOpenedEvent,
  type HomeGatewayFileOpened,
} from 'attn-phone-core/homeGateway/generated'
import { describe, expect, it } from 'vitest'
import { fileKeptMs, folderOf, saving } from './savedFiles'

const phoneFiles = () => {
  const held = new Map<string, Array<number>>()
  const opened = new Map<string, number>()
  return {
    paths: () => [...held.keys()],
    opened,
    held: (path: string) => held.get(path)?.length ?? -1,
    append: (path: string, bytes: Uint8Array) => void held.set(path, [...(held.get(path) ?? []), ...bytes]),
    rename: (path: string, to: string) => {
      held.set(to, held.get(path)!)
      held.delete(path)
    },
    uri: (path: string) => `file:///${path}`,
    openedAt: (folder: string, at: number) => void opened.set(folder, at),
    read: () => Promise.reject(new Error('unread')),
    prune: () => Promise.resolve(),
    play: () => Promise.resolve(true),
    open: () => Promise.resolve(true),
    share: () => Promise.resolve(),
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
