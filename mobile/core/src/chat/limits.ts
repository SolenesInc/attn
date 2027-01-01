import type { ChatState } from './rows.generated'
import { clockOrWeekday, shortDate, timeLeft, timeLeftHolds } from './words'

/** A usage limit of the chat's plan, in ms. */
export interface PlanLimit {
  readonly name: string
  readonly percent: number
  readonly resetsAt: number
  readonly period: number
}

const minuteMs = 60_000
const dayMs = 24 * 60 * minuteMs
const weekMinutes = 7 * 24 * 60

/** The share of a period that passes before its pace shows, as `PACE_AFTER` in the desktop's `chat/limits.rs`. */
const paceAfter = 0.1

export const columnHigh = 14
export const lineHigh = 1.5

/** The limits without those past their reset. A home older than the list of limits names only the weekly one. */
export const planLimits = (state: ChatState | undefined, now: number): ReadonlyArray<PlanLimit> => {
  const week = state?.weeklyLimit
  const listed = state?.limits ?? (week ? [{ ...week, minutes: weekMinutes }] : [])
  return listed.flatMap(({ name, percent, resets_at, minutes }) =>
    minutes && resets_at * 1000 > now
      ? [{ name, percent, resetsAt: resets_at * 1000, period: minutes * minuteMs }]
      : [],
  )
}

const called = (name: string): string => `${name.charAt(0).toUpperCase()}${name.slice(1)} limit`

export const limitsSaid = (limits: ReadonlyArray<PlanLimit>, now: number): string =>
  limits
    .map(
      ({ name, percent, resetsAt }) =>
        `${called(name)} ${percent}% used, resets in ${timeLeft(resetsAt - now)}`,
    )
    .join('. ')

const lowest = (columnHigh - lineHigh) * 2

const halfPoints = ({ resetsAt, period }: PlanLimit, now: number): number => {
  const top = (1 - (resetsAt - now) / period) * columnHigh - lineHigh / 2
  return Math.min(Math.max(Math.round(top * 2), 0), lowest)
}

/** How far the line stands under the top of its column, on half points. */
export const lineTop = (limit: PlanLimit, now: number): number => halfPoints(limit, now) / 2

const lineMovesAt = (limit: PlanLimit, now: number): number => {
  const at = halfPoints(limit, now)
  if (at === lowest) return limit.resetsAt
  const top = (at + 0.5) / 2 + lineHigh / 2
  return limit.resetsAt - (1 - top / columnHigh) * limit.period
}

const dayOrClock = (at: number, now: number): string => {
  const untilDay = new Date(at).setHours(0, 0, 0, 0) - new Date(now).setHours(0, 0, 0, 0)
  return Math.round(untilDay / dayMs) <= 6 ? clockOrWeekday(at, now) : shortDate(at)
}

const pace = ({ percent, resetsAt, period }: PlanLimit, now: number): string | undefined => {
  const onTheMinute = now + ((resetsAt - now) % minuteMs)
  const left = resetsAt - onTheMinute
  const passed = period - left
  if (percent < 1 || percent >= 100 || passed < period * paceAfter) return undefined
  const lasts = ((100 - percent) * passed) / percent
  return lasts >= left
    ? 'Lasts until the reset at this pace'
    : `Runs out ${dayOrClock(onTheMinute + lasts, now)} at this pace`
}

/** What the card says of a limit. */
export const limitSaid = (limit: PlanLimit, now: number) => ({
  name: called(limit.name),
  left: `${Math.max(0, 100 - limit.percent)}% left`,
  untilReset: `${timeLeft(limit.resetsAt - now)} to the reset`,
  resets: `Resets ${dayOrClock(limit.resetsAt, now)}`,
  pace: pace(limit, now),
})

/** When the limits next look or read another way: where a line moves, by the minute on the open card, and by their words for a screen reader. */
export const limitsChangeAt = (
  limits: ReadonlyArray<PlanLimit>,
  now: number,
  { open, readAloud }: { readonly open: boolean; readonly readAloud: boolean },
): number =>
  Math.min(
    ...limits.map((limit) => {
      const left = limit.resetsAt - now
      const words = open ? (left % minuteMs) + 1 : readAloud ? timeLeftHolds(left) : Infinity
      return Math.min(lineMovesAt(limit, now) + 1, limit.resetsAt, now + words)
    }),
  )
