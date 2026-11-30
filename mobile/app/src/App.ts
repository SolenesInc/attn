import { Pressable, SafeArea } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Component from '@effect/ui/Component'
import { Layer, Schema } from 'effect'
import { Ask, CopyText } from './AskScreen'
import { Garden, MoveSeed, Seed } from './GardenScreen'
import { AppMessage, isOwnerMessage, type OwnerModel } from './model'
import {
  AddNote,
  EndWait,
  GetAskSeedMentions,
  GetSeed,
  LoadImage,
  LoadPairings,
  Owner,
  PairWithCode,
  RegisterPush,
  RevokePairing,
  SavePairings,
  ScanCode,
  SendAnswer,
  SendPrompt,
  StartCrewMember,
} from './Owner'
import { paletteOf } from './Page'
import { Pairings } from './PairingsScreen'
import { Phone } from './Phone'
import { Queue } from './QueueScreen'
import { SendKey, Session } from './SessionScreen'
import { readRendered, rendererPage, webView } from './WebView'
import { dark, light, type H, type Palette } from './ui'

const Tab = (h: H, palette: Palette, label: string, on: boolean, onPress: AppMessage) =>
  Pressable(h, { onPress })
    .prop('accessibilityRole', 'tab')
    .prop('accessibilityLabel', label)
    .prop('accessibilityState', { selected: on })
    .style({ flex: 1, paddingVertical: 12, alignItems: 'center' })
    .children(
      h.text
        .style({ fontSize: 15, fontWeight: '600', color: on ? palette.accent : palette.muted })
        .children(label),
    )

// Past the tallest bottom inset: the 34 pt home indicator on a Face ID iPhone,
// 48 dp of Android's three-button navigation.
const bottomInsetReach = 200

const TabBarSurfacePastBottomEdge = (h: H, palette: Palette) =>
  h.view.style({
    position: 'absolute',
    top: '100%',
    left: 0,
    right: 0,
    height: bottomInsetReach,
    backgroundColor: palette.surface,
  })

const TabBar = Native.component({
  name: 'TabBar',
  model: Schema.Null,
  message: AppMessage,
  reads: { owner: Owner },
}).make({
  init: () => null,
  update: ($, message) => (isOwnerMessage(message) ? $.send(Owner, message) : $.model),
  view: (h) => {
    const { screen } = h.reads.owner
    const palette = paletteOf(h.reads.owner)
    return h.view
      .style({
        flexDirection: 'row',
        borderTopWidth: 1,
        borderTopColor: palette.line,
        backgroundColor: palette.surface,
      })
      .children(
        TabBarSurfacePastBottomEdge(h, palette),
        Tab(h, palette, 'Queue', screen === 'queue' || screen === 'ask', AppMessage.PressedQueueTab()),
        Tab(h, palette, 'Garden', screen === 'garden' || screen === 'seed', AppMessage.PressedGardenTab()),
        Tab(h, palette, 'Pairings', screen === 'pairings', AppMessage.PressedPairingsTab()),
      )
  },
})

const DiagramRenderers = Native.component({
  name: 'DiagramRenderers',
  model: Schema.Null,
  message: AppMessage,
  reads: { owner: Owner },
}).make({
  init: () => null,
  update: ($, message) => (isOwnerMessage(message) ? $.send(Owner, message) : $.model),
  view: (h) => {
    const { diagrams, dark } = h.reads.owner
    const loading = Object.entries(diagrams).filter(([, shown]) => shown.status === 'loading')
    return h.view
      .prop('pointerEvents', 'none')
      .style({ position: 'absolute', left: 0, right: 0, top: 0, height: 1, opacity: 0 })
      .children(
        ...loading.slice(0, 1).map(([code]) =>
          webView
            .key(code)
            .prop('testID', 'diagram-renderer')
            .prop('html', rendererPage(code, dark))
            .style({ width: '100%', height: 1 })
            .on('message', ({ data }: { readonly data: string }) => {
              const rendered = readRendered(data)
              return 'svg' in rendered
                ? AppMessage.RenderedDiagram({ code, ...rendered })
                : AppMessage.FailedDiagram({ code, message: rendered.error })
            }),
        ),
      )
  },
})

const ScreenOf = (h: Native.H<never>, screen: OwnerModel['screen'], key: string) => {
  switch (screen) {
    case 'queue':
      return Queue(h, { key })
    case 'pairings':
      return Pairings(h, { key })
    case 'garden':
      return Garden(h, { key })
    case 'ask':
      return Ask(h, { key })
    case 'seed':
      return Seed(h, { key })
    case 'session':
      return Session(h, { key })
  }
}

export const AppNoDeps = Native.component({ name: 'App', model: Schema.Null, message: Schema.Never }).make({
  init: () => null,
  update: ($) => $.model,
  view: (h) =>
    Owner(h, {
      view: ({ screen, screenKey, dark: isDark }) =>
        SafeArea(h)
          .style({ flex: 1, backgroundColor: (isDark ? dark : light).page })
          .children(
            ScreenOf(h, screen, screenKey),
            screen === 'session' ? null : TabBar(h, {}),
            screen === 'session' ? null : DiagramRenderers(h, {}),
          ),
    }),
})

export const appLayers = Layer.mergeAll(
  LoadPairings.layer,
  SavePairings.layer,
  ScanCode.layer,
  PairWithCode.layer,
  StartCrewMember.layer,
  RevokePairing.layer,
  RegisterPush.layer,
  SendPrompt.layer,
  SendKey.layer,
  SendAnswer.layer,
  GetAskSeedMentions.layer,
  LoadImage.layer,
  CopyText.layer,
  GetSeed.layer,
  AddNote.layer,
  MoveSeed.layer,
  EndWait.layer,
)

export const App = AppNoDeps.pipe(Component.provide(appLayers.pipe(Layer.provideMerge(Phone.layer))))
