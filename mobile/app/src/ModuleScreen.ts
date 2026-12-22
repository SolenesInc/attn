import { Pressable, Share } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Command from '@effect/ui/Command'
import { keptBy, sidebarScreen } from 'attn-phone-core/moduleData'
import { Effect, Schema } from 'effect'
import { AppMessage, isOwnerMessage } from './model'
import { Owner, moduleInstance } from './Owner'
import { Page, paletteOf } from './Page'
import { Phone } from './Phone'
import { AppRoute, navigationOf, open } from './routes'
import { readAsks, tileView } from './TileView'
import { Empty } from './ui'

export class ModuleTiming extends Command.Service<ModuleTiming>()('attn/ModuleTiming', {
  args: { instance: Schema.String },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ instance }) =>
        phone.moduleTiming(instance).pipe(
          Effect.match({
            onSuccess: (table) => AppMessage.SucceededModuleTiming({ table }),
            onFailure: ({ message }) => AppMessage.FailedModuleTiming({ message }),
          }),
        )
    }),
  )
}

const opened = (pairingId: string, asks: string) =>
  readAsks({ asks }).flatMap((ask) => {
    const id =
      ask.kind === 'run' && ask.command === 'open' ? (ask.args as { readonly id?: unknown }).id : undefined
    return typeof id === 'string' ? [open(AppRoute.Session({ params: { pairingId, sessionId: id } }))] : []
  })

export const ModuleScreen = Native.component({
  name: 'ModuleScreen',
  props: Schema.Struct({ pairingId: Schema.String }),
  model: Schema.Struct({ failed: Schema.String }),
  message: AppMessage,
  reads: { owner: Owner },
  restore: false,
}).make({
  init: () => ({ failed: '' }),
  update: ($, message) => {
    const { pairingId } = $.props
    switch (message._tag) {
      case 'AskedByModule':
        return $.run(...opened(pairingId, message.asks))
      case 'PressedShareModuleTiming':
        return $.set({ failed: '' }).run(ModuleTiming.make({ instance: moduleInstance(pairingId) }))
      case 'SucceededModuleTiming':
        return $.run(
          Share.Share.make({ message: message.table, subject: 'attn module timing' }).pipe(Command.asNoop),
        )
      case 'FailedModuleTiming':
        return $.set({ failed: message.message })
      default: {
        const go = navigationOf(message)
        return go ? $.run(go) : isOwnerMessage(message) ? $.send(Owner, message) : $.model
      }
    }
  },
  view: (h, model) => {
    const owner = h.reads.owner
    const palette = paletteOf(owner)
    const { pairingId } = h.props
    const home = owner.homes.find((candidate) => candidate.pairing.id === pairingId)
    const shown = home ? sidebarScreen(home.modules, home.attnData) : null
    return Page(
      h,
      owner,
      { back: 'Queue' },
      shown === null
        ? h.view.children(Empty(h, palette, 'This home shows no module screen.'))
        : h.view.style({ flex: 1 }).children(
            tileView
              .key(`${shown.module.name}/${shown.module.version}/${shown.screen.name}`)
              .prop('testID', 'module-screen')
              .prop('instance', moduleInstance(pairingId))
              .prop('moduleName', shown.module.name)
              .prop('moduleEntry', shown.screen.script)
              .prop('moduleFiles', JSON.stringify(shown.module.files))
              .prop('moduleKept', JSON.stringify(keptBy(shown.module, owner.moduleData[pairingId] ?? {})))
              .style({ flex: 1 })
              .on('ready', () => AppMessage.ReadiedModuleView({ pairingId }))
              .on('ask', ({ asks }: { readonly asks: string }) => AppMessage.AskedByModule({ asks })),
            Pressable(h, { onPress: AppMessage.PressedShareModuleTiming() })
              .prop('testID', 'share-module-timing')
              .prop('accessibilityRole', 'button')
              .prop('accessibilityLabel', 'Share timing')
              .style({ padding: 14, alignItems: 'center' })
              .children(
                h.text
                  .style({ fontSize: 15, color: model.failed === '' ? palette.accent : palette.error })
                  .children(model.failed === '' ? 'Share timing' : model.failed),
              ),
          ),
    )
  },
})
