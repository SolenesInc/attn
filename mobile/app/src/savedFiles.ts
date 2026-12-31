import { sha256 } from '@noble/hashes/sha2.js'
import { bytesToHex } from '@noble/hashes/utils.js'
import { type FileLink, type SavedPart } from 'attn-phone-core/files'
import { HomeGatewayFileKind, type HomeGatewayFileOpened } from 'attn-phone-core/homeGateway/generated'
import { Schema } from 'effect'
import type * as native from './native'

type NativeFiles = Pick<
  ReturnType<typeof native.files>,
  'held' | 'append' | 'rename' | 'remove' | 'uri' | 'openedAt'
>

// The time that the user chose for the copies a home keeps (ask a-8qvc6n), so that a phone keeps none longer.
export const fileKeptMs = 7 * 24 * 60 * 60 * 1000

export const OpenedFile = Schema.Struct({
  name: Schema.String,
  kind: Schema.Enum(HomeGatewayFileKind),
  mediaType: Schema.String,
  bytes: Schema.Finite,
  copyMadeAt: Schema.NullOr(Schema.Finite),
  /** The file's path in the Notebook, when it was opened there. */
  notebookPath: Schema.optionalKey(Schema.String),
  /** The file's path among those of the session that showed it, when it takes comments there. */
  sessionPath: Schema.optionalKey(Schema.String),
})
export type OpenedFile = typeof OpenedFile.Type

export const SavedFile = Schema.Struct({
  ...OpenedFile.fields,
  path: Schema.String,
  uri: Schema.String,
  keptUntil: Schema.Finite,
})
export type SavedFile = typeof SavedFile.Type

const hashed = (text: string) => bytesToHex(sha256(new TextEncoder().encode(text))).slice(0, 32)

export const folderOf = (pairingId: string) => hashed(pairingId)

export const draftPath = ({
  pairingId,
  sessionId,
}: {
  readonly pairingId: string
  readonly sessionId: string
}) => `${folderOf(pairingId)}/${hashed(sessionId)}.json`

export const commentPath = (pairingId: string, id: string) =>
  `${folderOf(pairingId)}/comment-${hashed(id)}.json`

export const reviewPath = (pairingId: string, plan: string) =>
  `${folderOf(pairingId)}/review-${hashed(plan)}.json`

export const logosFolder = 'logos'

const logoHashPattern = /^[0-9a-fA-F]{1,128}$/
const pngMagic = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a] as const
const maxLogoPngBytes = 256 << 10

export const validLogoHash = (hash: string): boolean => logoHashPattern.test(hash)

export const isPngBytes = (bytes: Uint8Array): boolean =>
  bytes.length >= pngMagic.length && pngMagic.every((byte, at) => bytes[at] === byte)

export const logoPath = (hash: string) => `${logosFolder}/${hash.toLowerCase()}.png`

export const readCachedLogo = async (
  files: Pick<NativeFiles, 'held' | 'openedAt'> & {
    readonly read: (path: string, atMost: number) => Promise<Uint8Array>
  },
  hash: string,
  now: number,
): Promise<Uint8Array | null> => {
  if (!validLogoHash(hash)) return null
  const path = logoPath(hash)
  const size = files.held(path)
  if (size <= 0 || size > maxLogoPngBytes) return null
  const bytes = await files.read(path, size)
  if (!isPngBytes(bytes)) return null
  try {
    files.openedAt(path, now)
  } catch {}
  return bytes
}

export const saveLogoPng = (files: NativeFiles, hash: string, bytes: Uint8Array, now: number): boolean => {
  if (!validLogoHash(hash) || !isPngBytes(bytes)) return false
  const path = logoPath(hash)
  const arriving = `${path}.part`
  files.remove(arriving)
  files.append(arriving, bytes)
  files.remove(path)
  files.rename(arriving, path)
  try {
    files.openedAt(path, now)
  } catch {}
  return true
}

/** Where a phone keeps what a module's screen changed or sends, until the home has it. */
export const keptPath = (pairingId: string, id: string) => `${folderOf(pairingId)}/kept-${hashed(id)}.json`

/** Where a phone remembers a module, or one part of its data, to show it without a connection. */
export const rememberedPath = (pairingId: string, id: string) =>
  `${folderOf(pairingId)}/module-${hashed(id)}.json`

const openedFile = (opened: HomeGatewayFileOpened): OpenedFile => ({
  name: opened.name,
  kind: opened.kind,
  mediaType: opened.media_type,
  bytes: opened.bytes,
  copyMadeAt: opened.copy_made_at?.getTime() ?? null,
  ...(opened.notebook_path === undefined ? {} : { notebookPath: opened.notebook_path }),
  ...(opened.session_path === undefined ? {} : { sessionPath: opened.session_path }),
})

const savedName = ({ name, media_type }: HomeGatewayFileOpened) => {
  const plain = name.replace(/[/\0]/g, '_').replace(/^\.+/, '') || 'file'
  return media_type === 'image/jpeg' && /\.png$/i.test(plain) ? plain.replace(/\.png$/i, '.jpg') : plain
}

const writing = <A>(name: string, write: () => A): A => {
  try {
    return write()
  } catch (error) {
    console.error('attn could not save a file on this phone', error)
    throw new Error(`This phone could not save ${name}. Check that it has free space.`)
  }
}

export type Saving = {
  readonly file: OpenedFile
  readonly part: SavedPart
  readonly finish: (now: number) => SavedFile
}

export const saving = (
  files: NativeFiles,
  pairingId: string,
  link: FileLink,
  opened: HomeGatewayFileOpened,
): Saving => {
  const file = openedFile(opened)
  const name = savedName(opened)
  const folder = `${folderOf(pairingId)}/${hashed(JSON.stringify([link.shownBy, link.target, opened.version, name]))}`
  const path = `${folder}/${name}`
  const arriving = `${folder}.part`
  const whole = files.held(path) === opened.bytes
  if (!whole)
    writing(file.name, () => {
      if (files.held(arriving) > opened.bytes) files.remove(arriving)
      files.append(arriving, new Uint8Array(0))
    })
  return {
    file,
    part: {
      bytes: whole ? opened.bytes : files.held(arriving),
      append: (bytes) => writing(file.name, () => files.append(arriving, bytes)),
    },
    finish: (now) =>
      writing(file.name, () => {
        if (!whole) {
          files.remove(path)
          files.rename(arriving, path)
        }
        files.openedAt(folder, now)
        return { ...file, path, uri: files.uri(path), keptUntil: now + fileKeptMs }
      }),
  }
}
