import * as Native from '@effect/ui-native/Native'
import { viewName } from './native'

type TileEvents = Native.ViewEvents & {
  readonly ask: { readonly asks: string }
  readonly ready: {}
  /** A field that the script draws took the keyboard. */
  readonly keyboard: {}
  readonly height: { readonly height: number }
}

export const tileView = Native.defineView(
  () => new Native.Element<any, never, TileEvents, 'attn-tile'>('attn-tile'),
  { viewName: () => viewName('AttnTileView') },
)
