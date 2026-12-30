import type { Command, Reply } from './link'

export const agentMessage = 'agent.message'

/** The picture of a screen as PNG in base64, or why there is none. */
export type PictureTaken = { readonly png?: string; readonly unpictured?: string }

/** A message that the person sends an agent from a module's screen. */
export type ModuleMessage = {
  readonly module: string
  readonly sessionId: string
  readonly text: string
  /** The picture that goes with it, or none when it was not taken in time, such as when the person left the screen. */
  readonly picture?: Promise<PictureTaken | undefined>
}

const pictureTakesAtMost = 4000

const awaited = new Map<string, (taken: PictureTaken) => void>()

/** Waits for the picture of the message `id`. A screen that the person left takes none. */
export const awaitPicture = (id: string) =>
  new Promise<PictureTaken | undefined>((resolve) => {
    const settle = (taken?: PictureTaken) => {
      clearTimeout(late)
      awaited.delete(id)
      resolve(taken)
    }
    const late = setTimeout(settle, pictureTakesAtMost)
    awaited.set(id, settle)
  })

export const pictureTaken = (id: string, taken: PictureTaken) => awaited.get(id)?.(taken)

const untaken =
  'This message has no picture of the screen: attn could not take one in time, for example because the user left.'

export type ModuleMessageOutcome =
  { readonly outcome: 'ok' } | { readonly outcome: 'refused' | 'unknown'; readonly reason: string }

const pictureName = 'Picture of the screen.png'
/** Whole groups of four base64 digits, each three bytes. */
const pieceDigits = 256 * 1024

const bytesOf = (base64: string) =>
  (base64.length / 4) * 3 - (base64.endsWith('==') ? 2 : base64.endsWith('=') ? 1 : 0)

const said = (error: unknown) => (error instanceof Error ? error.message : String(error))

const sharePicture = async (
  request: (command: Command) => Promise<Reply>,
  named: { readonly share_id: string; readonly file_id: string },
  png: string,
) => {
  for (let at = 0; at < png.length; at += pieceDigits) {
    const reply = await request({
      cmd: 'share_file',
      ...named,
      name: pictureName,
      offset: bytesOf(png.slice(0, at)),
      data_base64: png.slice(at, at + pieceDigits),
      is_last: at + pieceDigits >= png.length,
    })
    if (reply.event !== 'share_file_result') throw new Error(`the home answered ${reply.event}`)
    if (reply.error !== undefined) throw new Error(reply.error)
  }
}

export const sendModuleMessage = async (
  request: (command: Command) => Promise<Reply>,
  { module, sessionId, text, picture }: ModuleMessage,
): Promise<ModuleMessageOutcome> => {
  const share_id = crypto.randomUUID()
  const file_id = crypto.randomUUID()
  const taken = await picture
  if (taken?.unpictured !== undefined)
    return { outcome: 'refused', reason: `attn could not picture the screen: ${taken.unpictured}` }
  const png = taken?.png
  if (text.trim() === '' && png === undefined)
    return { outcome: 'refused', reason: `attn.run("${agentMessage}") needs text, the message` }
  const forget = () =>
    png === undefined ? undefined : request({ cmd: 'share_discard', file_ids: [file_id] }).catch(() => {})
  if (png !== undefined)
    try {
      await sharePicture(request, { share_id, file_id }, png)
    } catch (error) {
      void forget()
      return {
        outcome: 'refused',
        reason: `The picture did not reach the home, so nothing was sent: ${said(error)}`,
      }
    }
  try {
    const reply = await request({
      cmd: 'share_send',
      share_id,
      session_id: sessionId,
      text: picture !== undefined && png === undefined ? `${text}\n\n${untaken}` : text,
      file_ids: png === undefined ? [] : [file_id],
      module,
    })
    if (reply.event !== 'share_send_result')
      return { outcome: 'unknown', reason: `the home answered ${reply.event}` }
    if (reply.error === undefined) return { outcome: 'ok' }
    void forget()
    return { outcome: 'refused', reason: reply.error }
  } catch {
    return { outcome: 'unknown', reason: 'The home did not answer, so the message may have arrived' }
  }
}
