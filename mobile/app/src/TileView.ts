import * as Native from '@effect/ui-native/Native'
import { viewName } from './native'

export type TileAsk = { readonly command: string; readonly args: unknown }

type TileEvents = Native.ViewEvents & {
  readonly ask: { readonly asks: string }
  readonly ready: {}
  readonly height: { readonly height: number }
}

export const tileView = Native.defineView(
  () => new Native.Element<any, never, TileEvents, 'attn-tile'>('attn-tile'),
  { viewName: () => viewName('AttnTileView') },
)

export const readAsks = ({ asks }: { readonly asks: string }): ReadonlyArray<TileAsk> =>
  JSON.parse(asks) as ReadonlyArray<TileAsk>
