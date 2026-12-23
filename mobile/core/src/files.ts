import { BROUGHT_FILES_FOLDER } from './goValues.generated'
import type { HomeGatewayFileOpened, HomeGatewayFileShownBy } from './homeGateway/generated'
import type { Link } from './link'

// A binary frame carries at most 65,476 bytes beside a 36-byte request id.
export const fileChunkBytes = 60 << 10

// Over Attn Cloud, 5.2 MB took 1.5 s with 1 chunk on its way, 0.33 s with 4 and 0.22 s with 8. The link's other requests
// took 12 ms with 4 and 19 ms with 8, against 11 ms on an idle link.
export const fileChunkWindow = 4

// The home refused the file: only a person who asks again can change the answer. Any other failure is the connection's.
export class FileRefused extends Error {}

export class FileLeft extends Error {}

export type FileLink = { readonly shownBy: HomeGatewayFileShownBy; readonly target: string }

/** Where a file is saved. `bytes` is what an earlier transfer of the same version left there. */
export type SavedPart = { readonly bytes: number; readonly append: (bytes: Uint8Array) => void }

const readChunk = async (link: Link, file: string, offset: number, length: number): Promise<Uint8Array> => {
  const reply = await link.request({ cmd: 'file_chunk', file, offset, length })
  if (reply.event === 'file_error') throw new FileRefused(reply.message)
  if (reply.event !== 'file_bytes') throw new Error(`the home answered ${reply.event} to file_chunk`)
  if (reply.bytes.length !== length)
    throw new Error(`the home sent ${reply.bytes.length} of ${length} bytes at ${offset}`)
  return reply.bytes
}

export const fetchFile = async (
  link: Link,
  { shownBy, target }: FileLink,
  saveTo: (opened: HomeGatewayFileOpened) => SavedPart,
  received: (bytes: number) => void,
  left: AbortSignal,
): Promise<void> => {
  const opened = await link.request({ cmd: 'file_open', shown_by: shownBy, target })
  if (opened.event === 'file_error') throw new FileRefused(opened.message)
  if (opened.event !== 'file_opened') throw new Error(`the home answered ${opened.event} to file_open`)
  try {
    if (left.aborted) throw new FileLeft()
    const part = saveTo(opened)
    let saved = part.bytes
    let asked = saved
    received(saved)
    const onTheirWay: Array<Promise<Uint8Array>> = []
    while (saved < opened.bytes) {
      while (asked < opened.bytes && onTheirWay.length < fileChunkWindow) {
        const length = Math.min(fileChunkBytes, opened.bytes - asked)
        const chunk = readChunk(link, opened.file, asked, length)
        chunk.catch(() => {})
        onTheirWay.push(chunk)
        asked += length
      }
      const bytes = await onTheirWay.shift()!
      if (left.aborted) throw new FileLeft()
      part.append(bytes)
      saved += bytes.length
      received(saved)
    }
  } finally {
    link.closeFile(opened.file)
  }
}

const scheme = /^([A-Za-z][A-Za-z0-9+.-]*):/
const line = /(:[0-9]{1,7}){1,2}$/

const namesLineOfFile = (target: string) => {
  const path = target.replace(line, '')
  return path !== target && !path.includes('://') && /[/]|^~|\.[^./]+$/.test(path)
}

/** Says whether a link written in a chat or a seed leads to a file, and not to a page on the web. */
export const isFileLink = (target: string): boolean => {
  const written = target.trim()
  if (written === '' || written.startsWith('#') || written.startsWith('//')) return false
  const named = scheme.exec(written)
  return named === null || named[1]!.toLowerCase() === 'file' || namesLineOfFile(written)
}

/** The name of a file that a person brought to a machine, when `path` is its place in that machine's cache. */
export const broughtName = (path: string): string | null => {
  const [machine, held, ...more] = path.split(`/${BROUGHT_FILES_FOLDER}/`)
  if (held === undefined || more.length > 0 || !machine!.startsWith('/')) return null
  const [, version, name, ...deeper] = held.split('/')
  return name && deeper.length === 0 && /^[0-9a-f]{64}$/i.test(version!) ? name : null
}

/** A message as its writer saw it: a file they dropped on the chat stands there by its name. */
export const withBroughtNames = (text: string): string =>
  text.includes(BROUGHT_FILES_FOLDER)
    ? text.replace(/(`+)([^`]+)\1/g, (code, _, path: string) => broughtName(path.trim()) ?? code)
    : text
