import { Css } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import { viewName } from './native'

export type RoundedLook = { readonly color: string; readonly radius: number; readonly above: number }

const roundedRun = Native.defineView(
  () => new Native.TextElement<any, never, {}, 'rounded-run'>('rounded-run'),
  {
    viewName: 'RCTTextEffect',
    defaults: { effectName: 'attn-rounded' },
    text: true,
  },
)

export const RoundedRun = (look: RoundedLook) =>
  roundedRun.prop('effectProps', { look: [Css.color(look.color), look.radius, look.above] })

export const roundedBackdrop = Native.defineView(
  () => new Native.ViewElement<any, never, Native.ViewEvents, 'rounded-backdrop'>('rounded-backdrop'),
  { viewName: (_, host) => (host.os === 'ios' ? 'AttnRoundedText' : viewName('AttnRoundedText')) },
)
