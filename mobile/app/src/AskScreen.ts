import { Pressable } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Command from '@effect/ui/Command'
import {
  answersInOneTap,
  draftSendable,
  emptyAnswer,
  recommendedAnswers,
  type Answer,
  type Draft,
  type PhoneAsk,
  type Question,
  type RepliedAnswer,
} from 'attn-phone-core/asks/ask'
import { plainInline } from 'attn-phone-core/asks/markdown'
import { createSeedMentionIndex } from 'attn-phone-core/asks/seedMentions'
import type { Pairing } from 'attn-phone-core/pairing'
import { Effect, Schema } from 'effect'
import { InlineMarkdown, Markdown, plainContext, type ImageShown, type MarkdownContext } from './Markdown'
import { AppMessage, Copied, Zoom, isOwnerMessage, type OwnerModel } from './model'
import { Owner, answeringOpenAsk, draftOf, imageKey, openAskRowOf } from './Owner'
import { Page, PushNotes, ZoomView, diagramShown, pageScroll, paletteOf, zoomAfter } from './Page'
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
  readonly live: boolean
  readonly toChief: boolean
}

export type OpenAsk = {
  readonly row: AskRow | undefined
  readonly draft: Draft
  readonly sending: boolean
  readonly error: string
  readonly followsOpen: boolean
}

export const AskEntry = (h: H, palette: Palette, row: AskRow, age: string) =>
  Row(
    h,
    palette,
    row.key,
    AppMessage.PressedAsk({ pairingId: row.pairing.id, askId: row.ask.id }),
    'ask-entry',
  )
    .prop('accessibilityLabel', plainInline(row.ask.subject))
    .children(
      Main(h).children(
        Title(h, palette, row.live ? palette.text : palette.offline, plainInline(row.ask.subject), false),
        Line(h, palette.muted, `${row.from} · ${where(row.pairing)}`),
      ),
      Side(h).children(h.text.style({ fontSize: 12, color: palette.muted }).children(age)),
      Chevron(h, palette),
    )

const Muted = (h: H, palette: Palette, text: string) =>
  h.text.style({ fontSize: 14, color: palette.muted }).children(text)

const Choices = (
  h: H,
  palette: Palette,
  context: MarkdownContext,
  question: Question,
  answer: Answer,
  oneTap: boolean,
  sending: boolean,
) => {
  const role = question.kind === 'one' ? 'radio' : 'checkbox'
  return h.view
    .prop('accessibilityRole', question.kind === 'one' ? 'radiogroup' : 'none')
    .prop('accessibilityLabel', plainInline(question.prompt))
    .style({ gap: 8 })
    .children(
      ...question.choices.map((choice) => {
        const picked = answer.picked.includes(choice.label)
        const recommended = question.recommended === choice.label
        return Pressable(h, {
          onPress: AppMessage.PressedChoice({ key: question.key, label: choice.label }),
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
            padding: 12,
            borderRadius: 10,
            borderWidth: 1,
            borderColor: picked ? palette.accent : palette.line,
            backgroundColor: palette.surface,
          })
          .children(
            h.text
              .prop('importantForAccessibility', 'no')
              .style({ fontSize: 16, color: picked ? palette.accent : palette.muted })
              .children(question.kind === 'one' ? (picked ? '◉' : '○') : picked ? '☑' : '☐'),
            Main(h)
              .style({ gap: 2 })
              .children(
                h.text
                  .style({ fontSize: 15, fontWeight: '600', color: palette.text })
                  .children(
                    ...InlineMarkdown(h, context, choice.label),
                    recommended
                      ? h.text
                          .style({ fontSize: 12, fontWeight: '600', color: palette.working })
                          .children('  recommended')
                      : null,
                  ),
                choice.description
                  ? h.text
                      .style({ fontSize: 13, color: palette.muted })
                      .children(...InlineMarkdown(h, context, choice.description))
                  : null,
              ),
            oneTap && picked && sending ? Muted(h, palette, 'Sending…') : null,
          )
      }),
      Field(h, palette, {
        label: `Other answer to ${plainInline(question.prompt)}`,
        placeholder: 'Other…',
        value: answer.other,
        disabled: sending,
        lines: 1,
        onInput: (value) => AppMessage.UpdatedOther({ key: question.key, value }),
      }),
    )
}

const Written = (h: H, palette: Palette, question: Question, answer: Answer, sending: boolean) =>
  h.view.style({ gap: 8 }).children(
    Field(h, palette, {
      label: plainInline(question.prompt),
      placeholder: question.recommended ? `Suggested: ${question.recommended}` : 'Your answer…',
      value: answer.text,
      disabled: sending,
      lines: 3,
      onInput: (value) => AppMessage.UpdatedText({ key: question.key, value }),
    }),
    question.recommended && answer.text.trim() === ''
      ? QuietButton(
          h,
          palette,
          'Use the suggestion',
          AppMessage.UpdatedText({ key: question.key, value: question.recommended }),
        )
      : null,
  )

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
  context: MarkdownContext,
  ask: PhoneAsk,
  from: string,
  question: Question,
  index: number,
  open: OpenAsk,
  now: number,
) => {
  const answer = open.draft.answers[question.key] ?? emptyAnswer(question.key)
  const replied = ask.reply?.answers.find((reply) => reply.key === question.key)
  return h.view
    .key(`q/${question.key}`)
    .prop('testID', `ask-question-${question.key}`)
    .style({ gap: 10, padding: 14, borderRadius: 12, backgroundColor: palette.surface })
    .children(
      h.text
        .style({ fontSize: 16, fontWeight: '600', color: palette.text, lineHeight: 22 })
        .children(
          h.text.style({ color: palette.muted }).children(`${index}  `),
          ...InlineMarkdown(h, context, question.prompt),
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
          ? Written(h, palette, question, answer, open.sending)
          : question.kind === 'file'
            ? Muted(h, palette, 'Answer this in attn on your computer.').prop('testID', 'ask-file-elsewhere')
            : question.kind === 'unknown'
              ? Muted(
                  h,
                  palette,
                  'This phone app does not know this kind of question yet; answer it on your computer.',
                )
              : Choices(h, palette, context, question, answer, answersInOneTap(ask), open.sending),
    )
}

const Follows = (
  h: H,
  palette: Palette,
  context: MarkdownContext,
  re: NonNullable<PhoneAsk['re']>,
  open: boolean,
  now: number,
  age: (since: number, now: number) => string,
) => {
  const answered = re.answeredAt === null ? 'not answered' : `you answered ${age(re.answeredAt, now)} ago`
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
  let index = 0
  const body = ask.tooLarge
    ? [
        Alert(
          h,
          palette,
          `This ask holds ${Math.ceil(ask.tooLarge.bytes / 1024)} KiB, more than the ${Math.floor(ask.tooLarge.limit / 1024)} KiB one phone message carries. Answer it on your computer.`,
        ),
      ]
    : ask.parts.map((part, partIndex) =>
        part.question
          ? QuestionCard(h, palette, context, ask, row.from, part.question, ++index, open, now)
          : part.amendedAt === null
            ? Markdown(h, context, part.markdown ?? '').key(`part/${partIndex}`)
            : h.view
                .key(`part/${partIndex}`)
                .prop('testID', 'ask-amendment')
                .style({ gap: 6, borderLeftWidth: 3, borderLeftColor: palette.accent, paddingLeft: 10 })
                .children(
                  Muted(h, palette, `Updated ${age(part.amendedAt, now)} ago`),
                  Markdown(h, context, part.markdown ?? ''),
                ),
      )
  const sendable = !ask.reply && !ask.tooLarge && draftSendable(ask, open.draft) && !open.sending && row.live
  return h.view
    .prop('testID', 'ask-screen')
    .style({ gap: 14, paddingTop: 4 })
    .children(
      ask.re ? Follows(h, palette, context, ask.re, open.followsOpen, now, age) : null,
      h.text
        .prop('accessibilityRole', 'header')
        .prop('accessibilityLabel', plainInline(ask.subject))
        .style({ fontSize: 22, fontWeight: '700', color: palette.text })
        .children(...InlineMarkdown(h, context, ask.subject)),
      Muted(h, palette, `${row.from} · ${where(row.pairing)} · ${age(ask.createdAt, now)}`),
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
      ...body,
      ask.reply
        ? h.view
            .style({ gap: 6 })
            .children(
              ask.reply.note
                ? h.text.style({ fontSize: 15, color: palette.text }).children(ask.reply.note)
                : null,
              ...ask.reply.files.map((file) =>
                h.text.key(file).style({ fontSize: 14, color: palette.text }).children(file),
              ),
              Muted(h, palette, `Answered ${age(ask.reply.answeredAt, now)} ago`),
            )
        : ask.tooLarge
          ? null
          : h.view.style({ gap: 10 }).children(
              Field(h, palette, {
                label: 'Note',
                placeholder: 'Note (optional)',
                value: open.draft.note,
                disabled: open.sending,
                lines: 2,
                onInput: (value) => AppMessage.UpdatedAnswerNote({ value }),
              }),
              open.error ? Alert(h, palette, open.error) : null,
              row.live ? null : Muted(h, palette, `${row.pairing.homeName} is not connected.`),
              !open.sending && recommendedAnswers(ask).length > 1
                ? QuietButton(
                    h,
                    palette,
                    'Accept all recommended',
                    AppMessage.PressedAcceptRecommended(),
                  ).prop('testID', 'ask-accept-recommended')
                : null,
              PrimaryButton(
                h,
                palette,
                open.sending ? 'Sending…' : row.toChief ? 'Send to Chief' : 'Send',
                AppMessage.PressedSend(),
                !sendable,
              ).prop('testID', 'ask-send'),
            ),
    )
}

const imageShown = (owner: OwnerModel, src: string): ImageShown => {
  const open = owner.openAsk
  const key = open ? imageKey(open.pairingId, open.askId, src) : ''
  const shown = owner.images[key]
  if (!shown || shown.status === 'loading') return { status: 'loading' }
  return shown.status === 'loaded' ? { ...shown, key } : { status: 'failed', message: shown.message }
}

const askContext = (
  owner: OwnerModel,
  copied: Copied | null,
  palette: Palette,
  row: AskRow,
): MarkdownContext => ({
  palette,
  image: (src) => imageShown(owner, src),
  diagram: diagramShown(owner),
  mentions: createSeedMentionIndex(owner.mentions),
  openMention: (seedId) => AppMessage.PressedSeed({ pairingId: row.pairing.id, seedId }),
  files: new Map(row.ask.files.map((file) => [file.text, file])),
  commands: {
    place: (address) =>
      (address ? row.ask.commands.find((command) => command.text === address) : undefined) ?? row.ask.runsAt,
    copied: (text) => (copied?.text === text ? { failure: copied.failure } : null),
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

export const Ask = Native.component({
  name: 'Ask',
  model: Schema.Struct({
    followsOpen: Schema.Boolean,
    copied: Schema.NullOr(Copied),
    zoom: Schema.NullOr(Zoom),
  }),
  message: AppMessage,
  reads: { owner: Owner },
}).make({
  init: () => ({ followsOpen: false, copied: null, zoom: null }),
  update: ($, message) => {
    const zoom = zoomAfter($.model.zoom, message)
    if (zoom !== undefined) return $.evolve({ zoom })
    switch (message._tag) {
      case 'PressedFollows':
        return $.evolve({ followsOpen: (open) => !open })
      case 'PressedCopy':
        return $.evolve({ copied: null }).run(CopyText.make({ text: message.text }))
      case 'SucceededCopyText':
        return $.evolve({ copied: { text: message.text, failure: null } })
      case 'FailedCopyText':
        return $.evolve({ copied: { text: message.text, failure: message.message } })
      default:
        return isOwnerMessage(message) ? $.send(Owner, message) : $.model
    }
  },
  view: (h, model) => {
    const owner = h.reads.owner
    const palette = paletteOf(owner)
    const row = openAskRowOf(owner)
    const answering = answeringOpenAsk(owner)
    return h.view.style({ flex: 1 }).children(
      Page(
        h,
        owner,
        { back: '‹ Queue' },
        pageScroll(h).children(
          PushNotes(h, owner, palette),
          AskScreen(
            h,
            palette,
            row ? askContext(owner, model.copied, palette, row) : plainContext(palette, diagramShown(owner)),
            {
              row,
              draft: draftOf(owner),
              sending: answering?.status === 'sending',
              error: answering?.status === 'failed' ? answering.message : owner.mentionError,
              followsOpen: model.followsOpen,
            },
            owner.now,
            waitedFor,
          ),
        ),
      ),
      ZoomView(h, owner, model.zoom),
    )
  },
})
