import type { Html, HtmlBuilder } from 'foldkit/html'
import {
  conditionText,
  endedText,
  untilText,
  waiterName,
  wakesText,
  type WaitRequest,
  type WaitRow,
} from 'attn-phone-core/garden/wait'

export type WaitActions<Message> = {
  readonly wakeNow: (pairingId: string, seedId: string) => Message
  readonly cancel: (pairingId: string, seedId: string) => Message
  readonly confirmCancel: (pairingId: string, seedId: string) => Message
  readonly keepWaiting: (pairingId: string, seedId: string) => Message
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
