import { Modal, Pressable, SafeArea } from '@effect/ui-native/kit'
import { parsedMarkdown, textOf } from 'attn-phone-core/asks/markdown'
import { clockTime, counted, dayName, sameDay } from 'attn-phone-core/chat/words'
import type { Nodes } from 'mdast'
import { Icon } from './chat/Marks'
import { commentsApiOf, emptyComment, fileKey, fileWord, named, takesComments } from './fileComments'
import { Markdown, type MarkdownContext } from './Markdown'
import { AppMessage, type FileComments, type FileNamed, type OwnerModel, type Passage } from './model'
import { paletteOf } from './Page'
import { ReferenceOverlay } from './ReferenceOverlay'
import { Alert, QuietButton, chatDark, chatLight, type H, type Palette } from './ui'

const wordsIn = (node: Nodes): string => {
  switch (node.type) {
    case 'root':
    case 'list':
    case 'listItem':
    case 'blockquote':
      return node.children.map(wordsIn).join(' ')
    case 'table':
      return node.children.map(wordsIn).join(' · ')
    case 'tableRow':
      return node.children.map(textOf).join(', ')
    default:
      return textOf(node)
  }
}

export const passageWords = (markdown: string) =>
  wordsIn(parsedMarkdown(markdown).root).replace(/\s+/g, ' ').trim()

const shortText = (text: string) => {
  const line = text.replace(/\s+/g, ' ').trim()
  return line.length > 80 ? `${line.slice(0, 80).trimEnd()}…` : line
}

const small = (palette: Palette) => ({ fontSize: 13, lineHeight: 18, color: palette.muted })

const Failure = (h: H, palette: Palette, id: string, text: string, refusal: string) =>
  h.view
    .key(id)
    .prop('testID', 'comment-refused')
    .style({ gap: 6 })
    .children(
      Alert(h, palette, `Not sent: ${refusal}`),
      h.text
        .prop('selectable', true)
        .prop('numberOfLines', 6)
        .style({ fontSize: 14, lineHeight: 19, color: palette.text })
        .children(text),
      h.view
        .style({ flexDirection: 'row', gap: 20 })
        .children(
          QuietButton(h, palette, 'Send again', AppMessage.PressedRetryComment({ id })),
          QuietButton(h, palette, 'Discard', AppMessage.PressedDiscardComment({ id })),
        ),
    )

const Chosen = (h: H, palette: Palette, file: FileNamed, passage: Passage) =>
  h.view
    .key('passage')
    .prop('testID', 'comment-passage')
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      paddingLeft: 10,
      borderLeftWidth: 3,
      borderLeftColor: palette.accent,
    })
    .children(
      h.text
        .prop('numberOfLines', 2)
        .style({ flex: 1, fontSize: 14, lineHeight: 19, color: palette.text })
        .children(shortText(passageWords(passage.text))),
      Pressable(h, {
        onPress: AppMessage.ChosePassage({ file, passage: null }),
        props: { pressedStyle: { opacity: 0.5 } },
      })
        .prop('accessible', true)
        .prop('accessibilityRole', 'button')
        .prop('accessibilityLabel', `Comment on the whole ${fileWord(file)}`)
        .style({ width: 44, height: 44, alignItems: 'center', justifyContent: 'center' })
        .children(Icon(h, 'close', 18, palette.muted)),
    )

const goesTo = (comments: FileComments | null) =>
  comments === null || comments.goesTo.length === 0 ? '' : `To ${named(comments.goesTo)}`

/**
 * The field at the bottom of a file, which comments on the file or on the passage that the person chose. A file that did
 * not open has no field, only the comments that its home refused.
 */
export const CommentBar = (
  h: H,
  owner: OwnerModel,
  file: FileNamed,
  comments: FileComments | null,
  isOpen: boolean,
) => {
  const palette = paletteOf(owner)
  const chat = owner.dark ? chatDark : chatLight
  const home = owner.homes.find(({ pairing }) => pairing.id === file.pairingId)
  if (home === undefined) return null
  const { homeName } = home.pairing
  const frame = h.view.key('comment-bar').prop('testID', 'comment-bar').style({
    gap: 8,
    paddingHorizontal: 16,
    paddingTop: 8,
    paddingBottom: 10,
    borderTopWidth: 1,
    borderTopColor: palette.line,
    backgroundColor: palette.page,
  })
  const key = fileKey(file)
  const kept = owner.comments.filter((comment) => fileKey(comment.file) === key)
  const refused = kept
    .filter(({ refusal }) => refusal !== '')
    .map((comment) => Failure(h, palette, comment.id, comment.text, comment.refusal))
  if (!isOpen) return refused.length === 0 ? null : frame.children(...refused)
  if (home.api > 0 && home.api < commentsApiOf(file))
    return frame.children(
      h.text
        .key('old-home')
        .style(small(palette))
        .children(
          `attn on ${homeName} is too old to take comments ${file.notebook === undefined ? 'on a session’s files ' : ''}from a phone. Update it to the latest attn.`,
        ),
    )
  const { text, passage } = owner.commentDrafts[key] ?? emptyComment
  const waiting = kept.filter(({ refusal }) => refusal === '')
  const said = owner.commentAnswers[key]?.said ?? ''
  const noReceiver = comments?.noReceiver ?? ''
  const enabled = text.trim() !== '' && noReceiver === ''
  const threads = comments?.threads.length ?? 0
  const to = goesTo(comments)
  return frame.children(
    ...refused,
    waiting.length === 0
      ? null
      : h.text
          .key('waiting')
          .prop('testID', 'comment-waiting')
          .style(small(palette))
          .children(
            home.status === 'online'
              ? 'Sending…'
              : waiting.some(({ id }) => owner.unstoredComments.includes(id))
                ? `This phone could not store your comment. Keep attn open until ${homeName} is back, or the comment is lost.`
                : waiting.length === 1
                  ? `“${shortText(waiting[0]!.text)}” is kept on this phone. It is sent when ${homeName} is back.`
                  : `${waiting.length} comments are kept on this phone. They are sent when ${homeName} is back.`,
          ),
    said === ''
      ? null
      : h.text
          .key('said')
          .prop('testID', 'comment-said')
          .prop('accessibilityLiveRegion', 'polite')
          .style({ ...small(palette), color: palette.text })
          .children(said),
    comments === null || comments.error === ''
      ? null
      : h.text
          .key('unread')
          .style(small(palette))
          .children(`The comments on this ${fileWord(file)} could not be read: ${comments.error}`),
    noReceiver === '' ? null : h.view.key('no-receiver').children(Alert(h, palette, noReceiver)),
    to === '' && threads === 0
      ? null
      : h.view
          .key('about')
          .style({
            flexDirection: 'row',
            flexWrap: 'wrap',
            justifyContent: 'space-between',
            alignItems: 'center',
            columnGap: 12,
          })
          .children(
            h.text.key('to').prop('testID', 'comment-to').style(small(palette)).children(to),
            threads === 0
              ? null
              : QuietButton(
                  h,
                  palette,
                  counted(threads, 'comment', 'comments'),
                  AppMessage.PressedComments(),
                ).key('read'),
          ),
    passage === null ? null : Chosen(h, palette, file, passage),
    h.view
      .key('field')
      .style({
        flexDirection: 'row',
        alignItems: 'flex-end',
        minHeight: 48,
        paddingLeft: 16,
        paddingRight: 2,
        paddingVertical: 1,
        borderWidth: 1,
        borderColor: palette.line,
        borderRadius: 24,
        backgroundColor: palette.surface,
      })
      .children(
        h.input
          .key('comment')
          .value(text)
          .placeholder(
            passage === null ? `Comment on the whole ${fileWord(file)}` : 'Comment on this passage',
          )
          .prop('multiline', true)
          .prop('accessibilityLabel', 'Comment')
          .prop('placeholderTextColor', palette.muted)
          .style({
            flex: 1,
            minHeight: 44,
            maxHeight: 132,
            paddingVertical: 11,
            paddingHorizontal: 0,
            fontSize: 16,
            lineHeight: 22,
            color: palette.text,
          })
          .on('input', ({ value }) => AppMessage.ChangedComment({ file, value })),
        Pressable(h, {
          onPress: () => AppMessage.SubmittedComment({ file, id: crypto.randomUUID() }),
          props: { disabled: !enabled, pressedStyle: { opacity: 0.7 } },
        })
          .key('send')
          .prop('accessible', true)
          .prop('accessibilityRole', 'button')
          .prop('accessibilityLabel', 'Send comment')
          .prop('accessibilityState', { disabled: !enabled })
          .style({ width: 44, height: 44, alignItems: 'center', justifyContent: 'center' })
          .children(
            h.view
              .style({
                width: 36,
                height: 36,
                borderRadius: 18,
                alignItems: 'center',
                justifyContent: 'center',
                backgroundColor: palette.accent,
                opacity: enabled ? 1 : 0.35,
              })
              .children(Icon(h, 'send', 20, chat.onAccent)),
          ),
      ),
  )
}

const when = (at: number, now: number) =>
  sameDay(at, now) ? clockTime(at) : `${dayName(at, now)}, ${clockTime(at)}`

export const CommentSheet = (h: H, owner: OwnerModel, comments: FileComments, context: MarkdownContext) => {
  const palette = paletteOf(owner)
  const shade = (owner.dark ? chatDark : chatLight).shade
  const menuOpen = owner.reference?.shown === 'menu'
  return Modal(h, {
    onRequestClose: menuOpen ? AppMessage.ClosedReferenceMenu() : AppMessage.PressedCloseComments(),
    animationType: 'fade',
    transparent: true,
  }).children(
    h.view.style({ flex: 1, backgroundColor: shade }).children(
      h.view.key('under').style({
        position: 'absolute',
        left: 0,
        right: 0,
        bottom: 0,
        height: 80,
        backgroundColor: palette.page,
      }),
      SafeArea(h)
        .key('safe')
        .prop('importantForAccessibility', menuOpen ? 'no-hide-descendants' : 'auto')
        .style({ flex: 1 })
        .children(
          h.view
            .prop('testID', 'comments')
            .prop('accessibilityViewIsModal', true)
            .style({
              flex: 1,
              marginTop: 10,
              backgroundColor: palette.page,
              borderTopLeftRadius: 18,
              borderTopRightRadius: 18,
              overflow: 'hidden',
            })
            .children(
              h.view
                .key('head')
                .style({
                  flexDirection: 'row',
                  alignItems: 'center',
                  paddingLeft: 18,
                  paddingRight: 6,
                  paddingVertical: 4,
                  borderBottomWidth: 1,
                  borderBottomColor: palette.line,
                })
                .children(
                  h.text
                    .prop('accessibilityRole', 'header')
                    .style({ flex: 1, fontSize: 17, fontWeight: '600', color: palette.text })
                    .children(counted(comments.threads.length, 'comment', 'comments')),
                  Pressable(h, {
                    onPress: AppMessage.PressedCloseComments(),
                    props: { pressedStyle: { opacity: 0.5 } },
                  })
                    .prop('accessible', true)
                    .prop('accessibilityRole', 'button')
                    .prop('accessibilityLabel', 'Close')
                    .style({ width: 44, height: 44, alignItems: 'center', justifyContent: 'center' })
                    .children(Icon(h, 'close', 20, palette.text)),
                ),
              h.scroll
                .key('threads')
                .style({ flex: 1 })
                .prop('contentContainerStyle', { padding: 16, gap: 12 })
                .children(
                  ...[...comments.threads].reverse().map((thread) =>
                    h.view
                      .key(thread.id)
                      .prop('testID', 'comment-thread')
                      .style({ gap: 10, padding: 14, borderRadius: 12, backgroundColor: palette.surface })
                      .children(
                        thread.quote === ''
                          ? null
                          : h.text
                              .key('quote')
                              .prop('numberOfLines', 4)
                              .style({
                                fontSize: 14,
                                lineHeight: 19,
                                color: palette.muted,
                                borderLeftWidth: 3,
                                borderLeftColor: palette.line,
                                paddingLeft: 10,
                              })
                              .children(passageWords(thread.quote)),
                        thread.isPassageGone
                          ? h.text
                              .key('gone')
                              .style(small(palette))
                              .children('This passage is no longer in the text.')
                          : null,
                        ...thread.messages.map((message) =>
                          h.view
                            .key(message.id)
                            .style({ gap: 3 })
                            .children(
                              h.text
                                .style({ fontSize: 13, fontWeight: '600', color: palette.muted })
                                .children(
                                  `${message.isUser ? 'You' : message.by || 'An agent'} · ${when(message.at, owner.now)}`,
                                ),
                              Markdown(h, context, message.text),
                            ),
                        ),
                        thread.isResolved
                          ? h.text.key('resolved').style(small(palette)).children('Resolved')
                          : null,
                      ),
                  ),
                ),
            ),
        ),
      ReferenceOverlay(h, {
        key: 'reference',
        props: { menuOpen },
        onEmit: () => AppMessage.PressedCloseComments(),
      }),
    ),
  )
}

/** The comments that did not reach their home yet, for a screen that does not show the file. */
export const UnsentComments = (
  h: H,
  owner: OwnerModel,
  palette: Palette,
  homes: OwnerModel['homes'],
  isShown: (file: FileNamed) => boolean,
) => {
  const unsent = homes.flatMap((home) =>
    owner.comments
      .filter(
        ({ file, refusal }) =>
          file.pairingId === home.pairing.id &&
          isShown(file) &&
          (refusal !== '' || !takesComments(home, file)),
      )
      .map((comment) => ({ ...comment, homeName: home.pairing.homeName })),
  )
  return unsent.length === 0
    ? null
    : h.view
        .key('unsent')
        .style({ gap: 10 })
        .children(
          ...unsent.map(({ id, file, refusal, homeName }) => {
            const name = file.target.slice(file.target.lastIndexOf('/') + 1).replace(/\.(md|attndoc)$/i, '')
            return Pressable(h, {
              onPress: AppMessage.PressedFile(file),
              props: { pressedStyle: { opacity: 0.5 } },
            })
              .key(id)
              .prop('testID', 'unsent-comment')
              .prop('accessibilityRole', 'button')
              .children(
                h.text
                  .style({ ...small(palette), color: refusal === '' ? palette.muted : palette.error })
                  .children(
                    refusal === ''
                      ? `A comment on ${name} is sent when ${homeName} is back.`
                      : `A comment on ${name} was not sent. Open the ${fileWord(file)} to send it again.`,
                  ),
              )
          }),
        )
}
