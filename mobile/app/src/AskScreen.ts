import { Pressable } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Command from '@effect/ui/Command'
import {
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
  mounted,
  navigationOf,
  openArtifact,
  opensBeside,
  showRoot,
  type ListPlace,
} from './routes'
import { artifactLink } from './artifactPage'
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
  readonly live: boolean
  readonly toChief: boolean
  readonly dismisses: boolean
}

export type OpenAsk = {
  readonly row: AskRow | undefined
  readonly draft: Draft
  readonly sending: boolean
  readonly error: string
  readonly followsOpen: boolean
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
  const press = AppMessage.PressedAsk({ pairingId: row.pairing.id, askId: row.ask.id })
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

const Choices = (
  h: H,
  palette: Palette,
  asked: Asked,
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
            oneTap && picked && sending ? Muted(h, palette, 'Sending…') : null,
          )
      }),
      Field(h, palette, {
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
              ? Muted(h, palette, 'Answer this in attn on your computer.').prop(
                  'testID',
                  'ask-file-elsewhere',
                )
              : question.kind === 'unknown'
                ? Muted(
                    h,
                    palette,
                    'This phone app does not know this kind of question yet; answer it on your computer.',
                  )
                : Choices(h, palette, asked, context, question, answer, answersInOneTap(ask), open.sending),
      ask.reply ? null : Proposed(h, palette, asked, question, answer, open.offered),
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
  const answered =
    re.answeredAt === null
      ? 'not answered'
      : `${re.answeredBy ?? 'you'} answered ${age(re.answeredAt, now)} ago`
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
  shows: 'whole ask' | 'questions' = 'whole ask',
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
  const asked = { pairingId: row.pairing.id, askId: ask.id }
  const first = shows === 'whole ask' && !ask.tooLarge && ask.parts[0]?.markdown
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
            QuestionCard(h, palette, asked, context, ask, row.from, part.question, ++index, open, now),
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
                .children(Muted(h, palette, `Updated ${age(part.amendedAt, now)} ago`), prose),
          ...surfacesIn(markdown),
        ]
      })
  return h.view
    .prop('testID', 'ask-screen')
    .style({ gap: 14, paddingTop: 4 })
    .children(
      ask.re && shows === 'whole ask'
        ? Follows(h, palette, context, ask.re, open.followsOpen, now, age)
        : null,
      omit === 'subject'
        ? null
        : h.text
            .prop('accessibilityRole', 'header')
            .prop('accessibilityLabel', plainInline(ask.subject))
            .style({ fontSize: 22, fontWeight: '700', color: palette.text })
            .children(...InlineMarkdown(h, context, ask.subject, { fontSize: 22 })),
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
              ...ask.reply.files.map((file) =>
                h.text.key(file).style({ fontSize: 14, color: palette.text }).children(file),
              ),
              Muted(
                h,
                palette,
                `${ask.reply.dismissed ? 'Dismissed' : 'Answered'} ${age(ask.reply.answeredAt, now)} ago`,
              ),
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
                onInput: (value) => AppMessage.UpdatedAnswerNote({ ...asked, value }),
              }),
              open.error ? Alert(h, palette, open.error) : null,
              row.live ? null : Muted(h, palette, `${row.pairing.homeName} is not connected.`),
              !open.sending && recommendedAnswers(ask, open.draft).length > 1
                ? QuietButton(
                    h,
                    palette,
                    'Accept all recommended',
                    AppMessage.PressedAcceptRecommended(asked),
                  ).prop('testID', 'ask-accept-recommended')
                : null,
              shows === 'whole ask' ? AskSend(h, palette, open) : null,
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
  const sendable = draftSendable(row.ask, open.draft) && !open.sending && row.live
  return withUnsent(
    PrimaryButton(
      h,
      palette,
      open.sending ? 'Sending…' : row.toChief ? 'Send to Chief' : 'Send',
      AppMessage.PressedSend(asked),
      !sendable,
    ).prop('testID', 'ask-send'),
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
  props: Schema.Struct({ pairingId: Schema.String, askId: Schema.String }),
  model: Schema.Struct({
    followsOpen: Schema.Boolean,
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
        }).run(...(refreshed ? [refreshed.fetch] : []), ...(answered ? [showRoot(AppRoute.Queue())] : []))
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
      case 'PressedFollows':
        return $.evolve({ followsOpen: (open) => !open })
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
    const { pairingId, askId } = h.props
    const row = askRowOf(owner, pairingId, askId)
    const key = askKey(pairingId, askId)
    const answering = answeringOf(owner, key)
    return h.view.style({ flex: 1 }).children(
      Page(
        h,
        owner,
        { back: '‹ Queue' },
        keepsPlace(pageScroll(h), `ask/${pairingId}/${askId}`)
          .prop('scrollEnabled', !carries(owner))
          .children(
            PushNotes(h, owner, palette),
            AskScreen(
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
                followsOpen: model.followsOpen,
                unsent: row ? unsentIn(owner, pairingId, row.ask) : [],
              },
              owner.now,
              waitedFor,
            ),
          ),
      ),
      ZoomView(h, owner, model.zoom, model.zoomWidth),
    )
  },
})
