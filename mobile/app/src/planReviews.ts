import * as Command from '@effect/ui/Command'
import { counted } from 'attn-phone-core/chat/words'
import { homePlansApi } from 'attn-phone-core/link'
import type { Home } from 'attn-phone-core/queue'
import { Effect, Schema } from 'effect'
import {
  AppMessage,
  KeptReview,
  OwnerMessage,
  Planned,
  type MarkEdit,
  type MarkKind,
  type OwnerModel,
  type PlanMark,
} from './model'
import { paletteOf } from './Page'
import { Phone } from './Phone'
import { QuietButton, type H } from './ui'

export const plansOf = (pairingId: string) => `${pairingId} `

const homePlan = ({ seedId, note }: Planned) => (seedId === undefined ? { note } : { seed_id: seedId })

export const planKey = (plan: Planned) => `${plansOf(plan.pairingId)}${JSON.stringify(homePlan(plan))}`

export const takesReviews = (home: Home | undefined): home is Home =>
  home?.status === 'online' && home.api >= homePlansApi

const noMarks: ReadonlyArray<PlanMark> = []

export const reviewOf = (model: Pick<OwnerModel, 'reviews'>, plan: Planned): KeptReview =>
  model.reviews[planKey(plan)] ?? {
    kind: 'review',
    plan,
    marks: noMarks,
    edit: null,
    sending: null,
    refusal: '',
  }

/** Whether the mark says enough: only a removal speaks for itself. */
export const saysEnough = ({ kind, text }: Pick<MarkEdit, 'kind' | 'text'>) =>
  kind === 'remove' || text.trim() !== ''

export class SendReview extends Command.Service<SendReview>()('attn/SendReview', {
  args: { review: KeptReview, id: Schema.String, text: Schema.String, settles: Schema.Array(Schema.String) },
  success: OwnerMessage,
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      return ({ review: { plan, marks }, id, text, settles }) => {
        const answered = (outcome: 'sent' | 'refused' | 'lost', said = '') =>
          OwnerMessage.AnsweredReview({ plan, id, outcome, said })
        return phone
          .request(plan.pairingId, {
            cmd: 'plan_review_send',
            id,
            plan: homePlan(plan),
            text,
            marks,
            settles,
          })
          .pipe(
            Effect.match({
              onSuccess: (reply) => {
                if (reply.event !== 'plan_review_send_result')
                  return answered('refused', `the home answered ${reply.event}`)
                return reply.error === undefined ? answered('sent') : answered('refused', reply.error)
              },
              onFailure: () => answered('lost'),
            }),
          )
      }
    }),
  )
}

export class KeepReview extends Command.Service<KeepReview>()('attn/KeepReview', {
  args: { plan: Planned, key: Schema.String, review: Schema.NullOr(KeptReview) },
  success: OwnerMessage,
  mode: 'queue',
  group: ['key'],
}) {
  static readonly layer = this.toLayer(
    Effect.map(
      Phone,
      (phone) =>
        ({ plan, key, review }) =>
          Effect.map(phone.keepReview(plan.pairingId, key, review), (isStored) =>
            OwnerMessage.StoredReview({ plan, isStored }),
          ),
    ),
  )
}

const knownKinds: ReadonlyArray<string> = ['change', 'remove', 'question'] satisfies ReadonlyArray<MarkKind>

export class ReadPlan extends Command.Service<ReadPlan>()('attn/ReadPlan', {
  args: { plan: Planned },
  success: AppMessage,
  mode: 'switch',
}) {
  static readonly layer = this.toLayer(
    Effect.gen(function* () {
      const phone = yield* Phone
      const failed = (message: string) => AppMessage.FailedReadPlan({ message })
      return ({ plan }) =>
        phone.request(plan.pairingId, { cmd: 'plan_get', plan: homePlan(plan) }).pipe(
          Effect.match({
            onSuccess: (reply) => {
              if (reply.event !== 'plan_read') return failed(`the home answered ${reply.event}`)
              if (reply.error !== undefined) return failed(reply.error)
              const { title, text, goes_to: goesTo, no_receiver: noReceiver = '', review } = reply
              return AppMessage.ReadPlan({
                read: {
                  title,
                  text,
                  goesTo,
                  noReceiver,
                  review:
                    review === undefined
                      ? null
                      : {
                          text: review.text,
                          marks: review.marks.map(({ mark, answer = null, needs_user: needsUser }) => ({
                            id: mark.id,
                            kind: knownKinds.includes(mark.kind) ? (mark.kind as MarkKind) : 'change',
                            quote: mark.quote,
                            line: mark.line,
                            text: mark.text,
                            answer,
                            needsUser,
                          })),
                        },
                },
              })
            },
            onFailure: ({ message }) => failed(message),
          }),
        )
    }),
  )
}

type Out = {
  readonly model: OwnerModel
  readonly commands: ReadonlyArray<ReturnType<typeof SendReview.make> | ReturnType<typeof KeepReview.make>>
}

const kept = (model: OwnerModel, review: KeptReview): Out => {
  const { plan } = review
  const key = planKey(plan)
  const isEmpty = review.marks.length === 0 && review.edit === null
  const { [key]: _, ...others } = model.reviews
  return {
    model: { ...model, reviews: isEmpty ? others : { ...others, [key]: review } },
    commands: [KeepReview.make({ plan, key, review: isEmpty ? null : review })],
  }
}

const homeOf = (model: OwnerModel, { pairingId }: Planned) =>
  model.homes.find(({ pairing }) => pairing.id === pairingId)

const sendable = (model: OwnerModel, review: KeptReview) =>
  review.sending !== null && takesReviews(homeOf(model, review.plan))
    ? [SendReview.make({ review, ...review.sending })]
    : []

/** The reviews that wait for a home that just answered. */
export const waitingReviews = (model: OwnerModel, pairingId: string) =>
  Object.values(model.reviews)
    .filter(({ plan }) => plan.pairingId === pairingId)
    .flatMap((review) => sendable(model, review))

const whileUnsent = (model: OwnerModel, plan: Planned, change: (review: KeptReview) => KeptReview): Out => {
  const review = reviewOf(model, plan)
  return review.sending === null ? kept(model, { ...change(review), refusal: '' }) : { model, commands: [] }
}

/** Whether the review holds an edit that is not in its marks yet. */
export const isEditing = ({ marks, edit }: KeptReview) => {
  if (edit === null) return false
  const mark = marks.find(({ id }) => id === edit.id)
  return edit.text.trim() !== (mark?.text ?? '') || edit.kind !== (mark?.kind ?? 'change')
}

export const editedMark = (model: OwnerModel, plan: Planned, edit: MarkEdit | null) =>
  whileUnsent(model, plan, (review) => ({ ...review, edit }))

export const keptMark = (model: OwnerModel, plan: Planned, id: string) =>
  whileUnsent(model, plan, (review) => {
    const { edit } = review
    if (edit === null || !saysEnough(edit)) return review
    const mark: PlanMark = { ...edit, id: edit.id ?? id, text: edit.text.trim() }
    const others = review.marks.filter((other) => other.id !== mark.id)
    const after = others.findIndex(({ line }) => line > mark.line)
    const at = after < 0 ? others.length : after
    return { ...review, edit: null, marks: [...others.slice(0, at), mark, ...others.slice(at)] }
  })

export const deletedMark = (model: OwnerModel, plan: Planned, id: string) =>
  whileUnsent(model, plan, (review) => ({
    ...review,
    edit: null,
    marks: review.marks.filter((mark) => mark.id !== id),
  }))

export const sentReview = (
  model: OwnerModel,
  plan: Planned,
  sending: NonNullable<KeptReview['sending']>,
): Out => {
  const review = reviewOf(model, plan)
  if (review.sending !== null || review.marks.length === 0) return { model, commands: [] }
  const sent: KeptReview = { ...review, edit: null, sending, refusal: '' }
  const out = kept(model, sent)
  return { model: out.model, commands: [...out.commands, ...sendable(out.model, sent)] }
}

export const changedReview = (model: OwnerModel, plan: Planned): OwnerModel => {
  const key = planKey(plan)
  return { ...model, reviewChanges: { ...model.reviewChanges, [key]: (model.reviewChanges[key] ?? 0) + 1 } }
}

export const answeredReview = (
  model: OwnerModel,
  {
    plan,
    id,
    outcome,
    said,
  }: { readonly plan: Planned; readonly id: string; readonly outcome: string; readonly said: string },
): Out => {
  const review = reviewOf(model, plan)
  if (review.sending?.id !== id || outcome === 'lost') return { model, commands: [] }
  if (outcome === 'refused') return kept(model, { ...review, sending: null, refusal: said })
  return kept(changedReview(model, plan), { ...review, marks: [], sending: null })
}

/** Opens the review of a plan, and says how many marks wait there. */
export const ReviewButton = (h: H, owner: OwnerModel, plan: Planned) => {
  const { length } = reviewOf(owner, plan).marks
  const label = length === 0 ? 'Review' : `Review · ${counted(length, 'mark', 'marks')} not sent`
  return h.view
    .key('review')
    .style({ flexDirection: 'row' })
    .children(QuietButton(h, paletteOf(owner), label, AppMessage.PressedReview(plan)))
}
