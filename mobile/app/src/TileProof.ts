import { Pressable, SafeArea } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as UiSchema from '@effect/ui/UiSchema'
import * as Subscription from '@effect/ui/Subscription'
import { ModuleSave } from 'attn-phone-core/moduleData'
import { Effect, Queue, Schema, Stream } from 'effect'
import * as native from './native'
import { board, pulse } from './tileProof/proof.generated'
import { tileView } from './TileView'
import { light } from './ui'

const Message = UiSchema.TaggedEnum({
  Saved: { instance: Schema.String, saves: Schema.Array(ModuleSave) },
  PressedCover: {},
})

const saves = Subscription.make(
  'tile-proof-saves',
  Stream.callback<typeof Message.Type>((queue) =>
    Effect.acquireRelease(
      Effect.sync(() =>
        native
          .tileView()
          .addListener('onSave', ({ instance, saves }) =>
            Queue.offerUnsafe(
              queue,
              Message.Saved({ instance, saves: JSON.parse(saves) as ReadonlyArray<ModuleSave> }),
            ),
          ),
      ),
      (listening) => Effect.sync(() => listening.remove()),
    ).pipe(Effect.andThen(Effect.never)),
  ),
)

const screen = (name: string, source: string, kept: ReadonlyArray<string>) =>
  tileView
    .prop('instance', name)
    .prop('moduleName', name)
    .prop('moduleEntry', `${name}.luau`)
    .prop('moduleFiles', JSON.stringify({ [`${name}.luau`]: source }))
    .prop(
      'moduleKept',
      JSON.stringify({
        module: name,
        names: Object.fromEntries(kept.map((data) => [data, 'machine'])),
        saved: {},
      }),
    )

const orderOf = (value: unknown) =>
  (value as { readonly order: ReadonlyArray<ReadonlyArray<string>> }).order
    .map((ids) => ids.join(' '))
    .join(' | ')

export const TileProof = Native.component({
  name: 'TileProof',
  model: Schema.Struct({
    order: Schema.String,
    frames: Schema.Finite,
    shows: Schema.Finite,
    away: Schema.Finite,
    covered: Schema.Boolean,
  }),
  message: Message,
}).make({
  init: () => ({ order: 'none', frames: 0, shows: 0, away: 0, covered: false }),
  update: {
    Saved: ($, { instance, saves }) => {
      let { order, frames, shows, away } = $.model
      for (const { name, value } of saves) {
        if (instance === 'board' && name === 'columns') order = orderOf(value)
        else if (name === 'frames') frames = Number(value)
        else if (name === 'shown') {
          const shown = value as { readonly times: number; readonly away: number }
          shows = shown.times
          away = shown.away
        }
      }
      return $.set({ ...$.model, order, frames, shows, away })
    },
    PressedCover: ($) => $.set({ ...$.model, covered: !$.model.covered }),
  },
  subscriptions: () => [saves],
  view: (h, model) => {
    const pulseLabel = `pulse frames ${model.frames}, shown ${model.shows}, away ${model.away.toFixed(1)}`
    return SafeArea(h)
      .style({ flex: 1, backgroundColor: light.page })
      .children(
        h.text
          .style({ fontSize: 17, fontWeight: '600', color: light.text, padding: 16 })
          .children('Tile proof'),
        screen('board', board, ['columns'])
          .prop('testID', 'tile-proof-view')
          .style({ height: 360, marginHorizontal: 8 }),
        h.text
          .prop('testID', 'tile-proof-order')
          .prop('accessibilityLabel', `saved order ${model.order}`)
          .style({ fontSize: 13, color: light.muted, padding: 16 })
          .children(`saved order ${model.order}`),
        h.view.style({ flexDirection: 'row', alignItems: 'center', paddingHorizontal: 16 }).children(
          h.text
            .prop('testID', 'tile-proof-pulse')
            .prop('accessibilityLabel', pulseLabel)
            .style({ flex: 1, fontSize: 13, color: light.muted })
            .children(pulseLabel),
          Pressable(h, { onPress: Message.PressedCover() })
            .prop('testID', 'tile-proof-cover')
            .prop('accessibilityRole', 'button')
            .prop('accessibilityLabel', model.covered ? 'Uncover' : 'Cover')
            .style({ padding: 8 })
            .children(
              h.text.style({ fontSize: 15, color: light.text }).children(model.covered ? 'Uncover' : 'Cover'),
            ),
        ),
        h.view.style({ opacity: model.covered ? 0 : 1 }).children(
          h.scroll
            .prop('testID', 'tile-proof-pulse-scroll')
            .style({ height: 160 })
            .children(
              screen('pulse', pulse, ['frames', 'shown'])
                .prop('testID', 'tile-proof-pulse-view')
                .style({ height: 100, marginHorizontal: 8 }),
              h.view.style({ height: 400 }),
            ),
        ),
      )
  },
})
