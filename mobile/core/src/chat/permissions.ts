import type { ChatView } from './chat'
import { wasStopped } from './items'
import type { ChatRow } from './rows'
import type { ChatCallRow, Choice } from './rows.generated'
import { callSubject } from './words'

export type Lasting = {
  readonly choices: ReadonlyArray<ReadonlyArray<string>>
  readonly pick: number
}

export const lastingOf = ({ approval }: ChatCallRow): Lasting | undefined => {
  const { commands = [], choices = [], pick = 0 } = approval ?? {}
  const offered = choices.map((choice) => patternsOf(commands, choice))
  if (offered.length === 0 || !offered.every((patterns) => patterns !== undefined)) return undefined
  return { choices: offered, pick: offered[pick] === undefined ? 0 : pick }
}

const patternsOf = (
  commands: ReadonlyArray<ReadonlyArray<string>>,
  choice: ReadonlyArray<number>,
): ReadonlyArray<string> | undefined => {
  if (commands.length === 0 || choice.length !== commands.length) return undefined
  if (choice.some((keep, index) => keep < 0 || keep > commands[index]!.length)) return undefined
  return [
    ...new Set(
      commands.map((words, index) => {
        const keep = choice[index]!
        return keep === 0 ? words.join(' ') : `${words.slice(0, keep).join(' ')} *`
      }),
    ),
  ]
}

export const requestOf = (call: ChatCallRow): string => call.approval?.command || callSubject(call)

export const titleOf = (call: ChatCallRow): string | undefined =>
  call.summary === requestOf(call) ? undefined : call.summary

const rowIn = ({ rows, unfolded }: Pick<ChatView, 'rows' | 'unfolded'>, id: string): ChatRow | undefined => {
  const held = (row: ChatRow) => row.id === id
  return rows.find(held) ?? [...unfolded.values()].flatMap((work) => work.rows).find(held)
}

const saidOf = {
  now: 'Allowed once',
  session: 'Allowed this session',
  always: 'Rule saved',
  refuse: 'Refused',
}

export type Outcome = { readonly said: string; readonly by: 'phone' | 'elsewhere' | 'nobody' }

export const outcomeOf = (
  view: Pick<ChatView, 'rows' | 'unfolded'>,
  callId: string,
  sent: Choice | undefined,
): Outcome => {
  const row = rowIn(view, callId)
  const approval = row?._tag === 'call' ? row.approval : undefined
  if (approval ? approval.state === 'cancelled' : wasStopped(view.rows))
    return { said: 'Not answered', by: 'nobody' }
  if (sent !== undefined && (approval === undefined || approval.choice === sent))
    return { said: saidOf[sent], by: 'phone' }
  return { said: 'Answered on computer', by: 'elsewhere' }
}
