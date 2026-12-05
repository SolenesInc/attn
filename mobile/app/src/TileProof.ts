import { SafeArea } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as UiSchema from '@effect/ui/UiSchema'
import { Schema } from 'effect'
import { board } from './tileProof/proof.generated'
import { readAsks, tileView } from './TileView'
import { light } from './ui'

const columns = ['Backlog', 'Doing', 'Review', 'Done']

const cards = Array.from({ length: 12 }, (_, i) => ({
  id: `c-${i}`,
  title: `Card ${i}`,
  column: (i % columns.length) + 1,
}))

const Message = UiSchema.TaggedEnum({ Asked: { asks: Schema.String } })

export const TileProof = Native.component({
  name: 'TileProof',
  model: Schema.Struct({ answers: Schema.Finite, last: Schema.String }),
  message: Message,
}).make({
  init: () => ({ answers: 0, last: 'none' }),
  update: {
    Asked: ($, { asks }) => {
      const answered = readAsks({ asks }).flatMap((ask) => (ask.kind === 'answer' ? [ask] : []))
      const last = answered.at(-1)
      return last === undefined
        ? $.model
        : $.set({
            answers: $.model.answers + answered.length,
            last: `${last.name} ${JSON.stringify(last.value)}`,
          })
    },
  },
  view: (h, model) =>
    SafeArea(h)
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
      ),
})
