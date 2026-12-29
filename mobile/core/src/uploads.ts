import type { Command, Link, Reply } from './link'

export const uploadChunkBytes = 192 * 1024
export const maxAttachmentBytes = 50 * 1024 * 1024
export const maxChatPictureBytes = 20 * 1024 * 1024

export class UploadRefused extends Error {}

export class UploadAborted extends Error {}

export type UploadLink = Pick<Link, 'request'>

export type AttachmentOwner = {
  readonly kind: 'chat' | 'ask'
  readonly id: string
}

export type UploadAttachmentOptions = {
  readonly owner: AttachmentOwner
  readonly attachmentId: string
  readonly name: string
  readonly size: number
  readonly isImage?: boolean
  readonly readChunk: (offset: number, length: number) => Promise<string> | string
  readonly onProgress?: (sent: number, total: number) => void
  readonly signal?: AbortSignal
}

export type UploadedAttachment = {
  readonly attachmentId: string
  readonly bytes: number
  readonly mediaType: string
  readonly width?: number
  readonly height?: number
}

const chatPictureMediaTypes = new Set(['image/png', 'image/jpeg', 'image/webp', 'image/gif'])

export const isChatPictureMediaType = (mediaType: string): boolean =>
  chatPictureMediaTypes.has(mediaType.split(';')[0]?.trim().toLowerCase() ?? '')

const withAbort = <T>(work: Promise<T>, signal: AbortSignal | undefined): Promise<T> => {
  if (signal?.aborted) {
    work.catch(() => {})
    return Promise.reject(new UploadAborted('Upload cancelled'))
  }
  if (!signal) return work
  return new Promise<T>((resolve, reject) => {
    const onAbort = () => {
      work.catch(() => {})
      reject(new UploadAborted('Upload cancelled'))
    }
    signal.addEventListener('abort', onAbort, { once: true })
    work.then(
      (value) => {
        signal.removeEventListener('abort', onAbort)
        if (signal.aborted) reject(new UploadAborted('Upload cancelled'))
        else resolve(value)
      },
      (error: unknown) => {
        signal.removeEventListener('abort', onAbort)
        if (signal.aborted) reject(new UploadAborted('Upload cancelled'))
        else reject(error)
      },
    )
  })
}

const requestWithAbort = (
  link: UploadLink,
  command: Command,
  signal: AbortSignal | undefined,
): Promise<Reply> => {
  if (signal?.aborted) return Promise.reject(new UploadAborted('Upload cancelled'))
  return withAbort(link.request(command), signal)
}

export const uploadAttachment = async (
  link: UploadLink,
  options: UploadAttachmentOptions,
): Promise<UploadedAttachment> => {
  const { owner, attachmentId, name, size, isImage, readChunk, onProgress, signal } = options
  if (signal?.aborted) throw new UploadAborted('Upload cancelled')
  if (!Number.isInteger(size) || size < 0) throw new UploadRefused(`Invalid size for ${name}.`)
  if (size > maxAttachmentBytes)
    throw new UploadRefused(`${name} is larger than 50 MiB, the most that attn can attach.`)
  if (owner.kind === 'chat' && isImage === true && size > maxChatPictureBytes)
    throw new UploadRefused(`${name} is larger than 20 MiB, the most for a chat picture.`)

  let offset = 0
  let reported = -1
  const report = (sent: number) => {
    const clamped = Math.min(sent, size)
    if (clamped !== reported) {
      reported = clamped
      onProgress?.(clamped, size)
    }
  }

  report(0)
  for (;;) {
    if (signal?.aborted) throw new UploadAborted('Upload cancelled')
    const length = Math.min(uploadChunkBytes, size - offset)
    const isLast = offset + length === size
    const dataBase64 = length === 0 ? '' : await withAbort(Promise.resolve(readChunk(offset, length)), signal)
    if (signal?.aborted) throw new UploadAborted('Upload cancelled')
    const reply = await requestWithAbort(
      link,
      {
        cmd: 'attachment_put',
        owner,
        attachment_id: attachmentId,
        name,
        offset,
        data_base64: dataBase64,
        is_last: isLast,
      },
      signal,
    )
    if (reply.event !== 'attachment_put_result')
      throw new Error(`the home answered ${reply.event} to attachment_put`)
    if (reply.error !== undefined) throw new UploadRefused(reply.error)
    if (reply.bytes !== undefined && reply.media_type !== undefined) {
      report(size)
      return {
        attachmentId,
        bytes: reply.bytes,
        mediaType: reply.media_type,
        ...(reply.width !== undefined ? { width: reply.width } : {}),
        ...(reply.height !== undefined ? { height: reply.height } : {}),
      }
    }
    if (isLast) throw new Error('the home did not finalize the attachment')
    if (reply.next_offset < offset + length || reply.next_offset > size)
      throw new Error(`the home returned unexpected next_offset ${reply.next_offset} for offset ${offset}`)
    offset = reply.next_offset
    report(offset)
  }
}

export const discardAttachment = async (link: UploadLink, attachmentId: string): Promise<void> => {
  const reply = await link.request({ cmd: 'attachment_discard', attachment_id: attachmentId })
  if (reply.event !== 'attachment_discard_result')
    throw new Error(`the home answered ${reply.event} to attachment_discard`)
  if (reply.error !== undefined) throw new UploadRefused(reply.error)
}

export const bringChatFile = async (
  link: UploadLink,
  sessionId: string,
  attachmentId: string,
  signal?: AbortSignal,
): Promise<string> => {
  const reply = await requestWithAbort(
    link,
    { cmd: 'chat_file_bring', session_id: sessionId, attachment_id: attachmentId },
    signal,
  )
  if (reply.event !== 'chat_file_bring_result')
    throw new Error(`the home answered ${reply.event} to chat_file_bring`)
  if (reply.error !== undefined) throw new UploadRefused(reply.error)
  if (!reply.path) throw new Error('the home did not return a path for chat_file_bring')
  await discardAttachment(link, attachmentId).catch(() => {})
  return reply.path
}
