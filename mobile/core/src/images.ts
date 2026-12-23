import { fromBase64 } from './bytes'
import type { HomeGatewayAskImageChunk, HomeGatewayChatPictureChunk } from './homeGateway/generated'
import type { Link } from './link'

export const chunkWindow = 4

// A failure the home reported keeps failing; a dropped connection is worth another try once the home is back.
export class ImageRefused extends Error {}

export type ImageSource =
  | { readonly cmd: 'ask_image'; readonly ask_id: string; readonly src: string }
  | { readonly cmd: 'chat_picture'; readonly session_id: string; readonly picture_id: string }

const readChunk = async (
  link: Link,
  source: ImageSource,
  offset: number,
): Promise<HomeGatewayAskImageChunk | HomeGatewayChatPictureChunk> => {
  const reply = await link.request({ ...source, offset })
  switch (reply.event) {
    case 'ask_image_chunk':
    case 'chat_picture_chunk':
      return reply
    case 'ask_image_error':
    case 'chat_picture_error':
      throw new ImageRefused(reply.message)
    default:
      throw new Error(`the home answered ${reply.event} to ${source.cmd}`)
  }
}

export type ImageData = { readonly bytes: Uint8Array<ArrayBuffer>; readonly mimeType: string }

export const fetchImageData = async (link: Link, source: ImageSource): Promise<ImageData> => {
  const first = await readChunk(link, source, 0)
  const firstBytes = fromBase64(first.data_base64)
  const image = new Uint8Array(first.size)
  image.set(firstBytes)
  const offsets: Array<number> = []
  if (first.size > firstBytes.length) {
    if (firstBytes.length === 0) throw new Error(`the home sent an empty first chunk to ${source.cmd}`)
    for (let offset = firstBytes.length; offset < first.size; offset += firstBytes.length)
      offsets.push(offset)
  }
  let next = 0
  const reader = async () => {
    while (next < offsets.length) {
      const offset = offsets[next++]!
      image.set(fromBase64((await readChunk(link, source, offset)).data_base64), offset)
    }
  }
  await Promise.all(Array.from({ length: Math.min(chunkWindow, offsets.length) }, reader))
  return { bytes: image, mimeType: first.mime_type }
}
