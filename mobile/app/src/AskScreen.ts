import { Image, Pressable } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Command from '@effect/ui/Command'
import {
  activeAskAttachments,
  activeQuestions,
  answersInOneTap,
  draftDismisses,
  draftSendable,
  emptyAnswer,
  numberHint,
  recommendedAnswers,
  holdsProposal,
  proposalSaid,
  replacedAnswer,
  takenProposal,
  validateNumber,
  type Answer,
  type AskAttachment,
  type Proposal,
  type Draft,
  type PhoneAsk,
  type Question,
  type RepliedAnswer,
  askKey,
} from 'attn-phone-core/asks/ask'
import {
  commandBlockIndexes,
  linkedSurfaces,
  parsedMarkdown,
  plainInline,
  redundantTitle,
} from 'attn-phone-core/asks/markdown'
import { createSeedMentionIndex } from 'attn-phone-core/asks/seedMentions'
import { homeAskMentionsApi } from 'attn-phone-core/link'
import type { Pairing } from 'attn-phone-core/pairing'
import { Effect, Schema } from 'effect'
import {
  InlineMarkdown,
  Markdown,
  plainContext,
  pressLink,
  type ImageShown,
  type MarkdownContext,
  type NumberCommand,
} from './Markdown'
import { mentionedIn, mentionsShown } from './mentions'
import {
  AppMessage,
  Copied,
  SeedMention,
  Zoom,
  isOwnerMessage,
  type GalleryPicture,
  type OwnerModel,
} from './model'
import {
  Owner,
  answeringOf,
  askMarkdowns,
  askRowOf,
  draftOf,
  imageKey,
  replyFailure,
  unsentIn,
} from './Owner'
import {
  Page,
  PushNotes,
  ZoomView,
  carries,
  diagramShown,
  pageScroll,
  paletteOf,
  zoomAfter,
  zoomWidths,
} from './Page'
import { keepsPlace } from './readingPlace'
import {
  AppRoute,
  askInChat,
  mounted,
  navigationOf,
  openArtifact,
  opensBeside,
  replacedBy,
  showRoot,
  type ListPlace,
} from './routes'
import { artifactLink } from './artifactPage'
import { ReadUploadGallery, type GallerySource } from './attachments'
import { cardSpace } from './chat/Card'
import { Icon, Spinner } from './chat/Marks'
import { sizeText } from './FileScreen'
import { Surface } from './Surface'
import { Phone } from './Phone'
import {
  Alert,
  Chevron,
  Field,
  Line,
  Main,
  PrimaryButton,
  QuietButton,
  Row,
  Side,
  Title,
  waitedFor,
  where,
  type H,
  type Palette,
} from './ui'

export type AskRow = {
  readonly key: string
  readonly ask: PhoneAsk
  readonly pairing: Pairing
  readonly from: string
  /** The bot's chat that holds the card of this ask. */
  readonly botChat: string | null
  readonly live: boolean
  readonly toChief: boolean
  readonly dismisses: boolean
  readonly canAttach: boolean
}

export type OpenAsk = {
  readonly row: AskRow | undefined
  readonly draft: Draft
  readonly sending: boolean
  readonly error: string
  readonly attachError?: string
  readonly followsOpen: boolean
  /** Whether the user asked for the fields of a question that a card shows by its choices alone. */
  readonly ownWords: boolean
  /** The titles of the linked surfaces that hold answers the person has not sent. */
  readonly unsent: ReadonlyArray<string>
  readonly offered?: { readonly question: string; readonly proposal: Proposal } | null
}

const proposedLabel = 'Proposed by the page'

const Proposed = (
  h: H,
  palette: Palette,
  asked: Asked,
  question: Question,
  answer: Answer,
  offered: OpenAsk['offered'],
) => {
  const proposal = offered?.question === question.key ? offered.proposal : null
  if (proposal !== null && !holdsProposal(answer, proposal))
    return QuietButton(
      h,
      palette,
      `The page proposes ${proposalSaid(proposal)}: take it`,
      AppMessage.TookProposal({ ...asked, key: question.key, proposal }),
    ).prop('testID', 'ask-proposal')
  const written = question.kind === 'text' || question.kind === 'number'
  const mine = replacedAnswer(answer)
  if (mine === null && !(takenProposal(answer) !== null && written)) return null
  return h.view.children(
    takenProposal(answer) !== null && written
      ? h.text
          .prop('testID', 'ask-proposed')
          .style({ fontSize: 13, fontWeight: '600', color: palette.waiting })
          .children(proposedLabel)
      : null,
    mine === null
      ? null
      : QuietButton(
          h,
          palette,
          `Restore your answer: ${mine}`,
          AppMessage.RestoredAnswer({ ...asked, key: question.key }),
        ).prop('testID', 'ask-restore'),
  )
}

export const AskEntry = (h: H, palette: Palette, row: AskRow, age: string, place: ListPlace) => {
  const press =
    row.botChat === null
      ? AppMessage.PressedAsk({ pairingId: row.pairing.id, askId: row.ask.id })
      : AppMessage.PressedSession({ pairingId: row.pairing.id, sessionId: row.botChat, ask: row.ask.id })
  return Row(h, palette, row.key, press, 'ask-entry', opensBeside(press, place))
    .prop('accessibilityLabel', plainInline(row.ask.subject))
    .children(
      Main(h).children(
        Title(h, palette, row.live ? palette.text : palette.offline, plainInline(row.ask.subject), false),
        Line(h, palette.muted, `${row.from} · ${where(row.pairing)}`),
      ),
      Side(h).children(h.text.style({ fontSize: 12, color: palette.muted }).children(age)),
      Chevron(h, palette),
    )
}

const Muted = (h: H, palette: Palette, text: string) =>
  h.text.style({ fontSize: 14, color: palette.muted }).children(text)

type Asked = { readonly pairingId: string; readonly askId: string }

const pill = { paddingVertical: 9, paddingHorizontal: 16, borderRadius: 20 } as const

const Choices = (
  h: H,
  palette: Palette,
  asked: Asked,
  context: MarkdownContext,
  question: Question,
  answer: Answer,
  oneTap: boolean,
  sending: boolean,
  brief: boolean,
) => {
  const role = question.kind === 'one' ? 'radio' : 'checkbox'
  return h.view
    .prop('accessibilityRole', question.kind === 'one' ? 'radiogroup' : 'none')
    .prop('accessibilityLabel', plainInline(question.prompt))
    .style(brief ? { flexDirection: 'row', flexWrap: 'wrap', gap: 8 } : { gap: 8 })
    .children(
      ...question.choices.map((choice) => {
        const picked = answer.picked.includes(choice.label)
        const recommended = question.recommended === choice.label
        const proposed = takenProposal(answer)?.value === choice.label
        return Pressable(h, {
          onPress: AppMessage.PressedChoice({ ...asked, key: question.key, label: choice.label }),
          props: { disabled: sending, pressedStyle: { opacity: 0.6 } },
        })
          .key(choice.label)
          .prop('testID', 'ask-choice')
          .prop('accessibilityRole', role)
          .prop(
            'accessibilityLabel',
            [plainInline(choice.label), choice.description ? plainInline(choice.description) : '']
              .filter(Boolean)
              .join(', '),
          )
          .prop('accessibilityState', { checked: picked, disabled: sending })
          .style({
            flexDirection: 'row',
            gap: 10,
            borderWidth: 1,
            borderColor: picked ? palette.accent : palette.line,
            backgroundColor: palette.surface,
            ...(brief ? pill : { padding: 12, borderRadius: 10 }),
          })
          .children(
            brief
              ? null
              : h.text
                  .prop('importantForAccessibility', 'no')
                  .style({ fontSize: 16, color: picked ? palette.accent : palette.muted })
                  .children(question.kind === 'one' ? (picked ? '◉' : '○') : picked ? '☑' : '☐'),
            (brief ? h.view.style({ flexShrink: 1 }) : Main(h))
              .style({ gap: 2 })
              .children(
                h.text
                  .style({ fontSize: 15, fontWeight: brief ? '400' : '600', color: palette.text })
                  .children(
                    ...InlineMarkdown(h, context, choice.label, { fontSize: 15 }),
                    proposed
                      ? h.text
                          .prop('testID', 'ask-proposed')
                          .style({ fontSize: 12, fontWeight: '600', color: palette.waiting })
                          .children(`  ${proposedLabel.toLowerCase()}`)
                      : recommended
                        ? h.text
                            .style({ fontSize: 12, fontWeight: '600', color: palette.working })
                            .children('  recommended')
                        : null,
                  ),
                choice.description
                  ? h.text
                      .style({ fontSize: 13, color: palette.muted })
                      .children(...InlineMarkdown(h, context, choice.description, { fontSize: 13 }))
                  : null,
              ),
            !brief && oneTap && picked && sending ? Muted(h, palette, 'Sending…') : null,
          )
      }),
      brief
        ? Pressable(h, {
            onPress: AppMessage.PressedOwnWords(),
            props: { disabled: sending, pressedStyle: { opacity: 0.6 } },
          })
            .key('own words')
            .prop('accessibilityRole', 'button')
            .prop('accessibilityLabel', `Other answer to ${plainInline(question.prompt)}`)
            .style({ borderWidth: 1, borderColor: palette.line, ...pill })
            .children(h.text.style({ fontSize: 15, color: palette.muted }).children('Other…'))
        : Field(h, palette, {
            label: `Other answer to ${plainInline(question.prompt)}`,
            placeholder: 'Other…',
            value: answer.other,
            disabled: sending,
            lines: 1,
            onInput: (value) => AppMessage.UpdatedOther({ ...asked, key: question.key, value }),
          }),
    )
}

const Written = (
  h: H,
  palette: Palette,
  asked: Asked,
  question: Question,
  answer: Answer,
  sending: boolean,
) =>
  h.view.style({ gap: 8 }).children(
    Field(h, palette, {
      label: plainInline(question.prompt),
      placeholder: question.recommended ? `Suggested: ${question.recommended}` : 'Your answer…',
      value: answer.text,
      disabled: sending,
      lines: 3,
      onInput: (value) => AppMessage.UpdatedText({ ...asked, key: question.key, value }),
    }),
    question.recommended && answer.text.trim() === ''
      ? QuietButton(
          h,
          palette,
          'Use the suggestion',
          AppMessage.UpdatedText({ ...asked, key: question.key, value: question.recommended }),
        )
      : null,
  )

const Numeric = (
  h: H,
  palette: Palette,
  asked: Asked,
  question: Question,
  answer: Answer,
  sending: boolean,
) => {
  const error = validateNumber(question, answer.text)
  const hint = numberHint(question)
  const nonNegative =
    question.number?.min !== null && question.number?.min !== undefined && question.number.min >= 0
  const keyboardType = nonNegative && question.number?.integer ? 'number-pad' : 'numbers-and-punctuation'
  return h.view.style({ gap: 8 }).children(
    Field(h, palette, {
      label: plainInline(question.prompt),
      placeholder: question.recommended ? `Suggested: ${question.recommended}` : 'Enter a number',
      value: answer.text,
      disabled: sending,
      lines: 1,
      keyboardType,
      invalid: error !== null,
      onInput: (value) => AppMessage.UpdatedText({ ...asked, key: question.key, value }),
    }),
    hint ? Muted(h, palette, hint).prop('testID', `ask-question-${question.key}-hint`) : null,
    error ? Alert(h, palette, error).prop('testID', `ask-question-${question.key}-error`) : null,
    question.recommended && answer.text.trim() === ''
      ? QuietButton(
          h,
          palette,
          'Use the suggestion',
          AppMessage.UpdatedText({ ...asked, key: question.key, value: question.recommended }),
        )
      : null,
  )
}

const askThumbSide = 72
const askRemoveReach = 10
const askPressed = { opacity: 0.65 }

const AskRemoveBadge = (h: H, palette: Palette, label: string, onPress: AppMessage, disabled: boolean) =>
  Pressable(h, { onPress, props: { disabled, pressedStyle: askPressed } })
    .prop('accessible', true)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .prop('accessibilityState', { disabled })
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
    )

const AskAttachButton = (
  h: H,
  palette: Palette,
  label: string,
  testID: string,
  onPress: AppMessage,
  disabled: boolean,
) =>
  Pressable(h, { onPress, props: { disabled, pressedStyle: askPressed } })
    .key(testID)
    .prop('testID', testID)
    .prop('accessible', true)
    .prop('accessibilityRole', 'button')
    .prop('accessibilityLabel', label)
    .prop('accessibilityState', { disabled })
    .style({
      flexDirection: 'row',
      alignItems: 'center',
      gap: 6,
      alignSelf: 'flex-start',
      minHeight: 44,
      paddingHorizontal: 14,
      borderRadius: 10,
      borderWidth: 1,
      borderColor: palette.line,
      backgroundColor: palette.surface,
      opacity: disabled ? 0.5 : 1,
    })
    .children(
      Icon(h, 'attach', 16, palette.accent),
      h.text.style({ fontSize: 14, fontWeight: '600', color: palette.accent }).children('Attach'),
    )

const AskAttachmentStrip = (
  h: H,
  palette: Palette,
  asked: Asked,
  questionKey: string | null,
  items: ReadonlyArray<AskAttachment>,
  sending: boolean,
) => {
  if (items.length === 0) return null
  const failedError = items.find((item) => item.status === 'failed' && item.error)?.error ?? null
  return h.view
    .key(`attachments/${questionKey ?? 'note'}`)
    .style({ gap: 6 })
    .children(
      h.scroll
        .prop('horizontal', true)
        .prop('showsHorizontalScrollIndicator', false)
        .prop('keyboardShouldPersistTaps', 'handled')
        .prop('accessibilityRole', 'list')
        .prop('accessibilityLabel', 'Attachments')
        .style({ flexGrow: 0 })
        .children(
          ...items.map((item) => {
            const uploading = item.status === 'uploading'
            const failed = item.status === 'failed'
            if (item.isImage) {
              return h.view
                .key(item.id)
                .prop('testID', 'ask-attachment-image')
                .style({
                  width: askThumbSide + askRemoveReach,
                  height: askThumbSide + askRemoveReach,
                  paddingTop: askRemoveReach,
                })
                .children(
                  Pressable(h, {
                    onPress: AppMessage.PressedAskAttachmentImage({ ...asked, questionKey, id: item.id }),
                    props: { pressedStyle: askPressed },
                  })
                    .prop('accessible', true)
                    .prop('accessibilityRole', 'imagebutton')
                    .prop('accessibilityLabel', item.name)
                    .style({
                      width: askThumbSide,
                      height: askThumbSide,
                      borderRadius: 10,
                      borderWidth: 1,
                      borderColor: failed ? palette.error : palette.line,
                      backgroundColor: palette.page,
                      overflow: 'hidden',
                      alignItems: 'center',
                      justifyContent: 'center',
                    })
                    .children(
                      Image(h, { source: { uri: item.localUri }, resizeMethod: 'resize' })
                        .prop('accessible', false)
                        .style({ width: '100%', height: '100%', resizeMode: 'cover' }),
                    ),
                  uploading
                    ? h.view
                        .prop('pointerEvents', 'none')
                        .style({
                          position: 'absolute',
                          top: askRemoveReach,
                          left: 0,
                          width: askThumbSide,
                          height: askThumbSide,
                          borderRadius: 10,
                          backgroundColor: 'rgba(0, 0, 0, 0.48)',
                          alignItems: 'center',
                          justifyContent: 'center',
                          gap: 4,
                        })
                        .children(
                          Spinner(h, palette, 14),
                          h.text
                            .style({
                              fontSize: 11,
                              fontWeight: '600',
                              color: '#ffffff',
                              fontVariant: ['tabular-nums'],
                            })
                            .children(`${Math.round(item.progress * 100)}%`),
                        )
                    : null,
                  failed
                    ? Pressable(h, {
                        onPress: AppMessage.RetriedAskAttachment({ ...asked, questionKey, id: item.id }),
                        props: { disabled: sending, pressedStyle: askPressed },
                      })
                        .prop('accessible', true)
                        .prop('accessibilityRole', 'button')
                        .prop('accessibilityLabel', `Retry ${item.name}`)
                        .style({
                          position: 'absolute',
                          top: askRemoveReach,
                          left: 0,
                          width: askThumbSide,
                          height: askThumbSide,
                          borderRadius: 10,
                          backgroundColor: 'rgba(0, 0, 0, 0.62)',
                          alignItems: 'center',
                          justifyContent: 'center',
                          gap: 2,
                        })
                        .children(
                          Icon(h, 'retry', 14, '#ffffff'),
                          h.text
                            .style({ fontSize: 11, fontWeight: '600', color: '#ffffff' })
                            .children('Retry'),
                        )
                    : null,
                  AskRemoveBadge(
                    h,
                    palette,
                    `Remove ${item.name}`,
                    AppMessage.RemovedAskAttachment({ ...asked, questionKey, id: item.id }),
                    sending,
                  ),
                )
            }
            const subtitle = uploading
              ? `Uploading ${Math.round(item.progress * 100)}%`
              : failed
                ? 'Failed · Retry'
                : sizeText(item.size)
            return h.view
              .key(item.id)
              .prop('testID', 'ask-attachment-file')
              .style({
                height: askThumbSide + askRemoveReach,
                paddingTop: askRemoveReach,
                paddingRight: askRemoveReach,
                marginRight: 2,
              })
              .children(
                h.view
                  .style({
                    height: askThumbSide,
                    minWidth: 148,
                    maxWidth: 220,
                    borderRadius: 10,
                    borderWidth: 1,
                    borderColor: failed ? palette.error : palette.line,
                    backgroundColor: palette.page,
                    paddingHorizontal: 10,
                    flexDirection: 'row',
                    alignItems: 'center',
                    gap: 8,
                  })
                  .children(
                    uploading
                      ? Spinner(h, palette, 16)
                      : Icon(h, 'file', 18, failed ? palette.error : palette.muted),
                    h.view.style({ flex: 1, minWidth: 0, gap: 2 }).children(
                      h.text
                        .prop('numberOfLines', 1)
                        .style({ fontSize: 13, fontWeight: '600', color: palette.text })
                        .children(item.name),
                      failed
                        ? Pressable(h, {
                            onPress: AppMessage.RetriedAskAttachment({ ...asked, questionKey, id: item.id }),
                            props: { disabled: sending, pressedStyle: askPressed, hitSlop: 6 },
                          })
                            .prop('accessible', true)
                            .prop('accessibilityRole', 'button')
                            .prop('accessibilityLabel', `Retry ${item.name}`)
                            .children(
                              h.text
                                .style({ fontSize: 12, fontWeight: '600', color: palette.error })
                                .children(subtitle),
                            )
                        : h.text
                            .prop('numberOfLines', 1)
                            .style({ fontSize: 12, color: palette.muted, fontVariant: ['tabular-nums'] })
                            .children(subtitle),
                    ),
                  ),
                AskRemoveBadge(
                  h,
                  palette,
                  `Remove ${item.name}`,
                  AppMessage.RemovedAskAttachment({ ...asked, questionKey, id: item.id }),
                  sending,
                ),
              )
          }),
        ),
      failedError ? Alert(h, palette, failedError) : null,
    )
}

const noteReplyFiles = (reply: NonNullable<PhoneAsk['reply']>): ReadonlyArray<string> => {
  const shown = new Map<string, number>()
  for (const answer of reply.answers) {
    for (const file of answer.files) shown.set(file, (shown.get(file) ?? 0) + 1)
  }
  const remaining: Array<string> = []
  for (const file of reply.files) {
    const count = shown.get(file) ?? 0
    if (count > 0) shown.set(file, count - 1)
    else remaining.push(file)
  }
  return remaining
}

export const askAttachmentGalleryRequest = (
  owner: OwnerModel,
  pairingId: string,
  askId: string,
  questionKey: string | null,
  id: string,
): { readonly sources: ReadonlyArray<GallerySource>; readonly at: number } | null => {
  const draft = draftOf(owner, askKey(pairingId, askId))
  const items = questionKey === null ? draft.attachments : (draft.answers[questionKey]?.attachments ?? [])
  const sources: Array<GallerySource> = []
  let at = -1
  for (const item of items) {
    if (!item.isImage) continue
    const staged = owner.askUploads[item.id]
    if (staged === undefined) continue
    if (item.id === id) at = sources.length
    sources.push({
      kind: 'upload',
      path: staged.path,
      size: staged.size,
      mediaType: staged.mediaType,
      name: item.name,
    })
  }
  return at < 0 ? null : { sources, at }
}

const Replied = (h: H, palette: Palette, answer: RepliedAnswer | undefined) => {
  const shown = [
    ...(answer?.picked ?? []).map(plainInline),
    answer?.other ?? '',
    answer?.text ?? '',
    ...(answer?.files ?? []),
  ]
    .filter(Boolean)
    .join(' · ')
  return h.view
    .style({ gap: 4 })
    .children(
      h.text
        .style({ fontSize: 15, color: shown ? palette.text : palette.muted })
        .children(shown || 'Not answered'),
      answer?.condition ? Muted(h, palette, `Condition: ${answer.condition}`) : null,
    )
}

const clockTime = (at: number, now: number): string => {
  const due = new Date(at)
  const sameDay = due.toDateString() === new Date(now).toDateString()
  return due.toLocaleString([], {
    ...(sameDay ? {} : { weekday: 'short' }),
    hour: 'numeric',
    minute: '2-digit',
  })
}

const QuestionCard = (
  h: H,
  palette: Palette,
  asked: Asked,
  context: MarkdownContext,
  ask: PhoneAsk,
  from: string,
  question: Question,
  index: number | null,
  open: OpenAsk,
  now: number,
  inCard: boolean,
  brief: boolean,
) => {
  const answer = open.draft.answers[question.key] ?? emptyAnswer(question.key)
  const replied = ask.reply?.answers.find((reply) => reply.key === question.key)
  return h.view
    .key(`q/${question.key}`)
    .prop('testID', `ask-question-${question.key}`)
    .style({
      gap: 10,
      ...(inCard ? {} : { padding: 14, borderRadius: 12, backgroundColor: palette.surface }),
    })
    .children(
      h.text
        .style({ fontSize: 16, fontWeight: '600', color: palette.text, lineHeight: 22 })
        .children(
          index === null ? null : h.text.style({ color: palette.muted }).children(`${index}  `),
          ...InlineMarkdown(h, context, question.prompt, { fontSize: 16, lineHeight: 22 }),
        ),
      question.context ? Markdown(h, context, question.context) : null,
      !ask.reply && question.default
        ? h.text
            .prop('testID', 'ask-default-due')
            .style({ fontSize: 13, color: palette.muted })
            .children(
              `No answer by ${clockTime(question.default.dueAt, now)}, and ${from} goes with ${plainInline(question.default.choice)}`,
            )
        : null,
      ask.reply
        ? Replied(h, palette, replied)
        : question.kind === 'text'
          ? Written(h, palette, asked, question, answer, open.sending)
          : question.kind === 'number'
            ? Numeric(h, palette, asked, question, answer, open.sending)
            : question.kind === 'file'
              ? open.row?.canAttach
                ? h.view.style({ gap: 8 }).children(
                    AskAttachmentStrip(h, palette, asked, question.key, answer.attachments, open.sending),
                    AskAttachButton(
                      h,
                      palette,
                      `Attach to ${plainInline(question.prompt)}`,
                      `ask-attach-${question.key}`,
                      AppMessage.OpenedAttachSheet({
                        target: { kind: 'askQuestion', ...asked, questionKey: question.key },
                      }),
                      open.sending,
                    ),
                  )
                : Muted(h, palette, 'Answer this in attn on your computer.').prop(
                    'testID',
                    'ask-file-elsewhere',
                  )
              : question.kind === 'unknown'
                ? Muted(
                    h,
                    palette,
                    'This phone app does not know this kind of question yet; answer it on your computer.',
                  )
                : Choices(
                    h,
                    palette,
                    asked,
                    context,
                    question,
                    answer,
                    answersInOneTap(ask),
                    open.sending,
                    brief,
                  ),
      ask.reply ? null : Proposed(h, palette, asked, question, answer, open.offered),
    )
}

const agoOf = (age: string) => (age === 'now' ? 'just now' : `${age} ago`)

const Follows = (
  h: H,
  palette: Palette,
  context: MarkdownContext,
  re: NonNullable<PhoneAsk['re']>,
  open: boolean,
  now: number,
  age: (since: number, now: number) => string,
) => {
  const answered =
    re.answeredAt === null
      ? 'not answered'
      : `${re.answeredBy ?? 'you'} answered ${agoOf(age(re.answeredAt, now))}`
  const line =
    re.subject === null ? `Follows ${re.askId}` : `Follows ${plainInline(re.subject)} · ${answered}`
  return h.view
    .prop('testID', 'ask-follows')
    .style({ gap: 8 })
    .children(
      re.answer === null
        ? Muted(h, palette, line)
        : Pressable(h, { onPress: AppMessage.PressedFollows(), props: { hitSlop: 8 } })
            .prop('accessibilityRole', 'button')
            .prop('accessibilityState', { expanded: open })
            .children(Muted(h, palette, `${open ? '▾' : '▸'} ${line}`)),
      open && re.answer !== null
        ? h.view
            .style({ borderLeftWidth: 3, borderLeftColor: palette.line, paddingLeft: 10 })
            .children(Markdown(h, context, re.answer))
        : null,
    )
}

export const AskScreen = (
  h: H,
  palette: Palette,
  context: MarkdownContext,
  open: OpenAsk,
  now: number,
  age: (since: number, now: number) => string,
  shows: 'whole ask' | 'questions' | 'card' = 'whole ask',
) => {
  const row = open.row
  if (!row) {
    return h.view
      .style({ gap: 16, paddingTop: 24 })
      .children(
        h.text
          .style({ fontSize: 16, color: palette.text, textAlign: 'center' })
          .children('This ask was withdrawn or closed.'),
        PrimaryButton(h, palette, 'Back to the queue', AppMessage.PressedBack(), false),
      )
  }
  const { ask } = row
  const questions = ask.parts.flatMap(({ question }) => (question ? [question] : []))
  const alone = shows === 'card' && questions.length === 1 ? questions[0]! : null
  const brief =
    shows === 'card' &&
    answersInOneTap(ask) &&
    !open.ownWords &&
    open.unsent.length === 0 &&
    open.draft.note === '' &&
    open.draft.attachments.length === 0 &&
    Object.values(open.draft.answers).every(
      ({ other, attachments }) => other === '' && attachments.length === 0,
    )
  const subjectSize = shows === 'card' ? 17 : 22
  const asksFor = ask.seedTitle ?? ask.routine
  const asked = { pairingId: row.pairing.id, askId: ask.id }
  const first = shows !== 'questions' && !ask.tooLarge && ask.parts[0]?.markdown
  const omit = first ? redundantTitle(ask.subject, first, context.mentions) : null
  const numbering = numberedCommands(row)
  const active = activeQuestions(
    ask,
    ask.reply
      ? Object.fromEntries(ask.reply.answers.map((answer) => [answer.key, answer]))
      : open.draft.answers,
  )
  const drawn = new Set<string>()
  const surfacesIn = (markdown: string | null) =>
    shows === 'questions' || markdown === null
      ? []
      : linkedSurfaces(markdown).flatMap((surfaceId) => {
          if (drawn.has(surfaceId)) return []
          drawn.add(surfaceId)
          return [
            Surface(h, { key: `surface/${surfaceId}`, props: { pairingId: row.pairing.id, surfaceId } }),
          ]
        })
  const inSubject = surfacesIn(ask.subject)
  let index = 0
  const body = ask.tooLarge
    ? [
        Alert(
          h,
          palette,
          `This ask holds ${Math.ceil(ask.tooLarge.bytes / 1024)} KiB, more than the ${Math.floor(ask.tooLarge.limit / 1024)} KiB one phone message carries. Answer it on your computer.`,
        ),
      ]
    : ask.parts.flatMap((part, partIndex) => {
        if (part.question) {
          if (!active.has(part.question.key)) return []
          return [
            ...surfacesIn(part.question.context),
            QuestionCard(
              h,
              palette,
              asked,
              context,
              ask,
              row.from,
              part.question,
              alone ? null : ++index,
              open,
              now,
              shows === 'card',
              brief,
            ),
          ]
        }
        if (shows === 'questions') return []
        const skipHeading = partIndex === 0 && omit === 'heading'
        const markdown = part.markdown ?? ''
        if (skipHeading && parsedMarkdown(markdown).root.children.length === 1) return []
        const prose = Markdown(h, inPart(context, numbering, partIndex), markdown, skipHeading)
        return [
          part.amendedAt === null
            ? prose.key(`part/${partIndex}`)
            : h.view
                .key(`part/${partIndex}`)
                .prop('testID', 'ask-amendment')
                .style({ gap: 6, borderLeftWidth: 3, borderLeftColor: palette.accent, paddingLeft: 10 })
                .children(Muted(h, palette, `Updated ${agoOf(age(part.amendedAt, now))}`), prose),
          ...surfacesIn(markdown),
        ]
      })
  return h.view
    .prop('testID', 'ask-screen')
    .style({ gap: 14, paddingTop: 4 })
    .children(
      shows === 'card' && asksFor ? Muted(h, palette, asksFor).prop('numberOfLines', 1) : null,
      ask.re && shows !== 'questions'
        ? Follows(h, palette, context, ask.re, open.followsOpen, now, age)
        : null,
      omit === 'subject' || (alone && plainInline(alone.prompt) === plainInline(ask.subject))
        ? null
        : h.text
            .prop('accessibilityRole', 'header')
            .prop('accessibilityLabel', plainInline(ask.subject))
            .style({
              fontSize: subjectSize,
              fontWeight: shows === 'card' ? '600' : '700',
              color: palette.text,
            })
            .children(...InlineMarkdown(h, context, ask.subject, { fontSize: subjectSize })),
      shows === 'whole ask'
        ? Muted(h, palette, `${row.from} · ${where(row.pairing)} · ${age(ask.createdAt, now)}`)
        : null,
      ask.stranded && !ask.reply
        ? h.text
            .prop('testID', 'ask-stranded')
            .style({ fontSize: 14, fontWeight: '600', color: palette.waiting })
            .children(
              row.toChief
                ? 'The asker is gone. The Chief gets your answer.'
                : 'No agent will get this answer',
            )
        : null,
      ...inSubject,
      ...body,
      ask.reply
        ? h.view
            .style({ gap: 6 })
            .children(
              ask.reply.note
                ? h.text.style({ fontSize: 15, color: palette.text }).children(ask.reply.note)
                : null,
              ...noteReplyFiles(ask.reply).map((file, fileIndex) =>
                h.text
                  .key(`reply-file/${fileIndex}/${file}`)
                  .style({ fontSize: 14, color: palette.text })
                  .children(file),
              ),
              Muted(
                h,
                palette,
                `${ask.reply.dismissed ? 'Dismissed' : 'Answered'} ${agoOf(age(ask.reply.answeredAt, now))}`,
              ),
            )
        : ask.tooLarge || (brief && !open.error && row.live)
          ? null
          : h.view.style({ gap: 10 }).children(
              brief
                ? null
                : Field(h, palette, {
                    label: 'Note',
                    placeholder: 'Note (optional)',
                    value: open.draft.note,
                    disabled: open.sending,
                    lines: 2,
                    onInput: (value) => AppMessage.UpdatedAnswerNote({ ...asked, value }),
                  }).key('note-field'),
              !brief && row.canAttach
                ? AskAttachmentStrip(h, palette, asked, null, open.draft.attachments, open.sending)
                : null,
              !brief && row.canAttach
                ? AskAttachButton(
                    h,
                    palette,
                    'Attach to note',
                    'ask-attach-note',
                    AppMessage.OpenedAttachSheet({ target: { kind: 'askNote', ...asked } }),
                    open.sending,
                  )
                : null,
              open.attachError ? Alert(h, palette, open.attachError).key('attach-error') : null,
              open.error ? Alert(h, palette, open.error).key('send-error') : null,
              row.live ? null : Muted(h, palette, `${row.pairing.homeName} is not connected.`),
              !open.sending && recommendedAnswers(ask, open.draft).length > 1
                ? QuietButton(
                    h,
                    palette,
                    'Accept all recommended',
                    AppMessage.PressedAcceptRecommended(asked),
                  ).prop('testID', 'ask-accept-recommended')
                : null,
              shows === 'questions' || brief ? null : AskSend(h, palette, open),
            ),
    )
}

export const AskSend = (h: H, palette: Palette, open: OpenAsk) => {
  const row = open.row
  if (!row || row.ask.reply || row.ask.tooLarge) return null
  const asked = { pairingId: row.pairing.id, askId: row.ask.id }
  const withUnsent = (button: any) =>
    h.view.style({ gap: 10 }).children(
      ...open.unsent.map((title) =>
        h.text
          .key(`unsent/${title}`)
          .style({ fontSize: 14, fontWeight: '600', color: palette.waiting })
          .children(`The answers in ${title || 'the surface'} are not sent yet.`),
      ),
      button.key('send'),
    )
  if (row.dismisses && draftDismisses(row.ask, open.draft))
    return withUnsent(
      PrimaryButton(
        h,
        palette,
        open.sending ? 'Dismissing…' : 'Dismiss',
        AppMessage.PressedDismiss(asked),
        open.sending || !row.live,
      ).prop('testID', 'ask-dismiss'),
    )
  const uploading = activeAskAttachments(row.ask, open.draft).some((item) => item.status === 'uploading')
  const sendable = draftSendable(row.ask, open.draft) && !open.sending && row.live
  return withUnsent(
    h.view.style({ gap: 6 }).children(
      uploading ? Muted(h, palette, 'Uploading attachments…').key('uploading') : null,
      PrimaryButton(
        h,
        palette,
        open.sending ? 'Sending…' : row.toChief ? 'Send to Chief' : 'Send',
        AppMessage.PressedSend(asked),
        !sendable,
      )
        .key('send-button')
        .prop('testID', 'ask-send'),
    ),
  )
}

const imageShown = (owner: OwnerModel, asked: Asked, src: string): ImageShown => {
  const key = imageKey(asked.pairingId, asked.askId, src)
  const shown = owner.images[key]
  if (!shown || shown.status === 'loading') return { status: 'loading' }
  return shown.status === 'loaded' ? { ...shown, key } : { status: 'failed', message: shown.message }
}

const galleryOf = (owner: OwnerModel, asked: Asked, src: string): Zoom | null => {
  const row = askRowOf(owner, asked.pairingId, asked.askId)
  if (!row) return null
  const seen = new Set<string>()
  const pictures: Array<GalleryPicture & { readonly src: string }> = []
  for (const markdown of askMarkdowns(row.ask)) {
    for (const image of parsedMarkdown(markdown).images) {
      if (seen.has(image.src)) continue
      seen.add(image.src)
      const shown = owner.images[imageKey(asked.pairingId, asked.askId, image.src)]
      if (shown?.status === 'loaded')
        pictures.push({ src: image.src, url: shown.url, name: image.alt || 'Picture' })
    }
  }
  const at = pictures.findIndex((picture) => picture.src === src)
  return at < 0 ? null : { kind: 'gallery', pictures: pictures.map(({ url, name }) => ({ url, name })), at }
}

const numberedCommands = (row: AskRow): ((partIndex: number) => NumberCommand) => {
  const blocks = row.ask.commandBlocks
  if (blocks === null) return () => () => null
  const indexes = commandBlockIndexes(row.ask.parts)
  return (partIndex) => (node) => {
    const index = indexes[partIndex]?.get(node)
    const block = index === undefined ? undefined : blocks.find((candidate) => candidate.index === index)
    if (!block) return null
    return {
      block,
      run: row.ask.reply
        ? null
        : AppMessage.PressedRunCommand({ pairingId: row.pairing.id, askId: row.ask.id, index: block.index }),
    }
  }
}

const inPart = (
  context: MarkdownContext,
  numbering: (partIndex: number) => NumberCommand,
  partIndex: number,
) =>
  context.commands
    ? { ...context, commands: { ...context.commands, numbered: numbering(partIndex) } }
    : context

const askFiles = (row: AskRow) => {
  const files = new Map(row.ask.files.map((file) => [file.text, file]))
  return { files, press: pressLink({ pairingId: row.pairing.id, askId: row.ask.id }, files) }
}

export const askContext = (
  owner: OwnerModel,
  copied: Copied | null,
  mentions: ReadonlyArray<typeof SeedMention.Type>,
  palette: Palette,
  row: AskRow,
): MarkdownContext => ({
  palette,
  image: (src) => imageShown(owner, { pairingId: row.pairing.id, askId: row.ask.id }, src),
  diagram: diagramShown(owner),
  mention: mentionsShown(owner, row.pairing.id),
  mentions: createSeedMentionIndex(mentions),
  openMention: (seedId) => AppMessage.PressedSeed({ pairingId: row.pairing.id, seedId }),
  ...askFiles(row),
  commands: {
    place: (address) =>
      (address ? row.ask.commands.find((command) => command.text === address) : undefined) ?? row.ask.runsAt,
    copied: (text) => (copied?.text === text ? { failure: copied.failure } : null),
    numbered: () => null,
  },
})

export class CopyText extends Command.Service<CopyText>()('attn/CopyText', {
  args: { text: Schema.String },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ text }) =>
        phone.copy(text).pipe(
          Effect.match({
            onSuccess: () => AppMessage.SucceededCopyText({ text }),
            onFailure: ({ message }) => AppMessage.FailedCopyText({ text, message }),
          }),
        )
    }),
  )
}

export class GetAskSeedMentions extends Command.Service<GetAskSeedMentions>()('attn/GetAskSeedMentions', {
  args: { pairingId: Schema.String, askId: Schema.String, version: Schema.Finite },
  success: AppMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ pairingId, askId, version }) =>
        phone.request(pairingId, { cmd: 'ask_seed_mentions', ask_id: askId }).pipe(
          Effect.match({
            onSuccess: (reply) =>
              reply.event !== 'ask_seed_mentions_result'
                ? AppMessage.FailedGetAskSeedMentions({
                    pairingId,
                    askId,
                    version,
                    message: replyFailure(reply.event),
                  })
                : reply.error
                  ? AppMessage.FailedGetAskSeedMentions({ pairingId, askId, version, message: reply.error })
                  : AppMessage.SucceededGetAskSeedMentions({
                      pairingId,
                      askId,
                      version,
                      mentions: reply.mentions,
                    }),
            onFailure: ({ message }) =>
              AppMessage.FailedGetAskSeedMentions({ pairingId, askId, version, message }),
          }),
        )
    }),
  )
}

const Mentions = Schema.Struct({
  version: Schema.Finite,
  list: Schema.Array(SeedMention),
  error: Schema.String,
})
type Mentions = typeof Mentions.Type

const refreshMentions = (owner: OwnerModel, asked: Asked, mentions: Mentions) => {
  const home = owner.homes.find((entry) => entry.pairing.id === asked.pairingId)
  if (!home || home.api < homeAskMentionsApi || home.status !== 'online') return null
  const version = mentions.version + 1
  return { mentions: { version, list: [], error: '' }, fetch: GetAskSeedMentions.make({ ...asked, version }) }
}

export const Ask = Native.component({
  name: 'Ask',
  props: Schema.Struct({
    pairingId: Schema.String,
    askId: Schema.String,
    place: Schema.Literals(['page', 'card']),
  }),
  model: Schema.Struct({
    followsOpen: Schema.Boolean,
    openedChat: Schema.Boolean,
    ownWords: Schema.Boolean,
    copied: Schema.NullOr(Copied),
    zoom: Schema.NullOr(Zoom),
    zoomWidth: Schema.NullOr(Schema.Finite),
    mentions: Mentions,
    seenGarden: Schema.NullOr(Schema.Finite),
    sending: Schema.Boolean,
  }),
  message: AppMessage,
  reads: {
    owner: {
      owner: Owner,
      onChange: () => AppMessage.ChangedOwner(),
      report: ({ mentions }, { pairingId }) => ({
        markdowns: [],
        diagrams: [],
        mentioned: mentionedIn(pairingId, {
          seeds: mentions.list.map(({ seed_id }) => seed_id),
          sessions: [],
          slugs: [],
        }),
        ages: false,
      }),
    },
  },
}).make({
  init: ($) =>
    $.set({
      followsOpen: false,
      openedChat: false,
      ownWords: false,
      copied: null,
      zoom: null,
      zoomWidth: null,
      mentions: { version: 0, list: [], error: '' },
      seenGarden: null,
      sending: false,
    }).run(mounted),
  update: ($, message) => {
    const zoom = zoomAfter(message)
    if (zoom) return $.evolve(zoom)
    const owner = $.reads.owner
    const asked = $.props
    const key = askKey(asked.pairingId, asked.askId)
    const row = askRowOf(owner, asked.pairingId, asked.askId)
    const botChat = asked.place === 'page' && row?.ask.reply === null ? row.botChat : null
    if ($.model.openedChat) return $.model
    if (botChat !== null && (message._tag === 'Mounted' || message._tag === 'ChangedOwner'))
      return $.evolve({ openedChat: () => true }).run(
        replacedBy(askInChat(asked.pairingId, botChat, asked.askId)),
      )
    switch (message._tag) {
      case 'PressedLink': {
        const artifact = artifactLink(message.url)
        return artifact ? $.run(openArtifact({ ...asked, ...artifact })) : $.send(Owner, message)
      }
      case 'Mounted': {
        const refreshed = refreshMentions(owner, asked, $.model.mentions)
        const seen = $.evolve({
          seenGarden: owner.gardenChanges[asked.pairingId] ?? 0,
          sending: answeringOf(owner, key)?.status === 'sending',
          ...(refreshed ? { mentions: refreshed.mentions } : {}),
        })
        return refreshed ? seen.run(refreshed.fetch) : seen
      }
      case 'ChangedOwner': {
        const garden = owner.gardenChanges[asked.pairingId] ?? 0
        const status = answeringOf(owner, key)?.status
        const answered = $.model.sending && status === undefined
        const refreshed =
          $.model.seenGarden !== null && garden !== $.model.seenGarden
            ? refreshMentions(owner, asked, $.model.mentions)
            : null
        if (garden === $.model.seenGarden && $.model.sending === (status === 'sending') && !answered)
          return $.model
        return $.evolve({
          seenGarden: garden,
          sending: status === 'sending',
          ...(refreshed ? { mentions: refreshed.mentions } : {}),
        }).run(
          ...(refreshed ? [refreshed.fetch] : []),
          ...(answered && asked.place === 'page' ? [showRoot(AppRoute.Queue())] : []),
        )
      }
      case 'SucceededGetAskSeedMentions':
        return message.version === $.model.mentions.version
          ? $.evolve({ mentions: { version: message.version, list: message.mentions, error: '' } })
          : $.model
      case 'FailedGetAskSeedMentions':
        return message.version === $.model.mentions.version
          ? $.evolve({ mentions: { version: message.version, list: [], error: message.message } })
          : $.model
      case 'PressedImage': {
        const gallery = galleryOf(owner, asked, message.src)
        return gallery ? $.evolve({ zoom: gallery }) : $.model
      }
      case 'PressedAskAttachmentImage': {
        const gallery = askAttachmentGalleryRequest(
          owner,
          message.pairingId,
          message.askId,
          message.questionKey,
          message.id,
        )
        return gallery ? $.run(ReadUploadGallery.make(gallery)) : $.model
      }
      case 'OpenedUploadGallery':
        return $.evolve({ zoom: { kind: 'gallery', pictures: message.pictures, at: message.at } })
      case 'FailedUploadGallery':
        return $.model
      case 'PressedFollows':
        return $.evolve({ followsOpen: (open) => !open })
      case 'PressedOwnWords':
        return $.evolve({ ownWords: true })
      case 'PressedCopy':
        return $.evolve({ copied: null }).run(CopyText.make({ text: message.text }))
      case 'SucceededCopyText':
        return $.evolve({ copied: { text: message.text, failure: null } })
      case 'FailedCopyText':
        return $.evolve({ copied: { text: message.text, failure: message.message } })
      default: {
        const go = navigationOf(message)
        return go ? $.run(go) : isOwnerMessage(message) ? $.send(Owner, message) : $.model
      }
    }
  },
  subscriptions: ({ model }) => [model.zoom !== null && zoomWidths],
  view: (h, model) => {
    const owner = h.reads.owner
    const palette = paletteOf(owner)
    const { pairingId, askId, place } = h.props
    const row = askRowOf(owner, pairingId, askId)
    const key = askKey(pairingId, askId)
    const answering = answeringOf(owner, key)
    const shown = AskScreen(
      h,
      palette,
      row
        ? askContext(owner, model.copied, model.mentions.list, palette, row)
        : plainContext(palette, diagramShown(owner), mentionsShown(owner, pairingId)),
      {
        row,
        draft: draftOf(owner, key),
        sending: answering?.status === 'sending',
        error: answering?.status === 'failed' ? answering.message : model.mentions.error,
        attachError: owner.askAttachNotes[key] ?? '',
        followsOpen: model.followsOpen,
        ownWords: model.ownWords,
        unsent: row ? unsentIn(owner, pairingId, row.ask) : [],
      },
      owner.now,
      waitedFor,
      place === 'card' ? 'card' : 'whole ask',
    )
    const zoomed = ZoomView(h, owner, model.zoom, model.zoomWidth)
    if (place === 'card')
      return h.view
        .prop('testID', 'chat-question')
        .style({
          marginBottom: cardSpace,
          paddingHorizontal: 14,
          paddingTop: 12,
          paddingBottom: 14,
          borderWidth: 1,
          borderColor: palette.line,
          borderRadius: 14,
          backgroundColor: palette.surface,
        })
        .children(shown, zoomed)
    return h.view.style({ flex: 1 }).children(
      Page(
        h,
        owner,
        { back: '‹ Queue' },
        keepsPlace(pageScroll(h), `ask/${pairingId}/${askId}`)
          .prop('scrollEnabled', !carries(owner))
          .children(PushNotes(h, owner, palette), shown),
      ),
      zoomed,
    )
  },
})
