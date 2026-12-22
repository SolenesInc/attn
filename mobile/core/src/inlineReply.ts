import { connectTimeoutMs, runLink, type Home, type Link, type PushKey, type Reply } from './link'
import type { NoiseCrypto } from './noise'
import type { PhoneKeys } from './phoneKeys'

// 10 s fits a single background handshake + reply round-trip inside iOS's 30 s
// notification completion window and Android's headless task watchdog.
export const inlineReplyTimeoutMs = connectTimeoutMs

export type InlineReplyAction =
  | {
      readonly kind: 'ask_choice'
      readonly askId: string
      readonly questionKey: string
      readonly choice: string
    }
  | {
      readonly kind: 'ask_text'
      readonly askId: string
      readonly questionKey: string
      readonly text: string
    }
  | {
      readonly kind: 'ask_dismiss'
      readonly askId: string
    }
  | {
      readonly kind: 'waiting_text'
      readonly sessionId: string
      readonly text: string
    }
  | {
      readonly kind: 'approval'
      readonly sessionId: string
      readonly call: string
      readonly choice: ApprovalAction
      readonly patterns: ReadonlyArray<string>
      readonly words: string
    }

export type ApprovalAction = 'now' | 'always' | 'refuse'

export type InlineReplyOutcome =
  | { readonly status: 'ok' }
  | { readonly status: 'gone'; readonly message: string }
  | { readonly status: 'error'; readonly message: string }

export type InlineReplyCommand = { readonly cmd: string; readonly [field: string]: unknown }

export const inlineReplyCommand = (
  action: InlineReplyAction,
):
  | { readonly ok: true; readonly command: InlineReplyCommand }
  | { readonly ok: false; readonly message: string } => {
  switch (action.kind) {
    case 'ask_choice': {
      const askId = action.askId.trim()
      const questionKey = action.questionKey.trim()
      if (askId === '' || questionKey === '')
        return { ok: false, message: 'the notification is missing the ask details' }
      if (action.choice.trim() === '') return { ok: false, message: 'there is no choice to send' }
      return {
        ok: true,
        command: {
          cmd: 'ask_answer',
          ask_id: askId,
          answers: [{ key: questionKey, picked: [action.choice] }],
        },
      }
    }
    case 'ask_text': {
      const askId = action.askId.trim()
      const questionKey = action.questionKey.trim()
      const text = action.text.trim()
      if (askId === '' || questionKey === '')
        return { ok: false, message: 'the notification is missing the ask details' }
      if (text === '') return { ok: false, message: 'there is no reply text to send' }
      return {
        ok: true,
        command: {
          cmd: 'ask_answer',
          ask_id: askId,
          answers: [{ key: questionKey, picked: [], text }],
        },
      }
    }
    case 'ask_dismiss': {
      const askId = action.askId.trim()
      if (askId === '') return { ok: false, message: 'the notification is missing the ask details' }
      return { ok: true, command: { cmd: 'ask_dismiss', ask_id: askId } }
    }
    case 'waiting_text': {
      const sessionId = action.sessionId.trim()
      const text = action.text.trim()
      if (sessionId === '') return { ok: false, message: 'the notification is missing the session id' }
      if (text === '') return { ok: false, message: 'there is no reply text to send' }
      return {
        ok: true,
        command: {
          cmd: 'submit_prompt',
          session_id: sessionId,
          text,
        },
      }
    }
    case 'approval': {
      const sessionId = action.sessionId.trim()
      const call = action.call.trim()
      const words = action.words.trim()
      if (sessionId === '' || call === '')
        return { ok: false, message: 'the notification is missing the call' }
      if (action.choice === 'always' && action.patterns.length === 0)
        return { ok: false, message: 'the notification offers no lasting choice' }
      return {
        ok: true,
        command: {
          cmd: 'chat_approve',
          session_id: sessionId,
          call,
          choice: action.choice,
          ...(action.choice === 'always' ? { patterns: action.patterns } : {}),
          ...(action.choice === 'refuse' && words !== '' ? { words } : {}),
        },
      }
    }
  }
}

export const interpretInlineReply = (action: InlineReplyAction, reply: Reply): InlineReplyOutcome => {
  if (action.kind === 'approval') {
    if (reply.event !== 'chat_approve_result') {
      return { status: 'error', message: `the home answered ${reply.event}` }
    }
    return reply.error === undefined ? { status: 'ok' } : { status: 'error', message: reply.error }
  }
  if (action.kind === 'waiting_text') {
    if (reply.event !== 'submit_result') {
      return { status: 'error', message: `the home answered ${reply.event}` }
    }
    return reply.delivered
      ? { status: 'ok' }
      : { status: 'error', message: reply.message ?? 'the home refused the reply' }
  }
  if (reply.event !== (action.kind === 'ask_dismiss' ? 'ask_dismiss_result' : 'ask_answer_result')) {
    return { status: 'error', message: `the home answered ${reply.event}` }
  }
  if (reply.error === undefined) return { status: 'ok' }
  if (reply.gone === true) return { status: 'gone', message: reply.error }
  return { status: 'error', message: reply.error }
}

export const sendInlineReply = (
  noiseCrypto: NoiseCrypto,
  home: Home,
  keys: PhoneKeys,
  action: InlineReplyAction,
  options?: {
    readonly timeoutMs?: number
    readonly onPushKey?: (pushKey: PushKey) => void
    readonly requestId?: string
  },
): Promise<InlineReplyOutcome> => {
  const built = inlineReplyCommand(action)
  if (!built.ok) return Promise.resolve({ status: 'error', message: built.message })

  const timeoutMs = options?.timeoutMs ?? inlineReplyTimeoutMs
  return new Promise((resolve) => {
    let settled = false
    let sent = false
    let closedBeforeAssign = false
    let link: Link | undefined

    const finish = (outcome: InlineReplyOutcome) => {
      if (settled) return
      settled = true
      clearTimeout(timer)
      if (link === undefined) closedBeforeAssign = true
      else link.close()
      resolve(outcome)
    }

    const timer = setTimeout(
      () =>
        finish({
          status: 'error',
          message: `${home.homeName} did not answer within ${Math.max(1, Math.round(timeoutMs / 1000))} s`,
        }),
      timeoutMs,
    )

    const opened = runLink(noiseCrypto, home, keys, (event) => {
      switch (event._tag) {
        case 'Welcomed':
          if (event.pushKey !== undefined) options?.onPushKey?.(event.pushKey)
          if (sent || settled) return
          sent = true
          void Promise.resolve().then(() => {
            if (settled || link === undefined) return
            link
              .request(built.command, options?.requestId)
              .then((reply) => finish(interpretInlineReply(action, reply)))
              .catch((error: unknown) =>
                finish({ status: 'error', message: error instanceof Error ? error.message : String(error) }),
              )
          })
          return
        case 'HomeOffline':
          finish({ status: 'error', message: `${home.homeName} is offline` })
          return
        case 'Closed':
        case 'Lost':
          finish({ status: 'error', message: event.reason })
          return
      }
    })
    link = opened
    if (closedBeforeAssign) opened.close()
  })
}
