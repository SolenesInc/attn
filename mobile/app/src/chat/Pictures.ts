import { Image, Pressable } from '@effect/ui-native/kit'
import type * as Native from '@effect/ui-native/Native'
import * as Command from '@effect/ui/Command'
import { counted, pictureNames } from 'attn-phone-core/chat/words'
import { Effect, Schema } from 'effect'
import type { ChatPicture } from 'attn-phone-core/chat/draft'
import { AppMessage, type GalleryPicture, type OpenSession, type Zoom } from '../model'
import { ImageRefusedError, Phone } from '../Phone'
import type { ChatPalette, H } from '../ui'
import { RoundedWords, roundedBackdrop } from '../roundedText'
import { Icon, Spinner } from './Marks'

export const PictureState = Schema.Union([
  Schema.Struct({ status: Schema.Literal('loading') }),
  Schema.Struct({ status: Schema.Literal('loaded'), url: Schema.String }),
  Schema.Struct({ status: Schema.Literal('failed'), message: Schema.String, retry: Schema.Boolean }),
])
export type PictureState = typeof PictureState.Type

export type PictureStates = Readonly<Record<string, PictureState>>

export class LoadPicture extends Command.Service<LoadPicture>()('attn/LoadPicture', {
  args: { pairingId: Schema.String, sessionId: Schema.String, id: Schema.String },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, sessionId, id }) =>
        phone.fetchImage(pairingId, { cmd: 'chat_picture', session_id: sessionId, picture_id: id }).pipe(
          Effect.match({
            onSuccess: (url) => AppMessage.SucceededLoadPicture({ id, url }),
            onFailure: (error) =>
              AppMessage.FailedLoadPicture({
                id,
                message: error.message,
                retry: !(error instanceof ImageRefusedError),
              }),
          }),
        )
    }),
  )
}

export const picturesAfter = (
  pictures: PictureStates,
  open: OpenSession,
  message: AppMessage,
):
  | { readonly pictures: PictureStates; readonly run: ReadonlyArray<ReturnType<typeof LoadPicture.make>> }
  | undefined => {
  switch (message._tag) {
    case 'DrewPicture':
      return pictures[message.id] === undefined
        ? loadPictures(pictures, open, [message.id])
        : { pictures, run: [] }
    case 'PressedRetryPictures':
      return loadPictures(pictures, open, message.ids)
    case 'SucceededLoadPicture':
      return { pictures: { ...pictures, [message.id]: { status: 'loaded', url: message.url } }, run: [] }
    case 'FailedLoadPicture': {
      const { id, message: why, retry } = message
      return { pictures: { ...pictures, [id]: { status: 'failed', message: why, retry } }, run: [] }
    }
    default:
      return undefined
  }
}

export const failedToLoad = (pictures: PictureStates, ids: ReadonlyArray<string>): ReadonlyArray<string> =>
  ids.filter((id) => {
    const shown = pictures[id]
    return shown?.status === 'failed' && shown.retry
  })

export const loadPictures = (pictures: PictureStates, open: OpenSession, ids: ReadonlyArray<string>) => ({
  pictures: { ...pictures, ...Object.fromEntries(ids.map((id) => [id, { status: 'loading' as const }])) },
  run: ids.map((id) => LoadPicture.make({ ...open, id })),
})

const nameOf = (at: number, of: number) => (of === 1 ? 'Picture' : `Picture ${at + 1}`)

export const galleryOf = (
  pictures: PictureStates,
  ids: ReadonlyArray<string>,
  pressed: string,
): Zoom | null => {
  const loaded = ids.flatMap((id, at): ReadonlyArray<GalleryPicture & { readonly id: string }> => {
    const shown = pictures[id]
    return shown?.status === 'loaded' ? [{ id, url: shown.url, name: nameOf(at, ids.length) }] : []
  })
  const at = loaded.findIndex(({ id }) => id === pressed)
  return at < 0 ? null : { kind: 'gallery', pictures: loaded.map(({ url, name }) => ({ url, name })), at }
}

const sentLongest = 240
const sentLeast = 24

export const sentSize = ({ width, height }: ChatPicture) => {
  const [w, h] = [Math.max(1, width), Math.max(1, height)]
  const scale = Math.min(1, sentLongest / w, sentLongest / h)
  return { width: Math.max(sentLeast, w * scale), height: Math.max(sentLeast, h * scale) }
}

const pressedStyle = { opacity: 0.6 }

const Tile = (
  h: H,
  palette: ChatPalette,
  pictures: PictureStates,
  ids: ReadonlyArray<string>,
  at: number,
  size: { readonly width: number; readonly height: number },
  framed: boolean,
) => {
  const id = ids[at]!
  const shown = pictures[id]
  const name = nameOf(at, ids.length)
  const loaded = shown?.status === 'loaded'
  return Pressable(h, {
    onPress: AppMessage.PressedPicture({ ids, id }),
    props: { disabled: !loaded, pressedStyle },
  })
    .prop('accessible', true)
    .prop('accessibilityRole', loaded ? 'imagebutton' : 'image')
    .prop('accessibilityLabel', name)
    .prop('accessibilityState', { disabled: !loaded, busy: shown?.status === 'loading' })
    .style({
      ...size,
      borderRadius: 12,
      borderWidth: framed || !loaded ? 1 : 0,
      borderColor: palette.line,
      backgroundColor: palette.page,
      overflow: 'hidden',
      alignItems: 'center',
      justifyContent: 'center',
    })
    .on('layout', () => (shown === undefined ? AppMessage.DrewPicture({ id }) : undefined))
    .children(
      loaded
        ? Image(h, { source: { uri: shown.url }, resizeMethod: 'resize' })
            .prop('accessible', false)
            .style({ width: '100%', height: '100%', resizeMode: 'cover' })
        : shown?.status === 'failed'
          ? null
          : Spinner(h, palette, 14),
    )
}

export const SentPictures = (
  h: H,
  palette: ChatPalette,
  pictures: PictureStates,
  sent: ReadonlyArray<ChatPicture>,
) => {
  const ids = sent.map(({ id }) => id)
  const failed = ids.flatMap((id) => {
    const shown = pictures[id]
    return shown?.status === 'failed' ? [shown] : []
  })
  const again = failedToLoad(pictures, ids)
  return h.view.style({ gap: 6 }).children(
    h.view
      .prop('accessibilityRole', 'list')
      .style({ flexDirection: 'row', flexWrap: 'wrap', gap: 8 })
      .children(
        ...sent.map((picture, at) =>
          h.view.key(picture.id).children(Tile(h, palette, pictures, ids, at, sentSize(picture), false)),
        ),
      ),
    failed.length === 0
      ? null
      : h.text
          .prop('accessibilityRole', 'alert')
          .style({ fontSize: 13, lineHeight: 18, color: palette.error })
          .children(`Couldn’t load ${counted(failed.length, 'picture', 'pictures')}: ${failed[0]!.message}`),
    again.length === 0
      ? null
      : Pressable(h, { onPress: AppMessage.PressedRetryPictures({ ids: again }), props: { pressedStyle } })
          .prop('accessibilityRole', 'button')
          .prop('accessibilityLabel', 'Try again')
          .style({ minHeight: 44, justifyContent: 'center', alignSelf: 'flex-start' })
          .children(
            h.text.style({ fontSize: 13, fontWeight: '600', color: palette.accent }).children('Try again'),
          ),
  )
}

export const SaidWithChips = (
  h: H,
  look: Native.TextElement<AppMessage, any, Native.TextEvents>,
  said: string,
  {
    chip,
    ids,
    opens,
  }: { readonly chip: string; readonly ids: ReadonlyArray<string>; readonly opens: boolean },
) => {
  const pieces = pictureNames(said, ids.length)
  if (pieces.every((piece) => typeof piece === 'string')) return look.children(said)
  const Chip = (at: number, label: string) => {
    const name = h.text.style({ fontWeight: '500' })
    const pressed = name
      .prop('accessibilityRole', 'button')
      .prop('accessibilityLabel', label)
      .on('press', () => AppMessage.PressedPicture({ ids, id: ids[at]! }))
    return RoundedWords(h, { color: chip, radius: 5, above: 1, sides: 8 }, opens ? pressed : name, label)
  }
  return roundedBackdrop.children(
    look.children(
      ...pieces.map((piece) => (typeof piece === 'string' ? piece : Chip(piece.at, piece.label))),
    ),
  )
}

const draftSide = 72
const removeReach = 10
export const trayHeight = draftSide + removeReach

export const DraftPictures = (
  h: H,
  palette: ChatPalette,
  open: OpenSession,
  pictures: PictureStates,
  attached: ReadonlyArray<ChatPicture>,
) => {
  const ids = attached.map(({ id }) => id)
  return h.scroll
    .prop('horizontal', true)
    .prop('showsHorizontalScrollIndicator', false)
    .prop('keyboardShouldPersistTaps', 'handled')
    .prop('accessibilityRole', 'list')
    .prop('accessibilityLabel', 'Attached pictures')
    .style({ flexGrow: 0, height: trayHeight })
    .children(
      ...ids.map((id, at) => {
        const name = nameOf(at, ids.length)
        const failed = pictures[id]?.status === 'failed'
        return h.view
          .key(id)
          .style({ width: draftSide + removeReach, height: trayHeight, paddingTop: removeReach })
          .children(
            Tile(h, palette, pictures, ids, at, { width: draftSide, height: draftSide }, true),
            failed
              ? Pressable(h, {
                  onPress: AppMessage.PressedRetryPictures({ ids: [id] }),
                  props: { pressedStyle },
                })
                  .prop('accessibilityRole', 'button')
                  .prop('accessibilityLabel', `${name} did not load. Try again`)
                  .style({
                    position: 'absolute',
                    top: removeReach,
                    left: 0,
                    width: draftSide,
                    height: draftSide,
                    alignItems: 'center',
                    justifyContent: 'flex-end',
                    paddingBottom: 8,
                  })
                  .children(
                    h.text.style({ fontSize: 11, color: palette.error }).children('Not loaded'),
                    h.text
                      .style({ fontSize: 11, fontWeight: '600', color: palette.accent })
                      .children('Try again'),
                  )
              : null,
            Pressable(h, {
              onPress: AppMessage.RemovedDraftPicture({ ...open, id }),
              props: { pressedStyle },
            })
              .prop('accessibilityRole', 'button')
              .prop('accessibilityLabel', `Remove ${name.toLowerCase()}`)
              .style({ position: 'absolute', top: 0, right: 0, width: 44, height: 44 })
              .children(
                h.view
                  .style({
                    position: 'absolute',
                    top: 3,
                    right: 3,
                    width: 22,
                    height: 22,
                    borderRadius: 11,
                    alignItems: 'center',
                    justifyContent: 'center',
                    backgroundColor: palette.text,
                  })
                  .children(Icon(h, 'close', 12, palette.page)),
              ),
          )
      }),
    )
}

export const DraftPicturesTile = (h: H, palette: ChatPalette, attached: ReadonlyArray<ChatPicture>) =>
  Pressable(h, { onPress: AppMessage.PressedHideKeyboard(), props: { pressedStyle } })
    .key('pictures')
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', `${counted(attached.length, 'picture', 'pictures')} attached. Show`)
    .style({ minHeight: 44, justifyContent: 'center', marginRight: 10 })
    .children(
      h.text
        .style({
          fontSize: 13,
          fontWeight: '600',
          color: palette.muted,
          backgroundColor: palette.sunken,
          borderRadius: 8,
          overflow: 'hidden',
          paddingVertical: 4,
          paddingHorizontal: 8,
        })
        .children(counted(attached.length, 'picture', 'pictures')),
    )
