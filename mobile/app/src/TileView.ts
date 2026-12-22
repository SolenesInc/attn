import * as Native from '@effect/ui-native/Native'
import { viewName } from './native'

export type TileScript = { readonly file: string; readonly source: string }

export type TileGiven = {
  readonly values: Readonly<Record<string, unknown>>
  readonly answers?: Readonly<Record<string, unknown>>
  readonly commands?: ReadonlyArray<string>
}

export type TileAsk =
  | { readonly kind: 'answer'; readonly name: string; readonly value: unknown }
  | { readonly kind: 'run'; readonly command: string; readonly args: unknown }

type TileEvents = Native.ViewEvents & { readonly ask: { readonly asks: string }; readonly ready: {} }

export const tileView = Native.defineView(
  () => new Native.Element<any, never, TileEvents, 'attn-tile'>('attn-tile'),
  {
    viewName: () => viewName('AttnTileView'),
    props: {
      script: (node, value, host) => {
        const script = value as TileScript
        host.set(node, 'scriptFile', script.file)
        host.set(node, 'scriptSource', script.source)
      },
      given: (node, value, host) => host.set(node, 'given', JSON.stringify(value as TileGiven)),
    },
  },
)

export const readAsks = ({ asks }: { readonly asks: string }): ReadonlyArray<TileAsk> =>
  JSON.parse(asks) as ReadonlyArray<TileAsk>
