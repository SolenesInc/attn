import type { SessionState } from 'attn-phone-core/queue'

export const stateLabel: Record<SessionState, string> = {
  waiting: 'waiting',
  needs_approval: 'needs approval',
  working: 'working',
  idle: 'idle',
  scheduled: 'scheduled',
  launching: 'launching',
  recoverable: 'recoverable',
  unknown: 'unknown',
}
