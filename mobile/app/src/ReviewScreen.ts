import { Pressable } from '@effect/ui-native/kit'
import * as Native from '@effect/ui-native/Native'
import * as Command from '@effect/ui/Command'
import { counted } from 'attn-phone-core/chat/words'
import { homePlansApi } from 'attn-phone-core/link'
import {
  partOfMark,
  revisedPlan,
  splitFrontmatter,
  withoutChanges,
  type PartText,
  type PlanPart,
  type RevisedPlan,
} from 'attn-phone-core/plans'
import { Effect, Schema } from 'effect'
import { passageWords } from './CommentBar'
import { ParsedMarkdown, plainContext, pressLink, type Block, type MarkdownContext } from './Markdown'
import { idsInText, mentionedIn, mentionsShown, wordsShown } from './mentions'
import {
  AppMessage,
  PlanRead,
  Planned,
  Zoom,
  isOwnerMessage,
  type KeptReview,
  type MarkEdit,
  type MarkKind,
  type OwnerModel,
  type PlanMark,
  type SentMark,
} from './model'
import { Owner } from './Owner'
import { Page, ZoomView, diagramShown, pageScroll, paletteOf, zoomAfter, zoomWidths } from './Page'
import { ReadPlan, isEditing, planKey, reviewOf, saysEnough, takesReviews } from './planReviews'
import { Placed, keepsPlace, showPlaced } from './readingPlace'
import { mounted, navigationOf } from './routes'
import {
  Alert,
  PrimaryButton,
  QuietButton,
  chatDark,
  chatLight,
  readable,
  type ChatPalette,
  type H,
} from './ui'

const pageOf = (plan: Planned) => `review/${planKey(plan)}`

export class GoToMark extends Command.Service<GoToMark>()('attn/GoToMark', {
  args: { page: Schema.String, id: Schema.String },
  success: Schema.Void,
}) {
  static readonly layer = this.toLayer(
    Effect.succeed(({ page, id }) => Effect.sync(() => showPlaced(page, id))),
  )
}

const kindName: Record<MarkKind, string> = { change: 'Change', remove: 'Remove', question: 'Question' }

const kindAsks: Record<MarkKind, string> = {
  change: 'What should change?',
  remove: 'Why? You can leave this empty',
  question: 'What do you want to know?',
}

type Quoted = Pick<PlanMark, 'quote' | 'line'>

type Read = { readonly plan: RevisedPlan; readonly above: number; readonly aboveBefore: number }

const linesOf = (text: string) => {
  const { above, body } = splitFrontmatter(text)
  return { body, above: above === '' ? 0 : text.slice(0, text.length - body.length).split('\n').length - 1 }
}

const readOf = ({ text, review }: PlanRead): Read => {
  const [now, before] = [linesOf(text), linesOf(review?.text ?? text)]
  return { plan: revisedPlan(before.body, now.body), above: now.above, aboveBefore: before.above }
}

const partOf = ({ plan, above, aboveBefore }: Read, mark: Quoted, first: 'before' | 'now') =>
  partOfMark(plan, { quote: mark.quote, line: mark.line - (first === 'now' ? above : aboveBefore) }, first)

type Placing<M> = { readonly at: ReadonlyMap<number, ReadonlyArray<M>>; readonly loose: ReadonlyArray<M> }

const placing = <M extends Quoted>(read: Read, marks: ReadonlyArray<M>, first: 'before' | 'now') => {
  const at = new Map<number, Array<M>>()
  const loose: Array<M> = []
  for (const mark of marks) {
    const part = partOf(read, mark, first)
    if (part === null) loose.push(mark)
    else at.set(part.index, [...(at.get(part.index) ?? []), mark])
  }
  return { at, loose } satisfies Placing<M>
}

const chatPaletteOf = (dark: boolean) => (dark ? chatDark : chatLight)

const greenWash = (palette: ChatPalette) => `${palette.added}22`

const Card = (h: H, palette: ChatPalette, mark: PlanMark, number: number, color: string, isLoose: boolean) =>
  h.view
    .style({ borderLeftWidth: 3, borderLeftColor: color, paddingLeft: 10, paddingVertical: 4, gap: 3 })
    .children(
      isLoose
        ? h.text
            .prop('testID', 'review-lost-part')
            .prop('numberOfLines', 3)
            .style({ fontSize: 14, lineHeight: 19, color: palette.muted })
            .children(passageWords(mark.quote))
        : null,
      h.text
        .style({ fontSize: 15, lineHeight: 21, color: palette.text })
        .children(
          h.text
            .style({ fontWeight: '600', color: palette.removed })
            .children(`${number}. ${kindName[mark.kind]}`),
          mark.text === '' ? '' : ` ${mark.text}`,
        ),
    )

const DraftCard = (h: H, palette: ChatPalette, mark: PlanMark, number: number, isLoose: boolean) =>
  Pressable(h, {
    onPress: AppMessage.PressedMark({ id: mark.id }),
    props: { pressedStyle: { opacity: 0.5 } },
  })
    .key(mark.id)
    .prop('testID', 'review-mark')
    .prop('accessible', true)
    .prop('accessibilityRole', 'button')
    .prop(
      'accessibilityLabel',
      `${kindName[mark.kind]}: ${mark.text || 'no words'}. Change or delete this mark`,
    )
    .style({ minHeight: 36, justifyContent: 'center' })
    .children(Card(h, palette, mark, number, palette.removed, isLoose))

const answerOf = ({ answer, needsUser }: SentMark) => {
  if (answer === null) return { lead: 'Sent. No answer yet.', words: '', isSettled: false }
  return needsUser
    ? { lead: 'Needs you:', words: ` ${answer}`, isSettled: false }
    : { lead: '✓', words: ` ${answer}`, isSettled: true }
}

const SentCard = (
  h: H,
  palette: ChatPalette,
  page: string,
  mark: SentMark,
  number: number,
  isLoose: boolean,
) => {
  const { lead, words, isSettled } = answerOf(mark)
  const color = isSettled ? palette.added : mark.answer === null ? palette.muted : palette.removed
  return h.view
    .key(mark.id)
    .prop('testID', 'review-answer')
    .onMount(Placed({ page, name: mark.id }))
    .children(
      Card(h, palette, mark, number, color, isLoose).children(
        h.text
          .style({ fontSize: 15, lineHeight: 21, color: palette.text })
          .children(h.text.style({ fontWeight: '600', color }).children(lead), words),
      ),
    )
}

type Drawing = Pick<OwnerModel, 'homes' | 'lookedUp' | 'words' | 'logos' | 'dark' | 'os' | 'diagrams'>

const samePart = (a: PlanPart | null, b: PlanPart | undefined) => a !== null && a.index === b?.index

const Loose = (h: H, palette: ChatPalette, cards: ReadonlyArray<Block>) =>
  cards.length === 0
    ? null
    : h.view
        .key('loose')
        .prop('testID', 'review-loose')
        .style({ gap: 8 })
        .children(
          h.text
            .style({ fontSize: 14, lineHeight: 19, color: palette.muted })
            .children('The plan no longer holds the paragraphs of these marks:'),
          ...cards,
        )

const LazyPlan = (
  h: H,
  ...drawn: Parameters<typeof drawPlan> extends [H, ...infer Rest] ? Rest : never
): any => h.lazy(drawPlan, ...drawn)

const drawPlan = (
  h: H,
  props: Planned,
  page: PlanRead,
  drafts: ReadonlyArray<PlanMark>,
  chosen: string | null,
  isLocked: boolean,
  hidesChanges: boolean,
  homes: Drawing['homes'],
  lookedUp: Drawing['lookedUp'],
  words: Drawing['words'],
  logos: Drawing['logos'],
  diagrams: Drawing['diagrams'],
  dark: boolean,
  os: string,
) => {
  const owner = { homes, lookedUp, words, logos, diagrams, dark, os }
  const palette = chatPaletteOf(dark)
  const read = readOf(page)
  const sentMarks = page.review?.marks ?? []
  const sent = placing(read, sentMarks, 'before')
  const draft = placing(read, drafts, 'now')
  const edited = chosen === null ? null : partOf(read, JSON.parse(chosen) as Quoted, 'now')
  const DraftOf = (isLoose: boolean) => (mark: PlanMark) =>
    DraftCard(h, palette, mark, drafts.indexOf(mark) + 1, isLoose)
  const SentOf = (isLoose: boolean) => (mark: SentMark) =>
    SentCard(h, palette, pageOf(props), mark, sentMarks.indexOf(mark) + 1, isLoose)
  const shown = hidesChanges ? withoutChanges(read.plan, new Set(sent.at.keys())) : read.plan.shown

  const passage: MarkdownContext['passage'] = (key, node, blocks) => {
    const part = node.data?.part
    const isOld = node.data?.change === 'old'
    if (part === undefined)
      return isOld
        ? [
            h.view
              .key(key)
              .prop('testID', 'review-old-block')
              .style({ borderLeftWidth: 3, borderLeftColor: palette.removed, paddingLeft: 10, opacity: 0.55 })
              .children(...blocks),
          ]
        : blocks
    const text: PartText | undefined = part.now === null ? undefined : read.plan.now[part.now]
    const [drafted, answered] = [draft.at.get(part.index) ?? [], sent.at.get(part.index) ?? []]
    const isChosen = samePart(edited, part)
    const isMarked = isChosen || drafted.length > 0
    const isChanged = part.isChanged && !hidesChanges
    const side = isMarked
      ? palette.removed
      : isChanged
        ? part.now === null
          ? palette.removed
          : palette.added
        : null
    const look = {
      gap: 10,
      marginLeft: -10,
      marginRight: -6,
      paddingLeft: 7,
      paddingRight: 6,
      paddingVertical: 5,
      borderRadius: 6,
      borderLeftWidth: 3,
      borderLeftColor: side ?? 'transparent',
      backgroundColor: isMarked ? palette.errorFill : 'transparent',
    }
    const press =
      text === undefined || isLocked
        ? null
        : AppMessage.PressedPlanPart({ quote: text.quote, line: text.line + read.above })
    const isDiagram = node.type === 'code' && node.lang === 'mermaid'
    const testID = isMarked ? 'review-part-marked' : isChanged ? 'review-part-changed' : 'review-part'
    return [
      (press === null || isDiagram ? h.view : Pressable(h, { onPress: press }).prop('accessible', false))
        .key(key)
        .prop('testID', testID)
        .style(look)
        .children(
          ...blocks,
          press !== null && isDiagram
            ? h.view
                .key('mark-diagram')
                .style({ flexDirection: 'row' })
                .children(QuietButton(h, palette, 'Mark this diagram', press))
            : null,
        ),
      ...(drafted.length + answered.length === 0
        ? []
        : [
            h.view
              .key(`${key}/marks`)
              .style({ gap: 6, marginBottom: 4 })
              .children(...answered.map(SentOf(false)), ...drafted.map(DraftOf(false))),
          ]),
    ]
  }

  return h.view
    .prop('testID', 'review-plan')
    .style({ gap: 14 })
    .children(
      Loose(h, palette, [...sent.loose.map(SentOf(true)), ...draft.loose.map(DraftOf(true))]),
      ParsedMarkdown(
        h,
        {
          ...plainContext(
            palette,
            diagramShown(owner),
            mentionsShown(owner, props.pairingId),
            wordsShown(owner, props.pairingId),
            pressLink(
              props.seedId === undefined
                ? { pairingId: props.pairingId, notebook: props.note ?? '' }
                : { pairingId: props.pairingId, seedId: props.seedId },
            ),
          ),
          passage,
          changes: {
            old: { color: palette.removed, textDecorationLine: 'line-through' },
            new: { color: palette.added, backgroundColor: greenWash(palette) },
          },
        },
        shown,
      ),
    )
}

const Summary = (h: H, palette: ChatPalette, page: PlanRead, hidesChanges: boolean) => {
  const marks = page.review?.marks ?? []
  const waiting = marks.filter(({ answer }) => answer === null).length
  const open = marks.filter(({ answer, needsUser }) => answer !== null && needsUser)
  const settled = marks.length - waiting - open.length
  const isRevised = page.review !== null && page.review.text !== page.text
  const [next] = open
  if (marks.length === 0) return null
  const words = [
    ...(settled === 0 ? [] : [`${settled} settled`]),
    ...(open.length === 0 ? [] : [`${open.length} ${open.length === 1 ? 'needs' : 'need'} you`]),
    ...(waiting === 0 ? [] : [`${waiting} without an answer yet`]),
  ]
  return h.view
    .key('summary')
    .prop('testID', 'review-summary')
    .style({
      backgroundColor: palette.surface,
      borderWidth: 1,
      borderColor: palette.line,
      borderRadius: 12,
      paddingVertical: 12,
      paddingHorizontal: 14,
      gap: 8,
    })
    .children(
      h.text
        .key('counts')
        .style({ fontSize: 16, fontWeight: '600', color: palette.text })
        .children(words.join(' · ')),
      next === undefined
        ? null
        : h.text
            .key('how')
            .style({ fontSize: 14, lineHeight: 19, color: palette.muted })
            .children('To reply, tap the paragraph and add a mark.'),
      next === undefined && !isRevised
        ? null
        : h.view
            .key('actions')
            .style({ flexDirection: 'row', flexWrap: 'wrap', gap: 20, minHeight: 28, alignItems: 'center' })
            .children(
              next === undefined
                ? null
                : QuietButton(h, palette, 'Go to it', AppMessage.PressedGoToMark({ id: next.id })).key('go'),
              isRevised
                ? QuietButton(
                    h,
                    palette,
                    hidesChanges ? 'Show changes' : 'Hide changes',
                    AppMessage.PressedShowChanges({ shows: hidesChanges }),
                  ).key('changes')
                : null,
            ),
    )
}

const Editor = (h: H, palette: ChatPalette, plan: Planned, edit: MarkEdit) => {
  const { id } = edit
  const Kind = (kind: MarkKind) => {
    const isChosen = edit.kind === kind
    return Pressable(h, {
      onPress: AppMessage.EditedMark({ plan, edit: { ...edit, kind } }),
      props: { pressedStyle: { opacity: 0.6 } },
    })
      .key(kind)
      .prop('accessible', true)
      .prop('accessibilityRole', 'button')
      .prop('accessibilityLabel', kindName[kind])
      .prop('accessibilityState', { selected: isChosen })
      .style({
        minHeight: 44,
        paddingHorizontal: 15,
        justifyContent: 'center',
        borderRadius: 22,
        borderWidth: 1,
        borderColor: isChosen ? palette.removed : palette.line,
        backgroundColor: isChosen ? palette.removed : palette.surface,
      })
      .children(
        h.text
          .style({ fontSize: 15, fontWeight: '600', color: isChosen ? palette.page : palette.text })
          .children(kindName[kind]),
      )
  }
  return [
    h.text
      .key('quote')
      .prop('testID', 'review-quote')
      .prop('numberOfLines', 2)
      .style({ fontSize: 14, lineHeight: 19, color: palette.muted })
      .children(passageWords(edit.quote)),
    h.view
      .key('kinds')
      .style({ flexDirection: 'row', flexWrap: 'wrap', gap: 8 })
      .children(Kind('change'), Kind('remove'), Kind('question')),
    h.input
      .key('words')
      .value(edit.text)
      .placeholder(kindAsks[edit.kind])
      .prop('multiline', true)
      .prop('accessibilityLabel', 'Words for the mark')
      .prop('placeholderTextColor', palette.muted)
      .style({
        minHeight: 72,
        maxHeight: 154,
        paddingVertical: 10,
        paddingHorizontal: 12,
        fontSize: 16,
        lineHeight: 22,
        textAlignVertical: 'top',
        color: palette.text,
        backgroundColor: palette.surface,
        borderWidth: 1,
        borderColor: palette.line,
        borderRadius: 10,
      })
      .on('input', ({ value }) => AppMessage.EditedMark({ plan, edit: { ...edit, text: value } })),
    h.view
      .key('actions')
      .style({ flexDirection: 'row', alignItems: 'center', gap: 20 })
      .children(
        PrimaryButton(
          h,
          palette,
          id === null ? 'Add mark' : 'Save',
          AppMessage.PressedKeepMark({ plan, id: crypto.randomUUID() }),
          !saysEnough(edit),
        ).key('keep'),
        id === null
          ? null
          : QuietButton(h, palette, 'Delete', AppMessage.PressedDeleteMark({ plan, id })).key('delete'),
        QuietButton(h, palette, 'Cancel', AppMessage.EditedMark({ plan, edit: null })).key('cancel'),
      ),
  ]
}

const Sending = (
  h: H,
  palette: ChatPalette,
  owner: OwnerModel,
  review: KeptReview,
  homeName: string,
  online: boolean,
) => {
  const marks = counted(review.marks.length, 'mark', 'marks')
  return h.text
    .key('sending')
    .prop('testID', 'review-sending')
    .style({ fontSize: 14, lineHeight: 19, color: palette.muted })
    .children(
      online
        ? `Sending ${marks}…`
        : owner.unstoredReviews.includes(planKey(review.plan))
          ? `This phone could not store your marks. Keep attn open until ${homeName} is back, or they are lost.`
          : `Your ${marks} are kept on this phone. They are sent when ${homeName} is back.`,
    )
}

/** The marks that need the person and that these marks reply to, or whose paragraph the person can no longer mark. */
const settledBy = (page: PlanRead, marks: ReadonlyArray<PlanMark>) => {
  const read = readOf(page)
  const replied = new Set(marks.map((mark) => partOf(read, mark, 'now')?.index))
  return (page.review?.marks ?? []).flatMap((sent) => {
    if (!sent.needsUser) return []
    const part = partOf(read, sent, 'before')
    return part === null || part.now === null || replied.has(part.index) ? [sent.id] : []
  })
}

const Foot = (h: H, owner: OwnerModel, plan: Planned, page: PlanRead | null) => {
  const palette = chatPaletteOf(owner.dark)
  const home = owner.homes.find(({ pairing }) => pairing.id === plan.pairingId)
  const review = reviewOf(owner, plan)
  if (home === undefined || (page === null && review.sending === null)) return null
  const { marks, edit, sending, refusal } = review
  const frame = h.view.key('review-bar').prop('testID', 'review-bar').style({
    borderTopWidth: 1,
    borderTopColor: palette.line,
    backgroundColor: palette.page,
    paddingHorizontal: 16,
    paddingTop: 10,
    paddingBottom: 10,
  })
  const inside = h.view.style({ ...readable, gap: 10 })
  if (sending !== null || page === null)
    return frame.children(
      inside.children(Sending(h, palette, owner, review, home.pairing.homeName, home.status === 'online')),
    )
  if (edit !== null) return frame.children(inside.children(...Editor(h, palette, plan, edit)))
  const { length } = marks
  return frame.children(
    inside.children(
      refusal === '' ? null : h.view.key('refusal').children(Alert(h, palette, `Not sent: ${refusal}`)),
      page.noReceiver === '' ? null : h.view.key('no-receiver').children(Alert(h, palette, page.noReceiver)),
      owner.unstoredReviews.includes(planKey(plan)) && length > 0
        ? h.view
            .key('unstored')
            .children(
              Alert(h, palette, 'This phone could not store your marks. Send them before you close attn.'),
            )
        : null,
      h.view
        .key('send')
        .style({ flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: 12 })
        .children(
          h.text
            .key('hint')
            .prop('testID', 'review-hint')
            .style({ flex: 1, fontSize: 14, lineHeight: 19, color: palette.muted })
            .children(
              length === 0
                ? 'Tap a part of the plan to mark it.'
                : `Not sent yet${page.goesTo === '' ? '' : `. Goes to ${page.goesTo}`}`,
            ),
          length === 0
            ? null
            : PrimaryButton(
                h,
                palette,
                `Send ${counted(length, 'mark', 'marks')}`,
                AppMessage.PressedSendReview({
                  plan,
                  id: crypto.randomUUID(),
                  text: page.text,
                  settles: settledBy(page, marks),
                }),
                page.noReceiver !== '',
              ).key('send-marks'),
        ),
    ),
  )
}

const PlanPage = Schema.Union([
  Schema.Struct({ status: Schema.Literal('loading') }),
  Schema.Struct({ status: Schema.Literal('failed'), message: Schema.String }),
  Schema.Struct({ status: Schema.Literal('loaded'), read: PlanRead }),
])
type PlanPage = typeof PlanPage.Type

/** What the plan was read for: a home that answers, and how often the plan or its review changed there. */
const readingOf = (owner: OwnerModel, plan: Planned): string | null => {
  const home = owner.homes.find(({ pairing }) => pairing.id === plan.pairingId)
  if (!takesReviews(home)) return null
  const seed = plan.seedId === undefined ? 0 : (owner.seedChanges[`${plan.pairingId} ${plan.seedId}`] ?? 0)
  return JSON.stringify([seed, owner.reviewChanges[planKey(plan)] ?? 0])
}

const visualsOf = (page: PlanPage, pairingId: string) => {
  if (page.status !== 'loaded') return { markdowns: [], diagrams: [], mentioned: [], ages: true }
  const { text, review } = page.read
  return {
    markdowns: [text, ...(review === null ? [] : [review.text])].map((one) => splitFrontmatter(one).body),
    diagrams: [],
    mentioned: mentionedIn(pairingId, idsInText(text)),
    ages: true,
  }
}

const Unread = (h: H, owner: OwnerModel, plan: Planned, page: PlanPage) => {
  const palette = paletteOf(owner)
  const home = owner.homes.find(({ pairing }) => pairing.id === plan.pairingId)
  if (home === undefined)
    return Alert(h, palette, 'This phone is no longer paired with the home of this plan.')
  const { homeName } = home.pairing
  if (home.api > 0 && home.api < homePlansApi)
    return Alert(
      h,
      palette,
      `attn on ${homeName} is too old to take a review from a phone. Update it to the latest attn.`,
    )
  if (page.status === 'failed' && home.status === 'online')
    return h.view
      .style({ gap: 12 })
      .children(
        Alert(h, palette, page.message),
        QuietButton(h, palette, 'Try again', AppMessage.PressedRetryPlan()),
      )
  return h.text
    .style({ fontSize: 14, lineHeight: 20, color: palette.muted })
    .children(home.status === 'online' ? 'Opening…' : `The plan opens when ${homeName} is connected.`)
}

export const ReviewScreen = Native.component({
  name: 'Review',
  props: Planned,
  model: Schema.Struct({
    page: PlanPage,
    readFor: Schema.NullOr(Schema.String),
    hidesChanges: Schema.Boolean,
    zoom: Schema.NullOr(Zoom),
    zoomWidth: Schema.NullOr(Schema.Finite),
  }),
  message: AppMessage,
  reads: {
    owner: {
      owner: Owner,
      onChange: () => AppMessage.ChangedOwner(),
      report: ({ page }, { pairingId }) => visualsOf(page, pairingId),
    },
  },
}).make({
  init: ($) =>
    $.set({
      page: { status: 'loading' },
      readFor: null,
      hidesChanges: false,
      zoom: null,
      zoomWidth: null,
    }).run(mounted),
  update: ($, message) => {
    const zoom = zoomAfter(message)
    if (zoom) return $.evolve(zoom)
    const plan = $.props
    switch (message._tag) {
      case 'Mounted':
      case 'ChangedOwner': {
        const readFor = readingOf($.reads.owner, plan)
        if (readFor === $.model.readFor) return $.model
        return $.evolve({ readFor }).run(...(readFor === null ? [] : [ReadPlan.make({ plan })]))
      }
      case 'ReadPlan':
        return $.evolve({ page: { status: 'loaded', read: message.read } })
      case 'FailedReadPlan':
        return $.model.page.status === 'loaded'
          ? $.model
          : $.evolve({ page: { status: 'failed', message: message.message } })
      case 'PressedRetryPlan':
        return $.evolve({ page: { status: 'loading' } }).run(ReadPlan.make({ plan }))
      case 'PressedPlanPart': {
        const { quote, line } = message
        if (isEditing(reviewOf($.reads.owner, plan))) return $.model
        return $.send(
          Owner,
          AppMessage.EditedMark({ plan, edit: { id: null, kind: 'change', quote, line, text: '' } }),
        )
      }
      case 'PressedMark': {
        const review = reviewOf($.reads.owner, plan)
        const mark = review.marks.find(({ id }) => id === message.id)
        if (mark === undefined || isEditing(review)) return $.model
        return $.send(Owner, AppMessage.EditedMark({ plan, edit: mark }))
      }
      case 'PressedShowChanges':
        return $.evolve({ hidesChanges: !message.shows })
      case 'PressedGoToMark':
        return $.run(GoToMark.make({ page: pageOf(plan), id: message.id }).pipe(Command.asNoop))
      default: {
        const go = navigationOf(message)
        return go ? $.run(go) : isOwnerMessage(message) ? $.send(Owner, message) : $.model
      }
    }
  },
  subscriptions: ({ model }) => [model.zoom !== null && zoomWidths],
  view: (h, { page, hidesChanges, zoom, zoomWidth }) => {
    const owner = h.reads.owner
    const palette = chatPaletteOf(owner.dark)
    const plan = h.props
    const review = reviewOf(owner, plan)
    const read = page.status === 'loaded' ? page.read : null
    const { homes, lookedUp, words, logos, diagrams, dark, os } = owner
    const edit = review.edit
    return h.view.style({ flex: 1 }).children(
      Page(
        h,
        owner,
        { back: '‹ Back' },
        keepsPlace(pageScroll(h, false), pageOf(plan)).children(
          h.view
            .prop('testID', 'review-screen')
            .style({ gap: 14, paddingTop: 4 })
            .children(
              read === null
                ? Unread(h, owner, plan, page)
                : h.text
                    .key('title')
                    .prop('accessibilityRole', 'header')
                    .style({ fontSize: 13, color: palette.muted })
                    .children(read.title),
              read === null ? null : Summary(h, palette, read, hidesChanges),
              read === null
                ? null
                : LazyPlan(
                    h,
                    plan,
                    read,
                    review.marks,
                    edit === null ? null : JSON.stringify({ quote: edit.quote, line: edit.line }),
                    review.sending !== null,
                    hidesChanges,
                    homes,
                    lookedUp,
                    words,
                    logos,
                    diagrams,
                    dark,
                    os,
                  ),
            ),
        ),
        Foot(h, owner, plan, read),
      ),
      ZoomView(h, owner, zoom, zoomWidth),
    )
  },
})
