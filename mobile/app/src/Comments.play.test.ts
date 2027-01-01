import { Locator, type TestHost } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import { HomeGatewayFileKind } from 'attn-phone-core/homeGateway/generated'
import { homeCommentsApi, homeNotebookApi } from 'attn-phone-core/link'
import { Effect } from 'effect'
import type { KeptComment } from './model'
import { nth, now, personal, phone, role, seed, testId, textbox, type World } from './world'

const plan = [
  '---',
  'tags: [garden]',
  '---',
  '# The plan',
  '',
  'Sow the *beans* in May, as [the calendar](calendar.md) says.',
  '',
  '- Water them',
  '- Tie them up',
  '  - with string',
  '',
  'Ask Sam.',
  '',
  '| Bed | Plant |',
  '| --- | --- |',
  '| 1 | Beans |',
  '',
  'Ask Sam.',
].join('\n')

const comment = textbox('Comment')
const send = role('button', 'Send comment')
const passage = testId('passage')

const opensPlan = (w: World, text = plan, bytes = text.length) =>
  Effect.gen(function* () {
    yield* w.press(role('tab', 'Notebook'))
    yield* w.replyTo(w.home(personal).request('notebook_notes'), {
      event: 'notebook_result',
      entries: [{ path: 'areas/plan.md', is_folder: false }],
      more: false,
    })
    yield* w.press(testId('notebook-file'))
    yield* w.tellFile({
      _tag: 'Saved',
      file: {
        name: 'plan.md',
        kind: HomeGatewayFileKind.Markdown,
        mediaType: 'text/plain',
        bytes,
        copyMadeAt: null,
        notebookPath: 'areas/plan.md',
        path: 'home/key/plan.md',
        uri: 'file:///cache/plan.md',
        keptUntil: now + 60_000,
      },
    })
    yield* w.answer(w.take('readFile'), text)
  })

const readsComments = (w: World, extra: object = {}) =>
  w.replyTo(w.home(personal).request('file_comments'), {
    event: 'file_comments_result',
    threads: [],
    goes_to: ['Gandalf'],
    ...extra,
  })

const onPlan = <E>(
  body: (w: World) => Effect.Effect<void, E, TestHost.TestHost>,
  { api = homeCommentsApi, comments = [] as ReadonlyArray<KeptComment> } = {},
) =>
  phone({ pairings: [personal], comments }, (w) =>
    Effect.gen(function* () {
      yield* w.home(personal).welcome(api)
      yield* w.online(personal)
      yield* body(w)
    }),
  )

const took = (extra: object = {}) => ({
  event: 'file_comment_result',
  sent_to: ['Gandalf'],
  is_on_passage: false,
  is_on_file: true,
  ...extra,
})

const sentComments = (w: World) => w.sent('file_comment').map(({ command }) => command)

describe('comments on a note', () => {
  it.effect('sends a comment on the whole note, and says who got it', () =>
    onPlan((w) =>
      Effect.gen(function* () {
        yield* opensPlan(w)
        yield* readsComments(w)
        yield* w.expect(testId('comment-to')).toHaveText('To Gandalf')
        assert.strictEqual(yield* w.prop(comment, 'placeholder'), 'Comment on the whole note')
        yield* w.type(comment, 'Shorten this.')
        yield* w.press(send)
        const [sent] = sentComments(w)
        assert.deepStrictEqual(
          { ...sent, id: '' },
          {
            cmd: 'file_comment',
            id: '',
            shown_by: { notebook: '' },
            target: 'areas/plan.md',
            text: 'Shorten this.',
          },
        )
        assert.strictEqual(w.comments().length, 1)
        assert.strictEqual(yield* w.prop(comment, 'value'), '')
        yield* w.replyTo(w.home(personal).request('file_comment'), took())
        yield* w.expect(testId('comment-said')).toHaveText('Sent to Gandalf.')
        assert.deepStrictEqual(w.comments(), [])
        yield* readsComments(w, {
          threads: [
            {
              id: 't1',
              quote: '',
              is_passage_gone: false,
              is_resolved: false,
              messages: [
                { id: 'm1', by: '', is_user: true, text: 'Shorten this.', at: new Date(now) },
                { id: 'm2', by: 'Gandalf', is_user: false, text: 'Done.', at: new Date(now) },
              ],
            },
          ],
        })
        yield* w.press(role('button', '1 comment'))
        yield* w.expect(testId('comment-thread')).toHaveText(/You · .*Shorten this\..*Gandalf · .*Done\./)
      }),
    ),
  )

  it.effect('offers the id of a seed held in a comment over the comments, and opens it in their place', () =>
    onPlan((w) =>
      Effect.gen(function* () {
        yield* w.home(personal).garden([seed('s-4n8r2k', 'Fix the rounding')])
        yield* opensPlan(w)
        yield* readsComments(w, {
          threads: [
            {
              id: 't1',
              quote: '',
              is_passage_gone: false,
              is_resolved: false,
              messages: [
                {
                  id: 'm1',
                  by: 'Gandalf',
                  is_user: false,
                  text: 'See [the total](attn://seed/s-4n8r2k).',
                  at: new Date(now),
                },
              ],
            },
          ],
        })
        const inSheet = (locator: Locator.Locator) => Locator.inside(Locator.tag('modal'), locator)
        const holds = Effect.suspend(() => w.fire(role('link', 'the total'), 'longPress', { x: 90, y: 300 }))
        yield* w.press(role('button', '1 comment'))
        yield* holds
        yield* w.press(inSheet(role('menuitem', 'Copy ID')))
        const copy = w.take('copy')
        assert.strictEqual(copy.text, 's-4n8r2k')
        yield* w.answer(copy, undefined)
        yield* w.expect(inSheet(testId('copy-feedback'))).toHaveText('Seed id copied')
        yield* holds
        yield* w.fire(Locator.tag('modal'), 'requestClose', {})
        yield* w.expect(inSheet(role('menuitem', 'Open seed'))).toBeAbsent()
        yield* w.expect(testId('comments')).toExist()
        yield* holds
        yield* w.press(inSheet(role('menuitem', 'Open seed')))
        yield* w.expect(testId('comments')).toBeAbsent()
        assert.strictEqual(w.home(personal).request('seed_get').command['seed_id'], 's-4n8r2k')
      }),
    ),
  )

  it.effect('chooses a paragraph, a list item or a table by a tap, and leaves a link its own tap', () =>
    onPlan((w) =>
      Effect.gen(function* () {
        yield* opensPlan(w)
        yield* readsComments(w)
        const passages = yield* w.texts(passage)
        assert.deepStrictEqual(passages, [
          'The plan',
          'Sow the beans in May, as the calendar says.',
          'Water them',
          'Tie them up',
          'with string',
          'Ask Sam.',
          'BedPlant1Beans',
          'Ask Sam.',
        ])
        yield* w.press(nth(passage, 1))
        yield* w.expect(testId('passage-chosen')).toHaveText('Sow the beans in May, as the calendar says.')
        yield* w.expect(testId('comment-passage')).toHaveText('Sow the beans in May, as the calendar says.')
        yield* w.press(nth(passage, 5))
        yield* w.expect(testId('comment-passage')).toHaveText('Bed, Plant · 1, Beans')
        yield* w.press(role('button', 'Comment on the whole note'))
        yield* w.expect(testId('comment-passage')).toBeAbsent()

        yield* w.press(nth(passage, 3))
        yield* w.type(comment, 'With what?')
        yield* w.press(send)
        const [sent] = sentComments(w)
        assert.strictEqual(sent?.['passage'], 'Tie them up')
        assert.strictEqual(sent?.['is_passage_unique'], true)
        yield* w.replyTo(w.home(personal).request('file_comment'), took({ is_on_passage: true }))
        yield* w.expect(testId('comment-said')).toHaveText('Sent to Gandalf.')
        yield* w.expect(testId('comment-passage')).toBeAbsent()

        yield* w.press(role('link', 'the calendar'))
        assert.strictEqual(w.openedLinks().at(-1)?.link.target, 'calendar.md')
      }),
    ),
  )

  it.effect('says that a comment on a repeated passage went to the whole note', () =>
    onPlan((w) =>
      Effect.gen(function* () {
        yield* opensPlan(w)
        yield* readsComments(w)
        yield* w.press(nth(passage, 5))
        yield* w.type(comment, 'Who is Sam?')
        yield* w.press(send)
        assert.strictEqual(sentComments(w)[0]?.['is_passage_unique'], false)
        yield* w.replyTo(w.home(personal).request('file_comment'), took())
        yield* w.expect(testId('comment-said')).toHaveText(/could not tell which passage.*whole note/)
      }),
    ),
  )

  it.effect('does not call a passage unique when the phone read only the start of the note', () =>
    onPlan((w) =>
      Effect.gen(function* () {
        yield* opensPlan(w, plan, 10_000_000)
        yield* readsComments(w)
        yield* w.press(nth(passage, 0))
        yield* w.type(comment, 'Hm')
        yield* w.press(send)
        assert.strictEqual(sentComments(w)[0]?.['is_passage_unique'], false)
      }),
    ),
  )

  it.effect('keeps a comment while the computer is away, and sends it again under one id', () =>
    onPlan((w) =>
      Effect.gen(function* () {
        yield* opensPlan(w)
        yield* readsComments(w)
        yield* w.type(comment, 'First')
        yield* w.press(send)
        yield* w.home(personal).offline()
        yield* w.refuse(w.home(personal).request('file_comment'), 'the link dropped')
        yield* w.type(comment, 'Second')
        yield* w.press(send)
        yield* w.expect(testId('comment-waiting')).toHaveText(/2 comments are kept.*when Mac is back/)
        assert.deepStrictEqual(
          w.comments().map(({ text }) => text),
          ['First', 'Second'],
        )
        assert.strictEqual(sentComments(w).length, 1)

        yield* w.home(personal).welcome(homeCommentsApi)
        yield* w.online(personal)
        const again = sentComments(w)
        assert.deepStrictEqual(
          again.map((command) => command['text']),
          ['First', 'First', 'Second'],
        )
        assert.strictEqual(again[1]?.['id'], again[0]?.['id'])
        yield* w.replyTo(w.home(personal).request('file_comment'), took())
        yield* w.replyTo(w.home(personal).request('file_comment'), took())
        assert.deepStrictEqual(w.comments(), [])
        yield* w.expect(testId('comment-waiting')).toBeAbsent()
      }),
    ),
  )

  const kept: KeptComment = {
    kind: 'comment',
    id: 'c1',
    file: { pairingId: personal.id, notebook: '', target: 'areas/plan.md' },
    text: 'From before',
    passage: null,
    at: 1,
    refusal: '',
  }

  it.effect('sends a comment that an earlier run of the app kept, and shows why the home refused it', () =>
    onPlan(
      (w) =>
        Effect.gen(function* () {
          assert.strictEqual(sentComments(w)[0]?.['id'], 'c1')
          yield* w.replyTo(
            w.home(personal).request('file_comment'),
            took({ sent_to: [], error: 'the Notebook holds no such note' }),
          )
          yield* opensPlan(w)
          yield* w
            .expect(testId('comment-refused'))
            .toHaveText(/Not sent: the Notebook holds no such note.*From before/)
          yield* w.press(role('button', 'Send again'))
          assert.strictEqual(sentComments(w).at(-1)?.['id'], 'c1')
          yield* w.replyTo(w.home(personal).request('file_comment'), took({ error: 'still not' }))
          yield* w.press(role('button', 'Discard'))
          assert.deepStrictEqual(w.comments(), [])
        }),
      { comments: [kept] },
    ),
  )

  it.effect('shows a refused comment whose note is gone, so that it can be read and discarded', () =>
    onPlan(
      (w) =>
        Effect.gen(function* () {
          yield* w.press(role('tab', 'Notebook'))
          yield* w.press(testId('unsent-comment'))
          yield* w.tellFile({ _tag: 'Failed', message: 'There is no such note.', refused: true })
          yield* w.expect(testId('comment-refused')).toHaveText(/no such note.*From before/)
          yield* w.expect(comment).toBeAbsent()
          yield* w.press(role('button', 'Discard'))
          assert.deepStrictEqual(w.comments(), [])
        }),
      { comments: [{ ...kept, refusal: 'no such note' }] },
    ),
  )

  it.effect('does not say that a comment is kept when the phone could not store it', () =>
    phone({ pairings: [personal], storageFails: true }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).welcome(homeCommentsApi)
        yield* w.online(personal)
        yield* opensPlan(w)
        yield* readsComments(w)
        yield* w.home(personal).offline()
        yield* w.type(comment, 'Hello')
        yield* w.press(send)
        yield* w.expect(testId('comment-waiting')).toHaveText(/could not store.*Keep attn open/)
      }),
    ),
  )

  it.effect('names a comment that waits in the Notebook tab', () =>
    phone({ pairings: [personal], comments: [kept] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).offline()
        yield* w.press(role('tab', 'Notebook'))
        yield* w.expect(testId('unsent-comment')).toHaveText('A comment on plan is sent when Mac is back.')
      }),
    ),
  )

  it.effect('takes no comment that nobody would get, and says why', () =>
    onPlan((w) =>
      Effect.gen(function* () {
        yield* opensPlan(w)
        yield* readsComments(w, { goes_to: [], no_receiver: 'this profile has no Chief yet' })
        yield* w.type(comment, 'Hello?')
        yield* w.expect(testId('comment-bar')).toHaveText(/this profile has no Chief yet/)
        assert.deepStrictEqual(yield* w.prop(send, 'accessibilityState'), { disabled: true })
      }),
    ),
  )

  it.effect('says that an older attn on the computer needs an update', () =>
    onPlan(
      (w) =>
        Effect.gen(function* () {
          yield* opensPlan(w)
          yield* w.expect(testId('comment-bar')).toHaveText(/too old to take comments from a phone/)
          yield* w.expect(comment).toBeAbsent()
          assert.deepStrictEqual(w.sent('file_comments'), [])
        }),
      { api: homeNotebookApi },
    ),
  )
})
