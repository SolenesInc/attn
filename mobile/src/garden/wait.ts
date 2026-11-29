import type { Html, HtmlBuilder } from 'foldkit/html'
import { Schema } from 'effect'
import type { HomeGatewaySeedWait } from '../homeGateway/generated'
import type { Pairing } from '../pairing'
import type { GardenSeed } from './seed'

export const WaitEndCause = Schema.Literals([
  'deadline',
  'condition',
  'message',
  'answer',
  'news',
  'wake_now',
  'canceled',
  'seed_closed',
  'new_tender',
  'unknown',
])
export type WaitEndCause = typeof WaitEndCause.Type

export const SeedWait = Schema.Struct({
  note: Schema.String,
  deadline: Schema.Finite,
  conditions: Schema.Array(
    Schema.Struct({
      kind: Schema.Literals(['seed_closes', 'pull_request', 'unknown']),
      target: Schema.String,
    }),
  ),
  wakes: Schema.Literals(['open_session', 'closed_session', 'member', 'unknown']),
  tenderSession: Schema.NullOr(Schema.String),
  resumeBlocked: Schema.NullOr(Schema.String),
  atRisk: Schema.NullOr(Schema.String),
  ended: Schema.NullOr(
    Schema.Struct({
      at: Schema.Finite,
      cause: WaitEndCause,
      detail: Schema.NullOr(Schema.String),
      woke: Schema.NullOr(Schema.String),
    }),
  ),
})
export type SeedWait = typeof SeedWait.Type

export const fromHomeGatewayWait = (wait: HomeGatewaySeedWait): SeedWait => ({
  note: wait.note,
  deadline: wait.deadline.getTime(),
  conditions: wait.conditions.map((condition) => ({ kind: condition.kind, target: condition.target })),
  wakes: wait.wakes,
  tenderSession: wait.tender_session ?? null,
  resumeBlocked: wait.resume_blocked ?? null,
  atRisk:
    wait.check?.state === 'at_risk' ? (wait.check.reason ?? 'a wake could not reach the tender now') : null,
  ended: wait.ended
    ? {
        at: wait.ended.at.getTime(),
        cause: wait.ended.cause,
        detail: wait.ended.detail ?? null,
        woke: wait.ended.woke ?? null,
      }
    : null,
})

export const WaitAction = Schema.Literals(['wake_now', 'cancel'])
export type WaitAction = typeof WaitAction.Type

export const WaitRequest = Schema.Union([
  Schema.Struct({ status: Schema.Literal('confirming_cancel') }),
  Schema.Struct({ status: Schema.Literal('sending'), action: WaitAction }),
  Schema.Struct({ status: Schema.Literal('refused'), message: Schema.String }),
])
export type WaitRequest = typeof WaitRequest.Type

export type WaitRow = {
  readonly key: string
  readonly pairing: Pairing
  readonly seed: GardenSeed
  readonly wait: SeedWait
  readonly live: boolean
}

export type WaitSections = {
  readonly open: ReadonlyArray<WaitRow>
  readonly ended: ReadonlyArray<WaitRow>
}

export const waitKey = (pairingId: string, seedId: string) => `${pairingId}/wait/${seedId}`

export type WaitingHome = {
  readonly pairing: Pairing
  readonly live: boolean
  readonly garden: ReadonlyArray<GardenSeed> | null
}

export const waitSections = (homes: ReadonlyArray<WaitingHome>): WaitSections => {
  const rows = homes.flatMap((home) =>
    (home.garden ?? []).flatMap((seed): ReadonlyArray<WaitRow> =>
      seed.wait
        ? [
            {
              key: waitKey(home.pairing.id, seed.id),
              pairing: home.pairing,
              seed,
              wait: seed.wait,
              live: home.live,
            },
          ]
        : [],
    ),
  )
  return {
    open: rows
      .filter((row) => row.wait.ended === null)
      .toSorted((a, b) => a.wait.deadline - b.wait.deadline || a.key.localeCompare(b.key)),
    ended: rows
      .filter((row) => row.wait.ended !== null)
      .toSorted((a, b) => (b.wait.ended?.at ?? 0) - (a.wait.ended?.at ?? 0) || a.key.localeCompare(b.key)),
  }
}

export type WaitActions<Message> = {
  readonly wakeNow: (pairingId: string, seedId: string) => Message
  readonly cancel: (pairingId: string, seedId: string) => Message
  readonly confirmCancel: (pairingId: string, seedId: string) => Message
  readonly keepWaiting: (pairingId: string, seedId: string) => Message
}

export const untilText = (deadline: number, now: number): string => {
  const minutes = Math.ceil((deadline - now) / 60_000)
  if (minutes <= 0) return 'due now'
  if (minutes < 60) return `in ${minutes}m`
  const hours = Math.floor(minutes / 60)
  return hours < 24 ? `in ${hours}h` : `in ${Math.floor(hours / 24)}d`
}

const conditionText = (condition: SeedWait['conditions'][number]): string => {
  switch (condition.kind) {
    case 'seed_closes':
      return `or when ${condition.target} closes`
    case 'pull_request':
      return `or on news from ${condition.target.replace(/^[^:]*:/, '')}`
    case 'unknown':
      return `or on ${condition.target}`
  }
}

const wakesText = (seed: GardenSeed, wait: SeedWait): string => {
  switch (wait.wakes) {
    case 'open_session':
      return 'Wakes its open session'
    case 'closed_session':
      return `Resumes ${wait.tenderSession ?? 'its closed session'}`
    case 'member':
      return `Starts a session for ${seed.tender ?? 'its crew member'}`
    case 'unknown':
      return 'Wakes its tender'
  }
}

export const endedText: Record<WaitEndCause, string> = {
  deadline: 'Deadline reached',
  condition: 'Condition met',
  message: 'Message to the seed',
  answer: 'Answer to an ask',
  news: 'News about the seed',
  wake_now: 'Woken now',
  canceled: 'Canceled',
  seed_closed: 'Seed closed',
  new_tender: 'Another agent tends it',
  unknown: 'Ended',
}

const waiterName = (seed: GardenSeed, wait: SeedWait): string => {
  const ended = wait.ended
  if (ended?.woke) return ended.woke
  if (ended && (ended.cause === 'seed_closed' || ended.cause === 'new_tender')) return seed.id
  if (!ended && wait.tenderSession) return wait.tenderSession
  return seed.tender ?? seed.id
}

const line = <Message>(className: string, text: string | null, h: HtmlBuilder<Message>): Html =>
  text ? h.div([h.Class(className)], [text]) : h.empty

const openControls = <Message>(
  row: WaitRow,
  request: WaitRequest | undefined,
  actions: WaitActions<Message>,
  h: HtmlBuilder<Message>,
): Html => {
  if (!row.live) return h.empty
  const { id: pairingId } = row.pairing
  const seedId = row.seed.id
  if (request?.status === 'sending')
    return h.div(
      [h.Class('wait-controls')],
      [h.span([h.Class('muted')], [request.action === 'wake_now' ? 'Waking…' : 'Canceling…'])],
    )
  if (request?.status === 'confirming_cancel')
    return h.div(
      [h.Class('wait-controls')],
      [
        h.span([h.Class('muted')], ['End the wait without waking anyone?']),
        h.button(
          [h.Class('wait-button'), h.OnClick(actions.keepWaiting(pairingId, seedId))],
          ['Keep waiting'],
        ),
        h.button(
          [h.Class('wait-button danger'), h.OnClick(actions.confirmCancel(pairingId, seedId))],
          ['Cancel wait'],
        ),
      ],
    )
  return h.div(
    [h.Class('wait-controls')],
    [
      row.wait.resumeBlocked === null
        ? h.button([h.Class('wait-button wake'), h.OnClick(actions.wakeNow(pairingId, seedId))], ['Wake now'])
        : h.empty,
      h.button([h.Class('wait-button'), h.OnClick(actions.cancel(pairingId, seedId))], ['Cancel']),
    ],
  )
}

export const openWaitRow = <Message>(
  row: WaitRow,
  request: WaitRequest | undefined,
  now: number,
  where: string,
  actions: WaitActions<Message>,
  h: HtmlBuilder<Message>,
): Html => {
  const { seed, wait } = row
  const risky = wait.atRisk !== null || wait.resumeBlocked !== null
  return h.li(
    [
      h.Key(row.key),
      h.Class(`row wait${risky ? ' at-risk' : ''}${row.live ? '' : ' offline'}`),
      h.DataAttribute('testid', 'wait-entry'),
    ],
    [
      h.div(
        [h.Class('row-main')],
        [
          h.div([h.Class('row-title')], [seed.title || seed.slug]),
          h.div([h.Class('row-where')], [[waiterName(seed, wait), where].filter(Boolean).join(' · ')]),
          line('wait-note', wait.note, h),
          ...wait.conditions.map((condition) => line('row-where', conditionText(condition), h)),
          line('row-where', wakesText(seed, wait), h),
          line('wait-risk', wait.atRisk && `Wake at risk: ${wait.atRisk}`, h),
          line('wait-risk', wait.resumeBlocked && `Resume blocked: ${wait.resumeBlocked}`, h),
          request?.status === 'refused' ? line('wait-risk', request.message, h) : h.empty,
          openControls(row, request, actions, h),
        ],
      ),
      h.div(
        [h.Class('row-side')],
        [
          h.span([h.Class('badge')], [!row.live ? 'offline' : risky ? 'at risk' : 'waiting']),
          h.span([h.Class('age')], [untilText(wait.deadline, now)]),
        ],
      ),
    ],
  )
}

export const endedWaitRow = <Message>(
  row: WaitRow,
  now: number,
  where: string,
  ago: (since: number, now: number) => string,
  h: HtmlBuilder<Message>,
): Html => {
  const { seed, wait } = row
  const ended = wait.ended
  if (!ended) return h.empty
  return h.li(
    [
      h.Key(row.key),
      h.Class(`row wait ended${row.live ? '' : ' offline'}`),
      h.DataAttribute('testid', 'wait-entry'),
    ],
    [
      h.div(
        [h.Class('row-main')],
        [
          h.div([h.Class('row-title')], [seed.title || seed.slug]),
          h.div([h.Class('row-where')], [[waiterName(seed, wait), where].filter(Boolean).join(' · ')]),
          line('row-where', [endedText[ended.cause], ended.detail].filter(Boolean).join(': '), h),
          line('row-where', ended.woke ? `Woke ${ended.woke}` : 'Woke nobody', h),
        ],
      ),
      h.div(
        [h.Class('row-side')],
        [h.span([h.Class('badge')], ['ended']), h.span([h.Class('age')], [ago(ended.at, now)])],
      ),
    ],
  )
}
