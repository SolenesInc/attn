import { Pressable, SafeArea } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as UiSchema from '@effect/ui/UiSchema'
import { Schema } from 'effect'
import { board, pulse } from './tileProof/proof.generated'
import { readAsks, tileView } from './TileView'
import { light } from './ui'

const columns = ['Backlog', 'Doing', 'Review', 'Done']

const cards = Array.from({ length: 12 }, (_, i) => ({
  id: `c-${i}`,
  title: `Card ${i}`,
  column: (i % columns.length) + 1,
}))

const Message = UiSchema.TaggedEnum({
  Asked: { asks: Schema.String },
  Pulsed: { asks: Schema.String },
  PressedCover: {},
})

const answersOf = (asks: string) => readAsks({ asks }).flatMap((ask) => (ask.kind === 'answer' ? [ask] : []))

export const TileProof = Native.component({
  name: 'TileProof',
  model: Schema.Struct({
    answers: Schema.Finite,
    last: Schema.String,
    frames: Schema.Finite,
    shows: Schema.Finite,
    away: Schema.Finite,
    covered: Schema.Boolean,
  }),
  message: Message,
}).make({
  init: () => ({ answers: 0, last: 'none', frames: 0, shows: 0, away: 0, covered: false }),
  update: {
    Asked: ($, { asks }) => {
      const answered = answersOf(asks)
      const last = answered.at(-1)
      return last === undefined
        ? $.model
        : $.set({
            ...$.model,
            answers: $.model.answers + answered.length,
            last: `${last.name} ${JSON.stringify(last.value)}`,
          })
    },
    Pulsed: ($, { asks }) =>
      $.set(
        answersOf(asks).reduce(
          (model, { name, value }) =>
            name === 'frames'
              ? { ...model, frames: Number(value) }
              : name === 'away'
                ? { ...model, shows: model.shows + 1, away: Number(value) }
                : model,
          $.model,
        ),
      ),
    PressedCover: ($) => $.set({ ...$.model, covered: !$.model.covered }),
  },
  view: (h, model) => {
    const pulseLabel = `pulse frames ${model.frames}, shown ${model.shows}, away ${model.away.toFixed(1)}`
    return SafeArea(h)
      .style({ flex: 1, backgroundColor: light.page })
      .children(
        h.text
          .style({ fontSize: 17, fontWeight: '600', color: light.text, padding: 16 })
          .children('Tile proof'),
        tileView
          .prop('testID', 'tile-proof-view')
          .prop('instance', 'proof')
          .prop('script', board)
          .prop('given', { values: { board: { columns, cards } } })
          .style({ height: 360, marginHorizontal: 8 })
          .on('ask', ({ asks }: { readonly asks: string }) => Message.Asked({ asks })),
        h.text
          .prop('testID', 'tile-proof-answers')
          .prop('accessibilityLabel', `answers ${model.answers}, last ${model.last}`)
          .style({ fontSize: 13, color: light.muted, padding: 16 })
          .children(`answers ${model.answers}, last ${model.last}`),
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
              tileView
                .prop('testID', 'tile-proof-pulse-view')
                .prop('instance', 'pulse')
                .prop('script', pulse)
                .prop('given', { values: {} })
                .style({ height: 100, marginHorizontal: 8 })
                .on('ask', ({ asks }: { readonly asks: string }) => Message.Pulsed({ asks })),
              h.view.style({ height: 400 }),
            ),
        ),
      )
  },
})
