import { Modal, Pressable, SafeArea } from '@effect/ui-native/kit'
import type * as Native from '@effect/ui-native/Native'
import { AppMessage, type DiagramState, type OwnerModel, type Zoom } from './model'
import { pushHomeKey } from './push'
import { SwipeBack } from './SwipeBack'
import { Empty, PrimaryButton, QuietButton, dark, light, type H, type Palette } from './ui'
import { webView, zoomPage } from './WebView'

export const paletteOf = (owner: OwnerModel): Palette => (owner.dark ? dark : light)

export const PushNotes = (h: H, owner: OwnerModel, palette: Palette) => {
  const refused = owner.homes.flatMap(({ pairing }, index, homes) => {
    const key = pushHomeKey(pairing)
    const message = owner.pushRefusals[key]
    const first = homes.findIndex((home) => pushHomeKey(home.pairing) === key)
    return message && first === index ? [`${pairing.homeName}: ${message}`] : []
  })
  const notes = [...(owner.pushNote ? [owner.pushNote] : []), ...refused]
  return notes.length === 0
    ? null
    : h.view
        .style({ gap: 6, marginHorizontal: 4, marginTop: 12 })
        .children(
          ...notes.map((note) =>
            h.text
              .prop('accessibilityRole', 'alert')
              .style({ fontSize: 14, color: palette.error })
              .children(note),
          ),
        )
}

export const Unreadable = (h: H, owner: OwnerModel, palette: Palette) =>
  owner.unreadablePairings === ''
    ? null
    : h.text
        .prop('accessibilityRole', 'alert')
        .style({ fontSize: 14, color: palette.error, marginHorizontal: 4, marginTop: 12 })
        .children(owner.unreadablePairings)

export const PairHint = (h: H, owner: OwnerModel, palette: Palette) =>
  h.view.children(
    Unreadable(h, owner, palette),
    Empty(
      h,
      palette,
      'Pair this phone with attn to see your agents here.',
      'On your computer, open attn → Settings → Phones and choose Pair.',
    ),
    PrimaryButton(h, palette, 'Pair a home', AppMessage.PressedPairingsTab(), false),
  )

export const pageScroll = (h: H) =>
  h.scroll
    .style({ flex: 1 })
    .prop('contentContainerStyle', { paddingHorizontal: 16, paddingBottom: 24 })
    .prop('keyboardShouldPersistTaps', 'handled')

export type Heading =
  | { readonly title: string; readonly note?: { readonly text: string; readonly color: string } }
  | { readonly back: string }

const Header = (h: H, palette: Palette, heading: Heading) =>
  h.view
    .style({
      flexDirection: 'row',
      alignItems: 'baseline',
      justifyContent: 'space-between',
      paddingTop: 12,
      paddingHorizontal: 16,
      paddingBottom: 8,
    })
    .children(
      'back' in heading
        ? Pressable(h, {
            onPress: AppMessage.PressedBack(),
            props: { hitSlop: 8, pressedStyle: { opacity: 0.5 } },
          })
            .prop('accessibilityRole', 'button')
            .prop('accessibilityLabel', heading.back)
            .children(
              h.text.style({ fontSize: 17, fontWeight: '600', color: palette.accent }).children(heading.back),
            )
        : h.text
            .prop('accessibilityRole', 'header')
            .style({ fontSize: 28, fontWeight: '700', color: palette.text })
            .children(heading.title),
      'note' in heading && heading.note
        ? h.text
            .style({ fontSize: 16, fontWeight: '600', color: heading.note.color })
            .children(heading.note.text)
        : null,
    )

export const Page = <R>(
  h: H,
  owner: OwnerModel,
  heading: Heading,
  body: Native.NoTextInput<AppMessage, R>,
) => {
  const palette = paletteOf(owner)
  return SwipeBack(
    h,
    'back' in heading ? owner.swipeBackWidth : null,
    'page',
    h.view.style({ flex: 1, backgroundColor: palette.page }).children(Header(h, palette, heading), body),
  )
}

export const zoomAfter = (zoom: Zoom | null, message: AppMessage): Zoom | null | undefined => {
  switch (message._tag) {
    case 'PressedImage':
      return { kind: 'image', url: message.url, alt: message.alt }
    case 'PressedDiagram':
      return { kind: 'diagram', svg: message.svg }
    case 'PressedCloseZoom':
      return null
    case 'PressedBack':
      return zoom === null ? undefined : null
    default:
      return undefined
  }
}

export const ZoomView = (h: H, owner: OwnerModel, zoom: Zoom | null) => {
  if (zoom === null) return null
  const palette = paletteOf(owner)
  return Modal(h, { onRequestClose: AppMessage.PressedCloseZoom(), animationType: 'fade' }).children(
    SwipeBack(h, owner.swipeBackWidth, 'zoom', SafeArea(h))
      .prop('testID', 'zoom')
      .style({ flex: 1, backgroundColor: palette.page })
      .children(
        h.view
          .style({
            flexDirection: 'row',
            justifyContent: 'flex-end',
            paddingHorizontal: 16,
            paddingVertical: 12,
          })
          .children(QuietButton(h, palette, 'Done', AppMessage.PressedCloseZoom())),
        webView
          .prop('html', zoomPage(zoom.kind === 'image' ? zoom : { svg: zoom.svg }, palette.page))
          .style({ flex: 1, backgroundColor: palette.page }),
      ),
  )
}

export const diagramShown =
  (owner: OwnerModel) =>
  (code: string): DiagramState =>
    owner.diagrams[code] ?? { status: 'loading' }
