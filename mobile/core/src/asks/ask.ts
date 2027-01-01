import type {
  HomeGatewayAsk,
  HomeGatewayAskAnswer,
  HomeGatewayAskAnswerArtifact,
} from '../homeGateway/generated'
import { Schema } from 'effect'

export const QuestionKind = Schema.Literals(['one', 'any', 'text', 'file', 'number', 'unknown'])

export const WhenOp = Schema.Literals(['eq', 'neq', 'unknown'])

export const WhenCondition = Schema.Struct({
  key: Schema.String,
  op: WhenOp,
  value: Schema.String,
})
export type WhenCondition = typeof WhenCondition.Type

export const NumberSpec = Schema.Struct({
  integer: Schema.Boolean,
  min: Schema.NullOr(Schema.Finite),
  max: Schema.NullOr(Schema.Finite),
})
export type NumberSpec = typeof NumberSpec.Type

export const Question = Schema.Struct({
  key: Schema.String,
  kind: QuestionKind,
  prompt: Schema.String,
  context: Schema.NullOr(Schema.String),
  choices: Schema.Array(Schema.Struct({ label: Schema.String, description: Schema.NullOr(Schema.String) })),
  recommended: Schema.NullOr(Schema.String),
  default: Schema.NullOr(Schema.Struct({ choice: Schema.String, dueAt: Schema.Finite })),
  when: Schema.Array(WhenCondition),
  number: Schema.NullOr(NumberSpec),
})
export type Question = typeof Question.Type

export const Part = Schema.Struct({
  markdown: Schema.NullOr(Schema.String),
  question: Schema.NullOr(Question),
  amendedAt: Schema.NullOr(Schema.Finite),
})
export type Part = typeof Part.Type

export const Proposal = Schema.Struct({
  kind: Schema.Literals(['choice', 'text']),
  value: Schema.String,
  artifactId: Schema.String,
  version: Schema.Finite,
})
export type Proposal = typeof Proposal.Type

export const AskAttachmentStatus = Schema.Literals(['uploading', 'ready', 'failed'])
export type AskAttachmentStatus = typeof AskAttachmentStatus.Type

export const AskAttachment = Schema.Struct({
  id: Schema.String,
  name: Schema.String,
  size: Schema.Finite,
  mediaType: Schema.String,
  isImage: Schema.Boolean,
  localUri: Schema.String,
  status: AskAttachmentStatus,
  progress: Schema.Finite,
  error: Schema.NullOr(Schema.String),
})
export type AskAttachment = typeof AskAttachment.Type

const Mine = Schema.Struct({
  picked: Schema.Array(Schema.String),
  other: Schema.String,
  text: Schema.String,
})
type Mine = typeof Mine.Type

const AnswerBase = {
  key: Schema.String,
  picked: Schema.Array(Schema.String),
  other: Schema.String,
  text: Schema.String,
  took: Schema.optionalKey(Proposal),
  mine: Schema.optionalKey(Mine),
}

export const Answer = Schema.Struct({
  ...AnswerBase,
  attachments: Schema.Array(AskAttachment),
})
export type Answer = typeof Answer.Type

export const RepliedAnswer = Schema.Struct({
  ...AnswerBase,
  condition: Schema.String,
  files: Schema.Array(Schema.String),
})
export type RepliedAnswer = typeof RepliedAnswer.Type

export const CommandRunState = Schema.Literals(['running', 'ended', 'refused', 'not_ended', 'unknown'])

export const CommandRun = Schema.Struct({
  run: Schema.Finite,
  machine: Schema.String,
  state: CommandRunState,
  exitCode: Schema.NullOr(Schema.Finite),
  durationMs: Schema.NullOr(Schema.Finite),
  why: Schema.NullOr(Schema.String),
})
export type CommandRun = typeof CommandRun.Type

export const CommandBlock = Schema.Struct({
  index: Schema.Finite,
  machine: Schema.String,
  path: Schema.String,
  shell: Schema.NullOr(Schema.String),
  tail: Schema.Boolean,
  file: Schema.NullOr(Schema.String),
  runs: Schema.Array(CommandRun),
})
export type CommandBlock = typeof CommandBlock.Type

export const PhoneAsk = Schema.Struct({
  id: Schema.String,
  sessionId: Schema.String,
  subject: Schema.String,
  parts: Schema.Array(Part),
  createdAt: Schema.Finite,
  seedId: Schema.optionalKey(Schema.String),
  seedSlug: Schema.NullOr(Schema.String),
  seedTitle: Schema.NullOr(Schema.String),
  crewMember: Schema.NullOr(Schema.String),
  bot: Schema.NullOr(Schema.String),
  routine: Schema.optionalKey(Schema.String),
  chief: Schema.Boolean,
  stranded: Schema.Boolean,
  re: Schema.NullOr(
    Schema.Struct({
      askId: Schema.String,
      subject: Schema.NullOr(Schema.String),
      answer: Schema.NullOr(Schema.String),
      answeredAt: Schema.NullOr(Schema.Finite),
      answeredBy: Schema.NullOr(Schema.String),
    }),
  ),
  reply: Schema.NullOr(
    Schema.Struct({
      answers: Schema.Array(RepliedAnswer),
      note: Schema.String,
      files: Schema.Array(Schema.String),
      dismissed: Schema.Boolean,
      answeredAt: Schema.Finite,
    }),
  ),
  tooLarge: Schema.NullOr(Schema.Struct({ bytes: Schema.Finite, limit: Schema.Finite })),
  files: Schema.Array(Schema.Struct({ text: Schema.String, machine: Schema.String, path: Schema.String })),
  commands: Schema.Array(Schema.Struct({ text: Schema.String, machine: Schema.String, path: Schema.String })),
  runsAt: Schema.NullOr(Schema.Struct({ machine: Schema.String, path: Schema.String })),
  commandBlocks: Schema.NullOr(Schema.Array(CommandBlock)),
})
export type PhoneAsk = typeof PhoneAsk.Type

const fromHomeGatewayAnswer = (answer: HomeGatewayAskAnswer): RepliedAnswer => ({
  key: answer.key,
  picked: answer.picked,
  other: answer.other ?? '',
  text: answer.text ?? '',
  condition: answer.condition ?? '',
  files: answer.attachment_names ?? [],
})

export const fromHomeGatewayAsk = (ask: HomeGatewayAsk): PhoneAsk => ({
  id: ask.id,
  sessionId: ask.session_id,
  subject: ask.subject,
  parts: ask.parts.map((part) => ({
    markdown: part.markdown ?? null,
    question: part.question
      ? {
          key: part.question.key,
          kind: part.question.kind,
          prompt: part.question.prompt,
          context: part.question.context ?? null,
          choices: part.question.choices.map((choice) => ({
            label: choice.label,
            description: choice.description ?? null,
          })),
          recommended: part.question.recommended ?? null,
          default: part.question.default
            ? { choice: part.question.default.choice, dueAt: part.question.default.due_at.getTime() }
            : null,
          when: (part.question.when ?? []).map((cond) => ({
            key: cond.key,
            op: cond.op,
            value: cond.value,
          })),
          number: part.question.number
            ? {
                integer: part.question.number.integer ?? false,
                min: part.question.number.min ?? null,
                max: part.question.number.max ?? null,
              }
            : null,
        }
      : null,
    amendedAt: part.amended_at?.getTime() ?? null,
  })),
  createdAt: ask.created_at.getTime(),
  ...(ask.seed_id ? { seedId: ask.seed_id } : {}),
  seedSlug: ask.seed_slug ?? null,
  seedTitle: ask.seed_title ?? null,
  crewMember: ask.crew_member ?? null,
  bot: ask.bot ?? null,
  ...(ask.routine ? { routine: ask.routine } : {}),
  chief: ask.chief ?? false,
  stranded: ask.stranded ?? false,
  re: ask.re
    ? {
        askId: ask.re.ask_id,
        subject: ask.re.subject ?? null,
        answer: ask.re.answer ?? null,
        answeredAt: ask.re.answered_at?.getTime() ?? null,
        answeredBy: ask.re.answered_by ?? null,
      }
    : null,
  reply: ask.reply
    ? {
        answers: ask.reply.answers.map(fromHomeGatewayAnswer),
        note: ask.reply.note ?? '',
        files: ask.reply.attachment_names ?? [],
        dismissed: ask.reply.dismissed ?? false,
        answeredAt: ask.reply.answered_at.getTime(),
      }
    : null,
  tooLarge:
    ask.too_large_bytes !== undefined
      ? { bytes: ask.too_large_bytes, limit: ask.max_frame_bytes ?? 0 }
      : null,
  files: (ask.files ?? []).map(({ text, machine, path }) => ({ text, machine, path })),
  commands: (ask.commands ?? []).map(({ text, machine, path }) => ({ text, machine, path })),
  runsAt: ask.runs_at ? { machine: ask.runs_at.machine, path: ask.runs_at.path } : null,
  commandBlocks: ask.command_blocks
    ? ask.command_blocks.map((block) => ({
        index: block.index,
        machine: block.machine,
        path: block.path,
        shell: block.shell ?? null,
        tail: block.tail ?? false,
        file: block.file ?? null,
        runs: (block.runs ?? []).map((run) => ({
          run: run.run,
          machine: run.machine,
          state: run.state,
          exitCode: run.exit_code ?? null,
          durationMs: run.duration_ms ?? null,
          why: run.why ?? null,
        })),
      }))
    : null,
})

export const questionsOf = (ask: PhoneAsk): ReadonlyArray<Question> =>
  ask.parts.flatMap((part) => (part.question ? [part.question] : []))

// An ask with one single-choice question and nothing else to fill in is answered by tapping a choice.
export const answersInOneTap = (ask: PhoneAsk): boolean => {
  const questions = questionsOf(ask)
  return questions.length === 1 && questions[0]!.kind === 'one'
}

export const Draft = Schema.Struct({
  answers: Schema.Record(Schema.String, Answer),
  note: Schema.String,
  attachments: Schema.Array(AskAttachment),
  artifactsSeen: Schema.Record(Schema.String, Schema.Finite),
})
export type Draft = typeof Draft.Type

export const emptyDraft: Draft = { answers: {}, note: '', attachments: [], artifactsSeen: {} }

export const emptyAnswer = (key: string): Answer => ({
  key,
  picked: [],
  other: '',
  text: '',
  attachments: [],
})

export const holdsProposal = (answer: Answer, proposal: Proposal): boolean =>
  proposal.kind === 'choice'
    ? answer.picked.length === 1 && answer.picked[0] === proposal.value && answer.other.trim() === ''
    : answer.text.trim() === proposal.value.trim()

export const blankAnswer = (answer: Answer): boolean =>
  answer.picked.length === 0 &&
  answer.other.trim() === '' &&
  answer.text.trim() === '' &&
  answer.attachments.length === 0

export const takenProposal = (answer: Answer): Proposal | null =>
  answer.took !== undefined && holdsProposal(answer, answer.took) ? answer.took : null

const quoted = (text: string) => `“${text.trim()}”`

export const proposalSaid = (proposal: Proposal): string =>
  proposal.kind === 'choice' ? proposal.value : quoted(proposal.value)

export const replacedAnswer = (answer: Answer): string | null => {
  const mine = takenProposal(answer) === null ? undefined : answer.mine
  if (mine === undefined) return null
  const written = [mine.other, mine.text].filter((value) => value.trim() !== '').map(quoted)
  return [...mine.picked, ...written].join(', ')
}

const withoutPage = ({ took: _took, mine: _mine, ...answer }: Answer): Answer => answer

export const takeProposal = (answer: Answer, proposal: Proposal): Answer => {
  const mine =
    takenProposal(answer) !== null
      ? answer.mine
      : blankAnswer(answer)
        ? undefined
        : { picked: answer.picked, other: answer.other, text: answer.text }
  const filled =
    proposal.kind === 'choice'
      ? { ...withoutPage(answer), picked: [proposal.value], other: '', took: proposal }
      : { ...withoutPage(answer), text: proposal.value, took: proposal }
  return mine === undefined ? filled : { ...filled, mine }
}

export const restoreMine = (answer: Answer): Answer =>
  answer.mine === undefined || takenProposal(answer) === null
    ? answer
    : { ...withoutPage(answer), ...answer.mine }

export const changedByPerson = (answer: Answer): Answer =>
  answer.took === undefined || takenProposal(answer) !== null ? answer : withoutPage(answer)

const listed = (items: ReadonlyArray<string>) => items.map((item) => JSON.stringify(item)).join(', ')

export const proposalRefusal = (
  ask: PhoneAsk,
  question: string,
  proposed: { readonly kind: Proposal['kind']; readonly value: string },
): string | null => {
  const questions = questionsOf(ask)
  if (questions.length === 0) return 'the ask this page was opened from asks no questions'
  const asked = questions.find((candidate) => candidate.key === question)
  if (!asked)
    return `the ask has no question ${JSON.stringify(question)}; its questions are ${listed(questions.map((q) => q.key))}`
  const choices = asked.kind === 'one' || asked.kind === 'any'
  const written = asked.kind === 'text' || asked.kind === 'number'
  if (choices && proposed.kind === 'text') return `question ${question} takes a choice: pass choice`
  if (written && proposed.kind === 'choice') return `question ${question} takes a written answer: pass text`
  if (!choices && !written) return `question ${question} takes no answer from a page`
  if (choices && !asked.choices.some((choice) => choice.label === proposed.value))
    return `question ${question} has no choice ${JSON.stringify(proposed.value)}; its choices are ${listed(asked.choices.map((choice) => choice.label))}`
  if (written && proposed.value.trim() === '') return `the answer to question ${question} has no text`
  const invalid = asked.kind === 'number' ? validateNumber(asked, proposed.value) : null
  return invalid === null ? null : `question ${question}: ${invalid}`
}

type ChoiceAnswer = { readonly picked: ReadonlyArray<string>; readonly other: string }

const whenMatches = (
  cond: WhenCondition,
  active: ReadonlySet<string>,
  answers: Readonly<Record<string, ChoiceAnswer>>,
): boolean => {
  if (!active.has(cond.key)) return false
  const target = answers[cond.key]
  if (!target) return false
  if (target.picked.length === 0 && target.other.trim() === '') return false
  const hit = target.picked.some((label) => label.toLowerCase() === cond.value.toLowerCase())
  if (cond.op === 'eq') return hit
  if (cond.op === 'neq') return !hit
  return false
}

export const activeQuestions = (
  ask: PhoneAsk,
  answers: Readonly<Record<string, ChoiceAnswer>>,
): ReadonlySet<string> => {
  const active = new Set<string>()
  for (const question of questionsOf(ask)) {
    const ok = question.when.length === 0 || question.when.every((cond) => whenMatches(cond, active, answers))
    if (ok) active.add(question.key)
  }
  return active
}

const decimalPattern = /^[+-]?(\d+(\.\d+)?|\.\d+)([eE][+-]?\d+)?$/

const formatNumber = (value: number): string => String(Object.is(value, -0) ? 0 : value)

export const validateNumber = (question: Question, raw: string): string | null => {
  const trimmed = raw.trim()
  if (trimmed === '') return null
  const spec = question.number
  const integer = spec?.integer ?? false
  if (!decimalPattern.test(trimmed)) return integer ? 'Enter a whole number' : 'Enter a number'
  const value = Number(trimmed)
  if (!Number.isFinite(value)) return integer ? 'Enter a whole number' : 'Enter a number'
  if (integer && !Number.isInteger(value)) return 'Enter a whole number'
  const min = spec?.min ?? null
  const max = spec?.max ?? null
  if (min !== null && max !== null && (value < min || value > max))
    return `Must be between ${formatNumber(min)} and ${formatNumber(max)}`
  if (min !== null && value < min) return `Must be at least ${formatNumber(min)}`
  if (max !== null && value > max) return `Must be at most ${formatNumber(max)}`
  return null
}

export const numberHint = (question: Question): string => {
  const spec = question.number
  const integer = spec?.integer ?? false
  const min = spec?.min ?? null
  const max = spec?.max ?? null
  const range =
    min !== null && max !== null
      ? `${formatNumber(min)}–${formatNumber(max)}`
      : min !== null
        ? `At least ${formatNumber(min)}`
        : max !== null
          ? `At most ${formatNumber(max)}`
          : ''
  if (integer && range) return `Whole number · ${range}`
  if (integer) return 'Whole number'
  return range
}

export const recommendedAnswers = (ask: PhoneAsk, draft: Draft = emptyDraft): ReadonlyArray<Answer> => {
  const simulated: Record<string, ChoiceAnswer> = { ...draft.answers }
  const active = new Set<string>()
  const out: Array<Answer> = []
  for (const question of questionsOf(ask)) {
    const ok =
      question.when.length === 0 || question.when.every((cond) => whenMatches(cond, active, simulated))
    if (!ok) continue
    active.add(question.key)
    const recommended = question.recommended
    if (!recommended) continue
    if (question.kind === 'text' || question.kind === 'number') {
      out.push({ ...emptyAnswer(question.key), text: recommended })
    } else if (question.kind === 'one' || question.kind === 'any') {
      const picked = { ...emptyAnswer(question.key), picked: [recommended] }
      simulated[question.key] = picked
      out.push(picked)
    }
  }
  return out
}

const readyIds = (attachments: ReadonlyArray<AskAttachment>): ReadonlyArray<string> =>
  attachments.filter((item) => item.status === 'ready').map((item) => item.id)

export const activeAskAttachments = (ask: PhoneAsk, draft: Draft): ReadonlyArray<AskAttachment> => {
  const active = activeQuestions(ask, draft.answers)
  const ofQuestions = questionsOf(ask).flatMap((question) =>
    active.has(question.key) && question.kind === 'file'
      ? (draft.answers[question.key]?.attachments ?? [])
      : [],
  )
  return [...ofQuestions, ...draft.attachments]
}

export const draftAnswers = (ask: PhoneAsk, draft: Draft): ReadonlyArray<HomeGatewayAskAnswer> => {
  const active = activeQuestions(ask, draft.answers)
  return questionsOf(ask).flatMap((question) => {
    if (!active.has(question.key)) return []
    const answer = draft.answers[question.key]
    if (!answer) return []
    const other = answer.other.trim()
    const text = answer.text.trim()
    const attachments = question.kind === 'file' ? readyIds(answer.attachments) : []
    if (answer.picked.length === 0 && !other && !text && attachments.length === 0) return []
    const taken = takenProposal(answer)
    return [
      {
        key: question.key,
        picked: [...answer.picked],
        ...(other ? { other } : {}),
        ...(text ? { text } : {}),
        ...(attachments.length > 0 ? { attachments: [...attachments] } : {}),
        ...(taken ? { artifact: { artifact_id: taken.artifactId, version: taken.version } } : {}),
      },
    ]
  })
}

export const draftNoteAttachments = (draft: Draft): ReadonlyArray<string> => readyIds(draft.attachments)

export const draftArtifactsSeen = (draft: Draft): ReadonlyArray<HomeGatewayAskAnswerArtifact> =>
  Object.entries(draft.artifactsSeen)
    .toSorted(([a], [b]) => a.localeCompare(b))
    .map(([artifact_id, version]) => ({ artifact_id, version }))

export const draftSendable = (ask: PhoneAsk, draft: Draft): boolean => {
  const active = activeQuestions(ask, draft.answers)
  for (const question of questionsOf(ask)) {
    if (!active.has(question.key) || question.kind !== 'number') continue
    if (validateNumber(question, draft.answers[question.key]?.text ?? '') !== null) return false
  }
  if (activeAskAttachments(ask, draft).some((item) => item.status !== 'ready')) return false
  return (
    draftAnswers(ask, draft).length > 0 || draft.note.trim() !== '' || draftNoteAttachments(draft).length > 0
  )
}

export const draftDismisses = (ask: PhoneAsk, draft: Draft): boolean =>
  ask.tooLarge === null &&
  questionsOf(ask).length === 0 &&
  draft.note.trim() === '' &&
  draft.attachments.length === 0

export const askKey = (pairingId: string, askId: string) => `${pairingId}/${askId}`

export const askFrom = (ask: PhoneAsk, sessionTitle: string | undefined): string => {
  if (ask.seedSlug || ask.seedTitle) return ask.seedSlug ?? ask.seedTitle ?? ''
  if (ask.crewMember) return ask.crewMember
  if (ask.chief) return 'chief'
  return sessionTitle ?? 'an agent'
}
