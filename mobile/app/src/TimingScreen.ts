import { Share } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Command from '@effect/ui/Command'
import { Effect, Schema } from 'effect'
import { AppMessage, isOwnerMessage } from './model'
import { Owner } from './Owner'
import { Page, pageScroll, paletteOf } from './Page'
import { Phone } from './Phone'
import { navigationOf } from './routes'
import { PrimaryButton } from './ui'

/** The repetitions per case that the modules timing plan asks for. */
const reps = 1000

export const timingLink = 'attn://timing'

export class RunTiming extends Command.Service<RunTiming>()('attn/RunTiming', {
  args: { reps: Schema.Finite },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ reps }) =>
        phone.timing(reps).pipe(
          Effect.match({
            onSuccess: (table) => AppMessage.SucceededRunTiming({ table }),
            onFailure: ({ message }) => AppMessage.FailedRunTiming({ message }),
          }),
        )
    }),
  )
}

const TimingRun = Schema.Union([
  Schema.TaggedStruct('Idle', {}),
  Schema.TaggedStruct('Running', {}),
  Schema.TaggedStruct('Done', { table: Schema.String }),
  Schema.TaggedStruct('Failed', { message: Schema.String }),
])
type TimingRun = typeof TimingRun.Type

const noteOf = (run: TimingRun) => {
  switch (run._tag) {
    case 'Idle':
      return `Runs cases 1 to 5 of the modules timing, ${reps.toLocaleString('en')} repetitions each, on this phone.`
    case 'Running':
      return 'Running. Keep attn open; this takes a few minutes.'
    case 'Done':
      return 'Share the table to bring it to your computer.'
    case 'Failed':
      return run.message
  }
}

export const Timing = Native.component({
  name: 'Timing',
  model: TimingRun,
  message: AppMessage,
  reads: { owner: Owner },
  restore: false,
}).make({
  init: (): TimingRun => ({ _tag: 'Idle' }),
  update: ($, message) => {
    switch (message._tag) {
      case 'PressedRunTiming':
        return $.model._tag === 'Running' ? $.model : $.set({ _tag: 'Running' }).run(RunTiming.make({ reps }))
      case 'SucceededRunTiming':
        return $.set({ _tag: 'Done', table: message.table })
      case 'FailedRunTiming':
        return $.set({ _tag: 'Failed', message: message.message })
      case 'PressedShareTiming':
        return $.model._tag === 'Done'
          ? $.run(
              Share.Share.make({ message: $.model.table, subject: 'attn modules timing' }).pipe(
                Command.asNoop,
              ),
            )
          : $.model
      default: {
        const go = navigationOf(message)
        return go ? $.run(go) : isOwnerMessage(message) ? $.send(Owner, message) : $.model
      }
    }
  },
  view: (h, run) => {
    const owner = h.reads.owner
    const palette = paletteOf(owner)
    return Page(
      h,
      owner,
      { title: 'Timing' },
      pageScroll(h).children(
        h.view.style({ gap: 12, marginTop: 12 }).children(
          h.text
            .prop('accessibilityRole', run._tag === 'Failed' ? 'alert' : 'text')
            .style({ fontSize: 14, color: run._tag === 'Failed' ? palette.error : palette.muted })
            .children(noteOf(run)),
          run._tag === 'Done'
            ? PrimaryButton(h, palette, 'Share table', AppMessage.PressedShareTiming(), false)
            : PrimaryButton(
                h,
                palette,
                run._tag === 'Running' ? 'Running…' : 'Run',
                AppMessage.PressedRunTiming(),
                run._tag === 'Running',
              ),
          run._tag === 'Done'
            ? h.scroll.prop('horizontal', true).children(
                h.text
                  .prop('testID', 'timing-table')
                  .prop('selectable', true)
                  .style({
                    fontFamily: owner.os === 'ios' ? 'Menlo' : 'monospace',
                    fontSize: 11,
                    color: palette.text,
                  })
                  .children(run.table),
              )
            : null,
        ),
      ),
    )
  },
})
