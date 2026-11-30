import { Animation, Pan } from '@effect/ui-native/kit'
import type * as Native from '@effect/ui-native/Native'
import { AppMessage } from './model'
import type { H } from './ui'

// The kit's StackSwipe takes a swipe that starts this close to the left edge,
// goes back past half the width counting 200 ms of the finger's speed, and
// springs back with StackSlide's transition.
const edge = 50

const settle = Animation.spring({ stiffness: 1000, damping: 500, mass: 3, overshootClamping: true })

const at = (x: number) => ({ transform: [{ translateX: x }] })

export const SwipeBack = <B extends Native.Element<AppMessage, any, any, any, any>>(
  h: H,
  width: number | null,
  name: string,
  page: B,
): B => {
  if (width === null) return page
  const id = h.id('swipe-back', name)
  const springBack = () => Animation.set(id, at(0), settle)
  return Pan(h, {
    element: page.pipe(Animation.named(id), Animation.style(at(0))),
    props: { axis: 'x', capture: true },
    onStart: (g) => (g.x0 < edge && g.dx > 0 ? AppMessage.StartedSwipeBack() : undefined),
    onMove: (g) => void Animation.set(id, at(Math.max(0, g.dx))),
    onEnd: (g) => {
      if (g.dx + g.vx * 200 >= width / 2) return AppMessage.PressedBack()
      springBack()
      return undefined
    },
    onCancel: () => void springBack(),
  })
}
