import { Css } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import type { AppMessage } from './model'
import { viewName } from './native'
import type { H } from './ui'

export type RoundedLook = {
  readonly color: string
  readonly radius: number
  readonly above: number
  readonly sides: number
}

const roundedRun = Native.defineView(
  () => new Native.TextElement<any, never, {}, 'rounded-run'>('rounded-run'),
  {
    viewName: 'RCTTextEffect',
    defaults: { effectName: 'attn-rounded' },
    text: true,
  },
)

const noBreakSpace = String.fromCharCode(0xa0)

export const RoundedWords = (
  h: H,
  { sides, color, radius, above }: RoundedLook,
  look: Native.TextElement<AppMessage, any, Native.TextEvents>,
  words: string,
) => {
  const side = (key: string) => h.text.key(key).style({ fontSize: sides }).children(noBreakSpace)
  return roundedRun
    .prop('effectProps', { look: [Css.color(color), radius, above] })
    .children(look.children(side('before'), words, side('after')))
}

export const roundedBackdrop = Native.defineView(
  () => new Native.ViewElement<any, never, Native.ViewEvents, 'rounded-backdrop'>('rounded-backdrop'),
  {
    viewName: (_, host) => (host.os === 'ios' ? 'AttnRoundedText' : viewName('AttnRoundedText')),
    defaults: { collapsableChildren: false },
  },
)
