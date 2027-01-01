import { homeShareApi, runLink, type Command, type Home, type Link, type LinkEvent, type Reply } from './link'
import type { NoiseCrypto } from './noise'
import type { PhoneKeys } from './phoneKeys'

export const sharedFileBytes = 50 * 1024 * 1024
export const sharedFilesAtMost = 20
const chunkBytes = 192 * 1024
const reconnectMs = 20_000

export type SharePairing = Home & { readonly id: string; readonly profileName: string }

export type RecentUse = { readonly pairing: string; readonly used: string }

export type ShareAgent = {
  readonly id: string
  readonly pairingId: string
  readonly name: string
  readonly detail: string
  readonly isChief: boolean
}

export type ShareHome = {
  readonly pairingId: string
  readonly name: string
  readonly status: 'connecting' | 'ready' | 'away' | 'refused'
  readonly message: string
}

export type ShareView = {
  readonly homes: ReadonlyArray<ShareHome>
  readonly agents: ReadonlyArray<ShareAgent>
}

export type SharedFile = {
  readonly name: string
  readonly size: number
  readonly readBase64: (offset: number, length: number) => string
}

export type Shared = {
  readonly agentId: string
  readonly text: string
  readonly files: ReadonlyArray<SharedFile>
}

export type ShareOutcome =
  | { readonly status: 'sent' }
  | { readonly status: 'not sent'; readonly message: string; readonly mayHaveArrived: boolean }

export type Sharing = {
  readonly send: (shared: Shared, progress: (sent: number, whole: number) => void) => Promise<ShareOutcome>
  readonly close: () => Promise<void>
}

type Sessions = Extract<LinkEvent, { _tag: 'Sessions' }>
type Receiver = { readonly crew_member: string } | { readonly session_id: string }
type Listed = {
  readonly agent: ShareAgent
  readonly receiver: Receiver
  readonly usedAs: ReadonlyArray<string>
  readonly isAsleep: boolean
}

type Upload = { readonly fileId: string; next: number; isWhole: boolean }

type HomeLink = {
  readonly pairing: SharePairing
  readonly link: Link
  readonly shareId: string
  readonly uploads: Map<number, Upload>
  readonly waiting: Set<() => void>
  listed: ReadonlyArray<Listed>
  status: ShareHome['status']
  message: string
  isSent: boolean
  mayHaveArrived: boolean
}

class Refused extends Error {}

export const tooLarge = (name: string) =>
  `${name} is larger than ${sharedFileBytes / 1024 / 1024} MB, the most that attn can send.`

const updateNeeded = (homeName: string) => `Update attn on ${homeName} to send it files from here.`

/** Names the agent that started the session and the first one of its chain, which tell apart two agents with one name. */
const cameFrom = ({ sessions, forBots, queueOrder }: Sessions, session: Sessions['sessions'][number]) => {
  if (queueOrder === null) return undefined
  const byId = new Map(
    [...sessions, ...forBots].map((open) => [
      open.id,
      { title: open.crew_member_name ?? open.title, above: open.dispatcher_session_id },
    ]),
  )
  for (const closed of [...sessions, ...forBots].flatMap((open) => open.closed_dispatchers ?? []))
    byId.set(closed.id, { title: closed.title, above: closed.dispatcher_session_id })
  const names: Array<string> = []
  const met = new Set([session.id])
  for (let id = session.dispatcher_session_id; id !== undefined && !met.has(id); id = byId.get(id)?.above) {
    met.add(id)
    const title = byId.get(id)?.title
    if (title) names.push(title)
  }
  const [nearest] = names
  const first = names.at(-1)
  return nearest === undefined ? undefined : `from ${nearest === first ? nearest : `${nearest}, ${first}`}`
}

const listAgents = (pairing: SharePairing, namesProfile: boolean, event: Sessions): ReadonlyArray<Listed> => {
  const listed = (
    receiver: Receiver,
    name: string,
    details: ReadonlyArray<string | undefined>,
    from: { readonly chief?: boolean | undefined; readonly isAsleep: boolean },
    usedAs: ReadonlyArray<string | undefined>,
  ): Listed => {
    const id =
      'crew_member' in receiver
        ? `${pairing.id}/member/${receiver.crew_member}`
        : `${pairing.id}/session/${receiver.session_id}`
    const shown = [...details, namesProfile ? `${pairing.profileName} on ${pairing.homeName}` : undefined]
    return {
      receiver,
      agent: {
        id,
        pairingId: pairing.id,
        name,
        detail: shown.filter((detail) => detail).join(' · '),
        isChief: from.chief === true,
      },
      usedAs: [id, ...usedAs.filter((used) => used !== undefined)],
      isAsleep: from.isAsleep,
    }
  }
  return [
    ...event.sessions
      .filter((session) => session.agent !== 'shell')
      .map((session) =>
        listed(
          session.crew_member === undefined
            ? { session_id: session.id }
            : { crew_member: session.crew_member },
          session.crew_member_name ?? session.title,
          [
            session.agent_name ?? session.agent,
            session.host,
            session.offline ? 'offline, gets it later' : undefined,
            cameFrom(event, session),
          ],
          { chief: session.chief, isAsleep: false },
          [session.id, session.terminal_id],
        ),
      ),
    ...event.crewBetweenSessions.map((member) =>
      listed(
        { crew_member: member.crew_member },
        member.crew_member_name,
        ['asleep, wakes up for this'],
        { chief: member.chief, isAsleep: true },
        [],
      ),
    ),
  ]
}

const inOrderOfUse = (
  listed: ReadonlyArray<Listed>,
  recent: ReadonlyArray<RecentUse>,
): ReadonlyArray<Listed> => {
  const lastUse = ({ agent, usedAs }: Listed) => {
    const at = recent.findIndex(({ pairing, used }) => pairing === agent.pairingId && usedAs.includes(used))
    return at === -1 ? recent.length : at
  }
  const group = ({ agent, isAsleep }: Listed) => (agent.isChief ? 0 : isAsleep ? 2 : 1)
  return listed
    .map((one) => ({ one, group: group(one), use: lastUse(one) }))
    .sort((a, b) =>
      (a.group === 0) !== (b.group === 0) ? a.group - b.group : a.use - b.use || a.group - b.group,
    )
    .map(({ one }) => one)
}

export const openSharing = (
  noiseCrypto: NoiseCrypto,
  pairings: ReadonlyArray<SharePairing>,
  keys: PhoneKeys,
  recent: ReadonlyArray<RecentUse>,
  changed: (view: ShareView) => void,
): Sharing => {
  const homes: Array<HomeLink> = []
  const nameOf = (pairing: SharePairing) =>
    pairings.length > 1 ? `${pairing.profileName} on ${pairing.homeName}` : pairing.homeName
  const agents = () =>
    inOrderOfUse(
      homes.flatMap((home) => home.listed),
      recent,
    )
  const tell = () =>
    changed({
      homes: homes.map(({ pairing, status, message }) => ({
        pairingId: pairing.id,
        name: nameOf(pairing),
        status,
        message,
      })),
      agents: agents().map(({ agent }) => agent),
    })

  const heard = (home: HomeLink, event: LinkEvent) => {
    const now = (status: ShareHome['status'], message = '') => {
      home.status = status
      home.message = message
      for (const wake of home.waiting) wake()
      tell()
    }
    switch (event._tag) {
      case 'Welcomed':
        return event.api >= homeShareApi ? now('ready') : now('refused', updateNeeded(home.pairing.homeName))
      case 'Sessions':
        if (home.status !== 'ready') return
        home.listed = listAgents(home.pairing, pairings.length > 1, event)
        return tell()
      case 'HomeOffline':
        return now('away', `${home.pairing.homeName} is asleep or offline.`)
      case 'Lost':
        return now('away', `No connection to ${home.pairing.homeName}.`)
      case 'Closed':
        home.listed = []
        return now('refused', event.reason)
    }
  }

  for (const pairing of pairings) {
    const early: Array<LinkEvent> = []
    let home: HomeLink | undefined
    const link = runLink(noiseCrypto, pairing, keys, (event) =>
      home === undefined ? void early.push(event) : heard(home, event),
    )
    home = {
      pairing,
      link,
      shareId: crypto.randomUUID(),
      uploads: new Map(),
      waiting: new Set(),
      listed: [],
      status: 'connecting',
      message: '',
      isSent: false,
      mayHaveArrived: false,
    }
    homes.push(home)
    for (const event of early) heard(home, event)
  }
  tell()

  const ready = (home: HomeLink) =>
    new Promise<void>((resolve, reject) => {
      const settle = () => {
        if (home.status === 'ready') resolve()
        else if (home.status === 'refused') reject(new Refused(home.message))
        else return
        home.waiting.delete(settle)
        clearTimeout(timer)
      }
      const timer = setTimeout(() => {
        home.waiting.delete(settle)
        reject(new Refused(home.message || `${home.pairing.homeName} did not answer.`))
      }, reconnectMs)
      home.waiting.add(settle)
      settle()
    })

  const ask = async (home: HomeLink, command: Command, sent = () => {}): Promise<Reply> => {
    for (;;) {
      await ready(home)
      sent()
      try {
        return await home.link.request(command)
      } catch (error) {
        if (home.status === 'ready') {
          home.status = 'away'
          home.message = error instanceof Error ? error.message : String(error)
        }
      }
    }
  }

  const upload = async (
    home: HomeLink,
    file: SharedFile,
    upload: Upload,
    progress: (bytes: number) => void,
  ) => {
    while (!upload.isWhole) {
      const length = Math.min(chunkBytes, file.size - upload.next)
      const isLast = upload.next + length === file.size
      const reply = await ask(home, {
        cmd: 'share_file',
        share_id: home.shareId,
        file_id: upload.fileId,
        name: file.name,
        offset: upload.next,
        data_base64: file.readBase64(upload.next, length),
        is_last: isLast,
      })
      if (reply.event !== 'share_file_result') throw new Refused(`the home answered ${reply.event}`)
      if (reply.error !== undefined) throw new Refused(reply.error)
      upload.next += length
      upload.isWhole = isLast
      progress(length)
    }
  }

  return {
    send: async (shared, progress) => {
      const chosen = agents().find(({ agent }) => agent.id === shared.agentId)
      const home = homes.find(({ pairing }) => pairing.id === chosen?.agent.pairingId)
      const notSent = (message: string): ShareOutcome => ({
        status: 'not sent',
        message,
        mayHaveArrived: homes.some((home) => home.mayHaveArrived),
      })
      if (chosen === undefined || home === undefined)
        return notSent(
          homes.some((home) => home.mayHaveArrived)
            ? 'This agent is gone.'
            : 'This agent is gone. Pick another one.',
        )
      if (shared.files.length > sharedFilesAtMost)
        return notSent(`attn sends at most ${sharedFilesAtMost} files at once.`)
      const large = shared.files.find((file) => file.size > sharedFileBytes)
      if (large !== undefined) return notSent(tooLarge(large.name))

      const uploads = shared.files.map((_, index) => {
        const begun = home.uploads.get(index) ?? { fileId: crypto.randomUUID(), next: 0, isWhole: false }
        home.uploads.set(index, begun)
        return begun
      })
      const whole = shared.files.reduce((sum, file) => sum + file.size, 0)
      let sent = uploads.reduce((sum, { next }) => sum + next, 0)
      try {
        progress(sent, whole)
        for (const [index, file] of shared.files.entries())
          await upload(home, file, uploads[index]!, (bytes) => progress((sent += bytes), whole))
        const reply = await ask(
          home,
          {
            cmd: 'share_send',
            share_id: home.shareId,
            ...chosen.receiver,
            text: shared.text,
            file_ids: uploads.map(({ fileId }) => fileId),
          },
          () => (home.mayHaveArrived = true),
        )
        home.mayHaveArrived = false
        if (reply.event !== 'share_send_result') return notSent(`the home answered ${reply.event}`)
        if (reply.error !== undefined) return notSent(reply.error)
        home.isSent = true
        return { status: 'sent' }
      } catch (error) {
        return notSent(error instanceof Error ? error.message : String(error))
      }
    },
    close: async () => {
      await Promise.all(
        homes.map(async ({ link, uploads, isSent, status }) => {
          const unsent = isSent ? [] : [...uploads.values()].map(({ fileId }) => fileId)
          if (unsent.length > 0 && status === 'ready')
            await link.request({ cmd: 'share_discard', file_ids: unsent }).catch(() => {})
          link.close()
        }),
      )
    },
  }
}
