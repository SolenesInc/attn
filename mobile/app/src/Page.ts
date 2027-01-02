import {
  Animation,
  Dimensions,
  KeyboardAvoidingView,
  Modal,
  Pan,
  Pressable,
  SafeArea,
} from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Subscription from '@effect/ui/Subscription'
import { Effect, Stream } from 'effect'
import { AppMessage, type DiagramState, type OwnerModel, type Zoom } from './model'
import { pushHomeKey } from 'attn-phone-core/push'
import { Empty, PrimaryButton, QuietButton, dark, light, readable, type H, type Palette } from './ui'
import { galleryPage, webView, zoomPage } from './WebView'

export const paletteOf = (owner: Pick<OwnerModel, 'dark'>): Palette => (owner.dark ? dark : light)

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

export const carries = (owner: OwnerModel) => owner.seedVisuals.some(({ carrying }) => carrying === true)

export const pageScroll = (h: H, adjustsForKeyboard = true) =>
  h.scroll
    .style({ flex: 1 })
    .prop('contentContainerStyle', { ...readable, paddingHorizontal: 16, paddingBottom: 24 })
    .prop('keyboardShouldPersistTaps', 'handled')
    .prop('automaticallyAdjustKeyboardInsets', adjustsForKeyboard)

export type Heading =
  | { readonly title: string; readonly note?: { readonly text: string; readonly color: string } }
  | { readonly back: string }
  | { readonly top: Native.ViewElement<AppMessage, never, Native.ViewEvents, 'view'> }

const Header = (h: H, palette: Palette, heading: Exclude<Heading, { readonly top: unknown }>) =>
  h.view
    .style({
      flexDirection: 'row',
      alignItems: 'baseline',
      justifyContent: 'space-between',
      flexWrap: 'wrap',
      columnGap: 12,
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
  foot: Native.ViewElement<AppMessage, any, Native.ViewEvents, 'view'> | null = null,
  bodyScrolls = true,
) => {
  const palette = paletteOf(owner)
  const scrollAdjustsForKeyboard = owner.os === 'ios' && foot === null && bodyScrolls
  return KeyboardAvoidingView(h, {
    props: { enabled: !scrollAdjustsForKeyboard },
    view: (avoiding) =>
      avoiding
        .root(h.view.style({ flex: 1, backgroundColor: palette.page }))
        .children('top' in heading ? heading.top : Header(h, palette, heading), body, foot),
  })
}

export const zoomAfter = (
  message: AppMessage,
): { readonly zoom?: Zoom | null; readonly zoomWidth?: number } | undefined => {
  switch (message._tag) {
    case 'PressedDiagram':
      return { zoom: { kind: 'diagram', svg: message.svg } }
    case 'PressedCloseZoom':
      return { zoom: null }
    case 'MeasuredZoom':
      return { zoomWidth: message.width }
    case 'StartedZoomSwipe':
      return {}
    default:
      return undefined
  }
}

// The kit's StackSwipe takes a swipe that starts this close to the left edge,
// goes back past half the width counting 200 ms of the finger's speed, and
// springs back with StackSlide's transition.
const edge = 50
const settle = Animation.spring({ stiffness: 1000, damping: 500, mass: 3, overshootClamping: true })
const at = (x: number) => ({ transform: [{ translateX: x }] })

const SwipeToClose = <B extends Native.Element<AppMessage, any, any, any, any>>(
  h: H,
  width: number | null,
  view: B,
): B => {
  if (width === null) return view
  const id = h.id('swipe-to-close')
  const springBack = () => Animation.set(id, at(0), settle)
  return Pan(h, {
    element: view.pipe(Animation.named(id), Animation.style(at(0))),
    props: { axis: 'x', capture: true },
    onStart: (g) => (g.x0 < edge && g.dx > 0 ? AppMessage.StartedZoomSwipe() : undefined),
    onMove: (g) => void Animation.set(id, at(Math.max(0, g.dx))),
    onEnd: (g) => {
      if (g.dx + g.vx * 200 >= width / 2) return AppMessage.PressedCloseZoom()
      springBack()
      return undefined
    },
    onCancel: () => void springBack(),
  })
}

export const zoomWidths = Subscription.make(
  'zoom-widths',
  Stream.unwrap(
    Effect.map(Native.Device, (device) =>
      device.os === 'ios'
        ? Stream.concat(Stream.fromEffect(Dimensions.get), Dimensions.changes)
        : Stream.empty,
    ),
  ).pipe(Stream.map(({ window }) => AppMessage.MeasuredZoom({ width: window.width }))),
)

export const ZoomView = (h: H, owner: OwnerModel, zoom: Zoom | null, swipeWidth: number | null) => {
  if (zoom === null) return null
  const palette = paletteOf(owner)
  return Modal(h, { onRequestClose: AppMessage.PressedCloseZoom(), animationType: 'fade' }).children(
    SwipeToClose(h, swipeWidth, SafeArea(h))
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
          .prop(
            'html',
            zoom.kind === 'gallery' ? galleryPage(zoom, palette) : zoomPage(zoom.svg, palette.page),
          )
          .style({ flex: 1, backgroundColor: palette.page }),
      ),
  )
}

export const diagramShown =
  (owner: Pick<OwnerModel, 'diagrams'>) =>
  (code: string): DiagramState =>
    owner.diagrams[code] ?? { status: 'loading' }
