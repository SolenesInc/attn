import { KeyboardAvoidingView, SafeArea } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as UiSchema from '@effect/ui/UiSchema'
import * as Subscription from '@effect/ui/Subscription'
import { ModuleSave } from 'attn-phone-core/moduleData'
import { Effect, Queue, Schema, Stream } from 'effect'
import * as native from './native'
import { card } from './tileProof/proof.generated'
import { tileView } from './TileView'
import { light } from './ui'

const Message = UiSchema.TaggedEnum({
  Saved: { instance: Schema.String, saves: Schema.Array(ModuleSave) },
  Measured: { height: Schema.Finite },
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

const cardView = (height: number) =>
  tileView
    .prop('testID', 'proof-card')
    .prop('instance', 'card')
    .prop('fits', true)
    .prop('moduleName', 'card')
    .prop('moduleEntry', 'card.luau')
    .prop('moduleFiles', JSON.stringify({ 'card.luau': card }))
    .prop(
      'moduleKept',
      JSON.stringify({ module: 'card', names: { typed: 'machine', notes: 'machine' }, saved: {} }),
    )
    .style({ height, marginHorizontal: 12 })
    .on('height', (event: { readonly height: number }) => Message.Measured({ height: event.height }))

export const TileProof = Native.component({
  name: 'TileProof',
  model: Schema.Struct({
    heights: Schema.Array(Schema.Finite),
    typed: Schema.String,
    notes: Schema.String,
  }),
  message: Message,
}).make({
  init: () => ({ heights: [], typed: '', notes: '' }),
  update: {
    Saved: ($, { saves }) => {
      let { typed, notes } = $.model
      for (const { name, value } of saves) {
        if (name === 'typed') typed = String(value ?? '')
        if (name === 'notes') notes = String(value ?? '')
      }
      return $.set({ ...$.model, typed, notes })
    },
    Measured: ($, { height }) =>
      $.set({ ...$.model, heights: [...$.model.heights, Math.round(height * 10) / 10] }),
  },
  subscriptions: () => [saves],
  view: (h, model) => {
    const line = (name: string, value: string) =>
      h.text
        .key(name)
        .prop('testID', name)
        .prop('accessibilityLabel', `${name} ${value}`)
        .style({ fontSize: 12, color: light.muted, paddingHorizontal: 16, paddingVertical: 4 })
        .children(`${name}: ${value}`)
    return KeyboardAvoidingView(h, {
      view: (avoiding) =>
        avoiding.root(h.view.style({ flex: 1, backgroundColor: light.page })).children(
          SafeArea(h)
            .style({ flex: 1 })
            .children(
              h.scroll
                .prop('keyboardShouldPersistTaps', 'handled')
                .style({ flex: 1 })
                .children(
                  line('typed', model.typed),
                  line('notes', model.notes),
                  line('heights', model.heights.join(' ')),
                  h.input
                    .key('elsewhere')
                    .prop('testID', 'elsewhere')
                    .prop('placeholder', 'A field of the phone app')
                    .style({
                      fontSize: 15,
                      padding: 12,
                      margin: 12,
                      borderWidth: 1,
                      borderColor: light.muted,
                    }),
                  h.view.key('space').style({ height: 380 }),
                  cardView(model.heights.at(-1) ?? 1).key('card'),
                  h.text
                    .key('below')
                    .style({ fontSize: 15, color: light.text, padding: 16 })
                    .children('The row below the card'),
                  h.view.key('end').style({ height: 200 }),
                ),
            ),
        ),
    })
  },
})
