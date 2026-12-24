import type { NativeNode } from '@effect/ui-native/NativeHost'
import type { Box } from 'attn-phone-core/surface/places'
import { Context } from 'effect'

/** Where a view stands on the screen, in the coordinates of a touch. `Native.Host.measure` leaves out how far the scroll views around it are scrolled. */
export const OnScreen = Context.Reference<(node: NativeNode) => Box | undefined>('attn/OnScreen', {
  defaultValue: () => (node) => {
    const rect = node.shadow === undefined ? null : node.host.ui.getBoundingClientRect(node.shadow, true)
    if (rect == null) return undefined
    const [x, y, width, height] = rect as [number, number, number, number]
    return { x, y, width, height }
  },
})
