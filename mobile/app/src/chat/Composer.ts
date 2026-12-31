import { Keyboard, Modal, Pressable } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Command from '@effect/ui/Command'
import * as Renderer from '@effect/ui/Renderer'
import { chatDraftSendable } from 'attn-phone-core/chat/draft'
import type { ComposerAction } from 'attn-phone-core/chat/items'
import type { ChatState } from 'attn-phone-core/chat/rows.generated'
import { counted } from 'attn-phone-core/chat/words'
import { Effect, Option } from 'effect'
import { isChatDraftUploading } from '../attachments'
import { activePendingPictures, activePictureOrder, fieldWords } from '../chatDrafts'
import { AppMessage, type ChatDraft, type OpenSession } from '../model'
import { readable, type ChatPalette, type H } from '../ui'
import { Icon, Spinner } from './Marks'
import { DraftPictures, DraftPicturesTile, type PictureStates } from './Pictures'

const Field = Native.ref('MessageField')

const ShowStart = Command.make('attn/ShowStart', { args: {} }, () =>
  Effect.flatMap(
    Renderer.Refs.use((refs) => refs.lookup(Field)),
    (field) =>
      Native.Host.useSync((host) => {
        if (Option.isSome(field)) Native.setSelection(host, field.value, 0)
      }),
  ),
)
export const showStart = ShowStart.make().pipe(Command.asNoop)

const nextFrame = Effect.callback<void>((resume) => {
  if (typeof requestAnimationFrame !== 'function') return resume(Effect.void)
  const frame = requestAnimationFrame(() => resume(Effect.void))
  return Effect.sync(() => cancelAnimationFrame(frame))
})

const ShowCaret = Command.make('attn/ShowCaret', { args: {} }, () =>
  Effect.gen(function* () {
    const device = yield* Native.Device
    if (device.os !== 'ios') return
    yield* nextFrame
    const field = yield* Renderer.Refs.use((refs) => refs.lookup(Field))
    if (Option.isNone(field)) return
    const typing = (yield* Keyboard.get) !== undefined
    const host = yield* Native.Host
    if (typing) host.focus(field.value)
    else Native.setSelection(host, field.value, String(field.value.props.text ?? '').length)
  }),
)
export const showCaret = ShowCaret.make().pipe(Command.asNoop)

const Returned = (h: H, palette: ChatPalette, draft: ChatDraft) =>
  h.view
    .key('returned')
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      justifyContent: 'space-between',
      gap: 6,
      minHeight: 44,
      paddingHorizontal: 8,
    })
    .children(
      h.text
        .prop('accessibilityLiveRegion', 'polite')
        .style({ flexShrink: 1, fontSize: 13, lineHeight: 17, color: palette.muted })
        .children(`${counted(draft.returned, 'message', 'messages')} back in your draft`),
      draft.text === ''
        ? null
        : Pressable(h, { onPress: AppMessage.PressedShowStart(), props: { pressedStyle: { opacity: 0.6 } } })
            .prop('accessibilityRole', 'button')
            .prop('accessibilityLabel', 'Show start')
            .style({ minHeight: 44, paddingHorizontal: 4, justifyContent: 'center' })
            .children(
              h.text
                .style({ fontSize: 14, lineHeight: 18, fontWeight: '600', color: palette.accent })
                .children('Show start'),
            ),
    )

export const Composer = (
  h: H,
  palette: ChatPalette,
  open: OpenSession,
  draft: ChatDraft,
  options: {
    /** The name of the bot whose chat it is, or null in any other chat. */
    readonly bot: string | null
    readonly action: ComposerAction
    /** What stands over the field while the user looks at another place, and whether a message can follow it. */
    readonly place: { readonly panel: any; readonly goesOn: boolean } | undefined
    readonly live: boolean
    /** The button that names the chat's model, or null when its home cannot change it. */
    readonly model: any
    readonly canAttach: boolean
    readonly stops: boolean
    readonly stopping?: boolean
    readonly hidden: boolean
    readonly latest: number | null
    readonly fits: { readonly height: number; readonly tray: boolean }
    readonly pictures: PictureStates
  },
) => {
  const { action, place } = options
  const words = fieldWords(draft)
  const activePending = activePendingPictures(draft)
  const activeOrder = activePictureOrder(draft)
  const activeFiles = draft.look?.edits ? draft.files.filter((file) => file.status !== 'ready') : draft.files
  const branches = place !== undefined && action !== 'Stop'
  const uploading = isChatDraftUploading({ pendingPictures: activePending, files: activeFiles })
  const sendable = chatDraftSendable(words, activeFiles, activePending)
  const enabled =
    options.live &&
    (action === 'Stop'
      ? options.stops
      : draft.sending === null && draft.look?.summary?._tag !== 'Coming' && sendable)
  const submit = (afterTurn: boolean) => () =>
    AppMessage.SubmittedChatDraft({
      ...open,
      requestId: crypto.randomUUID(),
      afterTurn,
      latest: options.latest,
    })
  const holds = action === 'Steer'
  const stopping = action === 'Stop' && options.stopping === true
  const button = Pressable(h, {
    onPress: action === 'Stop' ? AppMessage.PressedStopChat() : submit(false),
    onLongPress: holds ? submit(true) : undefined,
    props: { disabled: !enabled, pressedStyle: { opacity: 0.7 } },
  })
    .key(action)
    .prop('accessible', true)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', stopping ? 'Stopping' : action)
    .prop('accessibilityState', { disabled: !enabled, busy: uploading || stopping })
    .style({ width: 44, height: 44, alignItems: 'center', justifyContent: 'center' })
    .children(
      h.view
        .style({
          width: 36,
          height: 36,
          borderRadius: 18,
          alignItems: 'center',
          justifyContent: 'center',
          backgroundColor: action === 'Stop' ? palette.text : branches ? palette.way : palette.accent,
          opacity: enabled ? 1 : 0.35,
        })
        .children(
          action === 'Stop'
            ? stopping
              ? Spinner(h, { line: palette.muted, working: palette.page }, 16)
              : h.view.style({ width: 14, height: 14, borderRadius: 3, backgroundColor: palette.page })
            : Icon(
                h,
                action === 'Send' ? 'send' : action === 'Steer' ? 'steer' : 'queue',
                20,
                branches ? palette.onWay : palette.onAccent,
              ),
        ),
    )
  const pictureCount = words.pictures.length + activePending.length
  const fileCount = activeFiles.length
  const attached = pictureCount + fileCount > 0
  const showAttach = options.canAttach && place?.goesOn !== false
  const attachButton = showAttach
    ? Pressable(h, {
        onPress: AppMessage.OpenedAttachSheet({ target: { kind: 'chat', ...open } }),
        props: { disabled: draft.sending !== null, pressedStyle: { opacity: 0.6 } },
      })
        .key('attach')
        .prop('testID', 'chat-attach')
        .prop('accessible', true)
        .prop('accessibilityRole', 'button')
        .prop('accessibilityLabel', 'Attach')
        .prop('accessibilityState', { disabled: draft.sending !== null })
        .style({
          width: 44,
          height: 44,
          alignItems: 'center',
          justifyContent: 'center',
          opacity: draft.sending !== null ? 0.35 : 1,
        })
        .children(Icon(h, 'attach', 20, palette.muted))
    : null
  const messageField = h.input
    .key('message')
    .ref(Field)
    .value(words.text)
    .placeholder(`Message ${options.bot ?? 'the chat'}`)
    .prop('multiline', true)
    .prop('accessibilityLabel', 'Message')
    .prop('placeholderTextColor', palette.muted)
    .style({
      ...(options.model === null
        ? { minHeight: 44, paddingVertical: 11 }
        : { minHeight: 34, paddingTop: 10, paddingBottom: 2 }),
      maxHeight: options.fits.height,
      paddingHorizontal: 0,
      fontSize: 16,
      lineHeight: 22,
      color: palette.text,
    })
    .on('input', ({ value }) => AppMessage.ChangedChatDraft({ ...open, value }))
  const tile =
    attached && place?.goesOn !== false && !options.fits.tray
      ? DraftPicturesTile(h, palette, { pictures: pictureCount, files: fileCount })
      : null
  const wordsView = h.view
    .key('words')
    .style(options.model === null ? { flex: 1 } : { paddingHorizontal: 14 })
    .children(
      attached && place?.goesOn !== false && options.fits.tray
        ? DraftPictures(
            h,
            palette,
            open,
            options.pictures,
            words.pictures,
            activePending,
            activeFiles,
            draft.phoneUploads,
            activeOrder,
          ).key('pictures')
        : null,
      place?.goesOn === false
        ? null
        : draft.putAhead === null || draft.look?.edits
          ? messageField
          : messageField.on('selectionChange', ({ selection }) =>
              AppMessage.SelectedInChatDraft({
                ...open,
                start: selection.start,
                end: selection.end,
              }),
            ),
    )
  const sendButton =
    holds && enabled
      ? button
          .prop('accessibilityActions', [{ name: 'longpress', label: 'Queue' }])
          .on('accessibilityAction', submit(true))
      : button
  return h.view
    .key('composer')
    .style({
      paddingHorizontal: 12,
      paddingTop: 6,
      paddingBottom: 10,
      display: options.hidden ? 'none' : 'flex',
    })
    .children(
      draft.returned > 0 && !draft.look?.edits ? Returned(h, palette, draft) : null,
      h.view
        .key('frame')
        .style({
          ...readable,
          borderWidth: 1,
          borderColor: place ? palette.way : palette.line,
          borderRadius: place ? 20 : options.model === null ? 25 : 22,
          backgroundColor: palette.surface,
        })
        .children(
          (place?.panel ?? null) as any,
          place?.goesOn === false && action !== 'Stop'
            ? null
            : options.model === null
              ? h.view
                  .key('field')
                  .style({
                    flexDirection: 'row',
                    alignItems: 'flex-end',
                    minHeight: 50,
                    paddingVertical: 2,
                    paddingLeft: showAttach ? 4 : 16,
                    paddingRight: 2,
                  })
                  .children(attachButton, tile, wordsView, sendButton)
              : h.view.key('rows').children(
                  wordsView,
                  h.view
                    .key('controls')
                    .style({
                      flexDirection: 'row',
                      alignItems: 'center',
                      minHeight: 44,
                      paddingLeft: showAttach ? 2 : 12,
                      paddingRight: 1,
                    })
                    .children(
                      attachButton,
                      tile,
                      h.view
                        .key('between')
                        .style({ flex: 1, flexDirection: 'row' })
                        .children(place?.goesOn === false ? null : options.model),
                      sendButton,
                    ),
                ),
        ),
    )
}

const shortWords = (text: string): string => {
  const line = text.trim().replace(/\s+/g, ' ')
  return line.length > 40 ? `${line.slice(0, 40).trimEnd()}…` : line
}

export const draftNote = ({ sending }: ChatDraft, homeName: string): string => {
  if (!sending?.unconfirmed) return ''
  const what = sending.text.trim() === '' ? 'Your message' : `“${shortWords(sending.text)}”`
  return `${what} is not confirmed yet. It is sent again once ${homeName} is back.`
}

const stopSaid = (title: string, inbox: NonNullable<ChatState['inbox']>): string => {
  const returning = inbox.filter(({ author }) => author?.id !== 'attn').length
  if (returning === 0) return `“${title}” stops where it is.`
  return returning === 1
    ? 'Your queued message returns to the message field.'
    : `Your ${returning} queued messages return to the message field.`
}

export const StopDialog = (
  h: H,
  palette: ChatPalette,
  title: string,
  inbox: NonNullable<ChatState['inbox']>,
) => {
  const button = (label: string, onPress: AppMessage | (() => AppMessage), stops: boolean) =>
    Pressable(h, { onPress, props: { pressedStyle: { opacity: 0.7 } } })
      .prop('accessibilityRole', 'button')
      .prop('accessibilityLabel', label)
      .style({
        flex: 1,
        minHeight: 44,
        borderRadius: 13,
        borderWidth: 1,
        borderColor: stops ? palette.error : palette.line,
        backgroundColor: stops ? palette.error : palette.sunken,
        alignItems: 'center',
        justifyContent: 'center',
        paddingVertical: 4,
        paddingHorizontal: 10,
      })
      .children(
        h.text
          .style({
            fontSize: 15,
            fontWeight: '600',
            textAlign: 'center',
            color: stops ? palette.page : palette.text,
          })
          .children(label),
      )
  return Modal(h, {
    onRequestClose: AppMessage.PressedKeepWorking(),
    animationType: 'fade',
    transparent: true,
  }).children(
    h.view
      .style({
        flex: 1,
        alignItems: 'center',
        justifyContent: 'center',
        padding: 24,
        backgroundColor: palette.shade,
      })
      .children(
        h.view
          .prop('testID', 'chat-stop')
          .prop('accessibilityViewIsModal', true)
          .style({
            width: '100%',
            maxWidth: 320,
            borderRadius: 22,
            padding: 20,
            backgroundColor: palette.surface,
          })
          .children(
            h.text
              .prop('accessibilityRole', 'header')
              .style({ fontSize: 18, fontWeight: '700', color: palette.text, marginBottom: 6 })
              .children('Stop this turn?'),
            h.text
              .style({ fontSize: 15, lineHeight: 21, color: palette.muted, marginBottom: 16 })
              .children(stopSaid(title, inbox)),
            h.view.style({ flexDirection: 'row', gap: 8 }).children(
              button('Keep working', AppMessage.PressedKeepWorking(), false),
              button('Stop', () => AppMessage.PressedConfirmStop({ requestId: crypto.randomUUID() }), true),
            ),
          ),
      ),
  )
}
