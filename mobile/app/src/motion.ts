import { Animation, type StackSlide } from '@effect/ui-native/kit'
import { comesBefore } from 'attn-phone-core/agentQueue'
import type { Home } from 'attn-phone-core/queue'
import type { AppRoute } from './routes'

const bezier = (x1: number, y1: number, x2: number, y2: number) => {
  const along = (a: number, b: number, t: number) =>
    3 * a * t * (1 - t) ** 2 + 3 * b * t ** 2 * (1 - t) + t ** 3
  return (x: number) => {
    let low = 0
    let high = 1
    for (let step = 0; step < 20; step++) {
      const middle = (low + high) / 2
      if (along(x1, x2, middle) < x) low = middle
      else high = middle
    }
    return along(y1, y2, (low + high) / 2)
  }
}

const push = Animation.spring({ stiffness: 1000, damping: 500, mass: 3, overshootClamping: true })

const slideFromRight: StackSlide.Move = {
  leave: ({ width }) => ({ x: -width }),
  enter: ({ width }) => ({ x: width }),
  transition: push,
}

const slideFromLeft: StackSlide.Move = {
  leave: ({ width }) => ({ x: width }),
  enter: ({ width }) => ({ x: -width }),
  transition: push,
}

const liftPast = 140

export const lift: StackSlide.Move = {
  leave: ({ height }) => ({ y: -height - liftPast }),
  enter: () => ({ scale: 0.96 }),
  transition: Animation.timing({ duration: 420, easing: bezier(0.4, 0, 0.1, 1) }),
}

const fade: StackSlide.Move = {
  leave: () => ({ opacity: 0 }),
  enter: () => ({}),
  transition: Animation.timing({ duration: 200 }),
}

type Page = { readonly id: number; readonly route: AppRoute }

const stopOn = ({ route }: Page) =>
  route._tag === 'Ask'
    ? { ...route.params, sessionId: null }
    : route._tag === 'Session'
      ? { ...route.params, askId: null }
      : null

const isBotsChatFor = (left: Page, top: Page) =>
  left.route._tag === 'Ask' &&
  top.route._tag === 'Session' &&
  top.route.search.ask === left.route.params.askId

/** How one page gives way to another. `finished` is the last page that was open when the user finished with an agent. */
export const moveBetween =
  (homes: ReadonlyArray<Home>, finished: number, reduced: boolean) =>
  (left: Page, top: Page): StackSlide.Move | undefined => {
    if (isBotsChatFor(left, top)) return undefined
    const isReplaced = top.id > left.id
    const isFinished = left.id <= finished
    if (!isReplaced && !isFinished) return undefined
    if (reduced) return fade
    if (isFinished) return lift
    const from = stopOn(left)
    const to = stopOn(top)
    return from !== null && to !== null && comesBefore(homes, to, from) ? slideFromLeft : slideFromRight
  }
