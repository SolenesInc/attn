import { KeyboardAvoidingView, SafeArea } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Command from '@effect/ui/Command'
import * as UiSchema from '@effect/ui/UiSchema'
import { Effect, Schema } from 'effect'
import * as native from './native'
import { card } from './tileProof/proof.generated'
import { tileView } from './TileView'
import { light } from './ui'

const Message = UiSchema.TaggedEnum({
  Asked: { asks: Schema.String },
  Measured: { height: Schema.Finite },
})

const Write = Schema.Struct({
  id: Schema.String,
  path: Schema.Array(Schema.String),
  value: Schema.optionalKey(Schema.Unknown),
})
const readWrites = Schema.decodeSync(Schema.fromJsonString(Schema.Array(Write)))

export class AnswerWrites extends Command.Service<AnswerWrites>()('attn/AnswerWrites', {
  args: { ids: Schema.Array(Schema.String) },
  success: Schema.Void,
}) {
  static readonly layer = this.toLayer(
    Effect.succeed(({ ids }) =>
      Effect.sync(() => {
        for (const id of ids) native.tileView().answer('card', JSON.stringify({ id, outcome: 'ok' }))
      }),
    ),
  )
}

const cardView = (height: number) =>
  tileView
    .prop('testID', 'proof-card')
    .prop('instance', 'card')
    .prop('fits', true)
    .prop('moduleName', 'card')
    .prop('moduleEntry', 'card.luau')
    .prop('moduleFiles', JSON.stringify({ 'card.luau': card }))
    .style({ height, marginHorizontal: 12 })
    .on('height', (event: { readonly height: number }) => Message.Measured({ height: event.height }))
    .on('ask', ({ asks }: { readonly asks: string }) => Message.Asked({ asks }))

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
    Asked: ($, { asks }) => {
      const writes = readWrites(asks)
      let { typed, notes } = $.model
      for (const { path, value } of writes) {
        if (path[0] === 'typed') typed = String(value ?? '')
        if (path[0] === 'notes') notes = String(value ?? '')
      }
      return $.set({ ...$.model, typed, notes }).run(
        AnswerWrites.make({ ids: writes.map(({ id }) => id) }).pipe(Command.asNoop),
      )
    },
    Measured: ($, { height }) =>
      $.set({ ...$.model, heights: [...$.model.heights, Math.round(height * 10) / 10] }),
  },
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
