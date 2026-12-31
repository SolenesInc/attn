import type { TestHost } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import { homePlansApi } from 'attn-phone-core/link'
import { Effect } from 'effect'
import type { KeptReview } from './model'
import { nth, personal, phone, role, seed, testId, textbox, type World } from './world'

const before = [
  '# Booking the club boats',
  '',
  'Members book boats on a paper sheet.',
  '',
  '- Show which boats are free for 14 days.',
  '- Print the sheet every Monday.',
  '',
  'Use the booking service.',
].join('\n')

const after = before.replace('14 days', '30 days').replace('- Print the sheet every Monday.\n', '')

const seedId = 's-7k3f9m'
const plan = { seed_id: seedId }
const boats = seed(seedId, 'Booking the club boats')
const part = testId(/^review-part/)
const words = textbox('Words for the mark')
const addMark = role('button', 'Add mark')
const mark = testId('review-mark')
const hint = testId('review-hint')

const planRead = (text: string, extra: object = {}) => ({
  event: 'plan_read',
  title: 'Booking the club boats',
  text,
  goes_to: 'Gandalf',
  ...extra,
})

const readsPlan = (w: World, text = before, extra: object = {}) =>
  w.replyTo(w.home(personal).request('plan_get'), planRead(text, extra))

const opensReview = (w: World) =>
  Effect.gen(function* () {
    yield* w.home(personal).garden([boats])
    yield* w.press(role('tab', 'Garden'))
    yield* w.press(testId('seed-entry'))
    yield* w.seedDetail(w.home(personal).request('seed_get'), {
      seed: boats,
      body: before,
      bodyTooLarge: null,
      bodyDocJson: null,
      bodyDocSha256: null,
      bodyDocTooLarge: null,
      checks: [],
      children: [],
      log: [],
      logTotal: 0,
    })
    yield* w.press(role('button', /^Review/))
  })

const onReview = <E>(
  body: (w: World) => Effect.Effect<void, E, TestHost.TestHost>,
  { api = homePlansApi, reviews = [] as ReadonlyArray<readonly [string, KeptReview]>, reads = true } = {},
) =>
  phone({ pairings: [personal], reviews }, (w) =>
    Effect.gen(function* () {
      yield* w.home(personal).welcome(api)
      yield* w.online(personal)
      yield* opensReview(w)
      if (reads) yield* readsPlan(w)
      yield* body(w)
    }),
  )

const sentReviews = (w: World) => w.sent('plan_review_send').map(({ command }) => command)

const sentMark = (id: string, quote: string, line: number, extra: object = {}) => ({
  mark: { id, kind: 'change', quote, line, text: 'Fix this' },
  needs_user: false,
  ...extra,
})

describe('the review of a plan', () => {
  it.effect('keeps marks on the phone until one Send gives the home all of them', () =>
    onReview((w) =>
      Effect.gen(function* () {
        yield* w.press(nth(part, 1))
        yield* w.expect(testId('review-quote')).toHaveText('Members book boats on a paper sheet.')
        yield* w.type(words, 'Say why')
        yield* w.press(addMark)
        yield* w.press(nth(part, 4))
        yield* w.press(role('button', 'Remove'))
        yield* w.press(addMark)
        yield* w.press(nth(part, 2))
        yield* w.press(role('button', 'Question'))
        yield* w.type(words, 'Why 14?')
        yield* w.press(addMark)
        assert.deepStrictEqual(yield* w.texts(mark), [
          '1. Change Say why',
          '2. Question Why 14?',
          '3. Remove',
        ])
        yield* w.expect(hint).toHaveText('Not sent yet. Goes to Gandalf')
        assert.deepStrictEqual(sentReviews(w), [])

        yield* w.press(nth(part, 0))
        yield* w.type(words, 'Which')
        yield* w.press(nth(mark, 0))
        yield* w.expect(testId('review-quote')).toHaveText('Booking the club boats')
        yield* w.press(role('button', 'Cancel'))

        yield* w.press(nth(mark, 0))
        yield* w.type(words, 'Say when')
        yield* w.press(role('button', 'Save'))
        yield* w.press(nth(mark, 2))
        yield* w.press(role('button', 'Delete'))
        assert.deepStrictEqual(yield* w.texts(mark), ['1. Change Say when', '2. Question Why 14?'])

        yield* w.press(role('button', 'Send 2 marks'))
        const [sent, ...others] = sentReviews(w)
        assert.deepStrictEqual(others, [])
        assert.strictEqual(sent?.['text'], before)
        assert.deepStrictEqual(sent?.['plan'], plan)
        const marks = sent?.['marks'] as ReadonlyArray<Record<string, unknown>>
        assert.deepStrictEqual(
          marks.map(({ kind, quote, line, text }) => ({ kind, quote, line, text })),
          [
            { kind: 'change', quote: 'Members book boats on a paper sheet.', line: 3, text: 'Say when' },
            { kind: 'question', quote: 'Show which boats are free for 14 days.', line: 5, text: 'Why 14?' },
          ],
        )
        assert.strictEqual(w.reviews().length, 1)
        yield* w.replyTo(w.home(personal).request('plan_review_send'), {
          event: 'plan_review_send_result',
          sent_to: 'Gandalf',
        })
        assert.deepStrictEqual(w.reviews(), [])
        yield* w.expect(mark).toBeAbsent()
      }),
    ),
  )

  it.effect(
    'sends a review again under the same id when the connection dropped, and lets a refused one be changed',
    () =>
      onReview((w) =>
        Effect.gen(function* () {
          yield* w.press(nth(part, 1))
          yield* w.type(words, 'Say why')
          yield* w.press(addMark)
          yield* w.home(personal).offline()
          yield* w.press(role('button', 'Send 1 mark'))
          yield* w.expect(testId('review-sending')).toHaveText(/kept on this phone/)
          assert.deepStrictEqual(sentReviews(w), [])
          const kept = w.reviews()[0]?.[1]
          yield* w.home(personal).welcome(homePlansApi)
          yield* w.online(personal)
          yield* w.home(personal).offline()
          yield* w.refuse(w.home(personal).request('plan_review_send'), 'the link dropped')
          yield* w.home(personal).welcome(homePlansApi)
          yield* w.online(personal)
          assert.deepStrictEqual(
            sentReviews(w).map(({ id }) => id),
            [kept?.sending?.id, kept?.sending?.id],
          )
          yield* w.replyTo(w.home(personal).request('plan_review_send'), {
            event: 'plan_review_send_result',
            sent_to: '',
            error: 'nobody tends it',
          })
          yield* w.expect(testId('review-bar')).toHaveText(/Not sent: nobody tends it/)
          yield* w.press(mark)
          yield* w.expect(role('button', 'Save')).toExist()
        }),
      ),
  )

  it.effect('has the marks again after the app closed', () => {
    const [quote, line] = ['Use the booking service.', 8]
    const review: KeptReview = {
      kind: 'review',
      plan: { pairingId: personal.id, seedId },
      marks: [{ id: 'm1', kind: 'question', quote, line, text: 'Which one?' }],
      edit: null,
      sending: null,
      refusal: '',
    }
    return onReview(
      (w) =>
        Effect.gen(function* () {
          yield* w.expect(testId('review-part-marked')).toHaveText(quote)
          yield* w.expect(role('button', 'Send 1 mark')).toExist()
        }),
      { reviews: [[`${personal.id} ${JSON.stringify(plan)}`, review]] },
    )
  })

  it.effect('shows what the agent changed and answered, and hides the changes', () =>
    onReview(
      (w) =>
        Effect.gen(function* () {
          const marks = [
            sentMark('m1', 'Show which boats are free for 14 days.', 5, { answer: 'It is 30 now.' }),
            sentMark('m2', 'Print the sheet every Monday.', 6, { answer: 'I removed it.' }),
            sentMark('m3', 'Use the booking service.', 8, { answer: 'Which one?', needs_user: true }),
          ]
          yield* readsPlan(w, after, { review: { text: before, sent_at: new Date(0), marks } })
          yield* w.expect(testId('review-summary')).toHaveText(/2 settled · 1 needs you/)
          assert.deepStrictEqual(yield* w.texts(testId('review-part-changed')), [
            'Show which boats are free for 14 30 days.',
            'Print the sheet every Monday.',
          ])
          assert.deepStrictEqual(yield* w.texts(testId('review-answer')), [
            '1. Change Fix this✓ It is 30 now.',
            '2. Change Fix this✓ I removed it.',
            '3. Change Fix thisNeeds you: Which one?',
          ])
          yield* w.press(role('button', 'Hide changes'))
          assert.deepStrictEqual(yield* w.texts(part), [
            'Booking the club boats',
            'Members book boats on a paper sheet.',
            'Show which boats are free for 30 days.',
            'Removed',
            'Use the booking service.',
          ])
          assert.strictEqual((yield* w.texts(testId('review-answer'))).length, 3)
          yield* w.press(role('button', 'Show changes'))
          yield* w.expect(testId('review-part-changed')).toHaveCount(2)

          yield* w.press(nth(part, 4))
          yield* w.type(words, 'The new one')
          yield* w.press(addMark)
          yield* w.press(role('button', 'Send 1 mark'))
          assert.deepStrictEqual(sentReviews(w)[0]?.['settles'], ['m3'])
        }),
      { reads: false },
    ),
  )

  it.effect('reads the plan again when its home says that the review changed', () =>
    onReview((w) =>
      Effect.gen(function* () {
        yield* w.home(personal).reviewChanged(plan)
        yield* readsPlan(w, after)
        yield* w.expect(nth(part, 2)).toHaveText('Show which boats are free for 30 days.')
      }),
    ),
  )

  it.effect('names the paragraph of a mark when the plan changed before Send', () =>
    onReview((w) =>
      Effect.gen(function* () {
        yield* w.press(nth(part, 3))
        yield* w.press(role('button', 'Remove'))
        yield* w.press(addMark)
        yield* w.expect(testId('review-lost-part')).toHaveCount(0)
        yield* w.home(personal).reviewChanged(plan)
        yield* readsPlan(w, after)
        yield* w.expect(testId('review-lost-part')).toHaveText('Print the sheet every Monday.')
        yield* w.press(role('button', 'Send 1 mark'))
        const [sent] = sentReviews(w)
        assert.strictEqual(sent?.['text'], after)
        const marks = (sent?.['marks'] ?? []) as ReadonlyArray<{ readonly quote: string }>
        assert.deepStrictEqual(
          marks.map(({ quote }) => quote),
          ['Print the sheet every Monday.'],
        )
      }),
    ),
  )

  it.effect('says that an older home needs an update', () =>
    onReview((w) => w.expect(testId('review-screen')).toHaveText(/is too old to take a review/), {
      api: homePlansApi - 1,
      reads: false,
    }),
  )
})
