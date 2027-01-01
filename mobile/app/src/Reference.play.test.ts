import { Locator } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import { marshalAttnDocCanonical } from 'attn-phone-core/attndoc/codec'
import type { ChatRow } from 'attn-phone-core/chat/rows'
import type { SeedDetail } from 'attn-phone-core/garden/seed'
import { homeReferencesApi } from 'attn-phone-core/link'
import type { QueueSession } from 'attn-phone-core/queue'
import { Effect } from 'effect'
import { TestClock } from 'effect/testing'
import { now, personal, phone, role, seed, session, testId, work, type World } from './world'

const heron = '9d4e1b7a-3c52-4f80-a6e9-5b2c8d0f1a37'
const heronShort = 'ag-kn71py'
const unnamed = '1b2c3d4e-5f60-4718-8a9b-0c1d2e3f4a5b'

const chat: QueueSession = { ...session('chat', 'Atlas', 'idle'), kind: 'chat' }
const agents: ReadonlyArray<QueueSession> = [
  chat,
  { ...session(heron, 'Fix the total', 'working'), kind: 'chat' },
  { ...session(unnamed, '', 'waiting'), terminalId: 't-1' },
]
const total = seed('s-4n8r2k', 'Fix the rounding', { status: 'growing' })

const detail: SeedDetail = {
  seed: total,
  body: 'Round once.',
  bodyTooLarge: null,
  bodyDocJson: null,
  bodyDocSha256: null,
  bodyDocTooLarge: null,
  checks: [],
  children: [],
  log: [],
  logTotal: 0,
}

const link = (words: string) => role('link', words)
const at = { x: 120, y: 300 }
const feedback = testId('copy-feedback')
const menu = testId('reference-menu')

const shown = <E>(body: (w: World) => Effect.Effect<void, E, any>, api = homeReferencesApi) =>
  phone({ pairings: [personal] }, (w) =>
    Effect.gen(function* () {
      yield* w.home(personal).welcome(api)
      yield* w.home(personal).sessions(agents)
      yield* w.home(personal).garden([total])
      yield* body(w)
    }),
  )

const says = (w: World, text: string) =>
  Effect.gen(function* () {
    const rows: ReadonlyArray<ChatRow> = [
      { _tag: 'user', id: 'u', entry: 1, at: now, text: 'Where is everything?' },
      { _tag: 'assistant', id: 'a', text },
    ]
    yield* w.showChat({
      status: { _tag: 'Live' },
      state: { status: 'idle' },
      rows,
      older: { more: false, reading: false },
      unfolded: new Map(),
      waiting: { calls: [], known: true },
    })
    const feed = testId('chat-feed')
    yield* w.fire(feed, 'layout', { layout: { x: 0, y: 0, width: 390, height: 2000 } })
    yield* w.fire(feed, 'contentSizeChange', { width: 390, height: 2000 })
  })

const inChat = <E>(text: string, body: (w: World) => Effect.Effect<void, E, any>) =>
  shown((w) =>
    Effect.gen(function* () {
      yield* w.press(Locator.text('Atlas', { exact: true }))
      yield* says(w, text)
      yield* body(w)
    }),
  )

const announced = (w: World) =>
  w.device.log().flatMap((call) => (call._tag === 'Announce' ? [call.announcement] : []))

const browserOpens = (w: World) =>
  w.device.log().flatMap((entry) => (entry._tag === 'OpenURL' ? [entry.url] : []))

const takesCopy = (w: World, text: string) =>
  Effect.gen(function* () {
    const copy = w.take('copy')
    assert.strictEqual(copy.text, text)
    yield* w.answer(copy, undefined)
  })

describe('a link to a seed or a session', () => {
  it.effect('opens on a tap, and offers its id on a hold', () =>
    inChat(`[Heron](attn://session/${heron}) has [the total](attn://seed/s-4n8r2k).`, (w) =>
      Effect.gen(function* () {
        yield* w.fire(link('Heron'), 'longPress', at)
        yield* w.expect(Locator.inside(menu, Locator.text(heronShort))).toExist()
        yield* w.expect(role('menuitem', 'Open agent')).toExist()
        yield* w.press(role('menuitem', 'Copy ID'))
        yield* w.expect(menu).toBeAbsent()
        yield* w.expect(feedback).toBeAbsent()
        yield* takesCopy(w, heronShort)
        yield* w.expect(feedback).toHaveText('Session id copied')
        assert.deepStrictEqual(announced(w), [`Session id copied, ${heronShort}`])
        assert.strictEqual(w.chats().length, 1)

        yield* w.fire(link('the total'), 'longPress', at)
        yield* w.press(role('menuitem', 'Open seed'))
        yield* w.expect(menu).toBeAbsent()
        assert.strictEqual(w.home(personal).request('seed_get').command['seed_id'], 's-4n8r2k')
      }),
    ),
  )

  it.effect('means the same in the form of a terminal, and never reaches the browser', () =>
    inChat(
      `[Heron](http://attn.localhost/#session/${heron}) and [the total](http://attn.localhost/#seed/s-4n8r2k).`,
      (w) =>
        Effect.gen(function* () {
          yield* w.fire(link('the total'), 'longPress', at)
          yield* w.press(role('menuitem', 'Copy ID'))
          yield* takesCopy(w, 's-4n8r2k')
          yield* w.expect(feedback).toHaveText('Seed id copied')
          yield* w.press(link('Heron'))
          assert.strictEqual(w.chats().at(-1)?.sessionId, heron)
          assert.deepStrictEqual(browserOpens(w), [])
        }),
    ),
  )

  it.effect('stays a web link on any other host or address', () =>
    inChat(
      '[a](http://attn.localhost:80/#seed/s-4n8r2k) [b](https://attn.localhost/#seed/s-4n8r2k) [c](http://attn.localhost/#seed/s-4n8r2k?x)',
      (w) =>
        Effect.gen(function* () {
          for (const name of ['a', 'b', 'c']) yield* w.press(link(name))
          assert.strictEqual(browserOpens(w).length, 3)
          assert.strictEqual(w.sent('seed_get').length, 0)
        }),
    ),
  )

  it.effect('closes its menu on a tap outside and on Back', () =>
    inChat('[the total](attn://seed/s-4n8r2k)', (w) =>
      Effect.gen(function* () {
        yield* w.fire(link('the total'), 'longPress', at)
        yield* w.press(testId('reference-menu-backdrop'))
        yield* w.expect(menu).toBeAbsent()
        yield* w.fire(link('the total'), 'longPress', at)
        w.device.pressBack()
        yield* w.settle
        yield* w.expect(menu).toBeAbsent()
        yield* w.expect(link('the total')).toExist()
      }),
    ),
  )
})

describe('the word about a copy', () => {
  it.effect('goes after two seconds, and a second copy has two seconds of its own', () =>
    inChat('[the total](attn://seed/s-4n8r2k)', (w) =>
      Effect.gen(function* () {
        const copies = Effect.gen(function* () {
          yield* w.fire(link('the total'), 'longPress', at)
          yield* w.press(role('menuitem', 'Copy ID'))
          yield* takesCopy(w, 's-4n8r2k')
        })
        yield* copies
        yield* TestClock.adjust(1500)
        yield* copies
        yield* TestClock.adjust(1500)
        yield* w.settle
        yield* w.expect(feedback).toExist()
        yield* TestClock.adjust(500)
        yield* w.settle
        yield* w.expect(feedback).toBeAbsent()
      }),
    ),
  )

  it.effect('says when nothing was copied, and a retry copies', () =>
    inChat('[the total](attn://seed/s-4n8r2k)', (w) =>
      Effect.gen(function* () {
        yield* w.fire(link('the total'), 'longPress', at)
        yield* w.press(role('menuitem', 'Copy ID'))
        yield* w.refuse(w.take('copy'), 'no clipboard')
        yield* w.expect(feedback).toHaveText('Couldn’t copy')
        assert.deepStrictEqual(announced(w), ['Couldn’t copy s-4n8r2k'])
        yield* w.fire(link('the total'), 'longPress', at)
        yield* w.press(role('menuitem', 'Copy ID'))
        yield* takesCopy(w, 's-4n8r2k')
        yield* w.expect(feedback).toHaveText('Seed id copied')
      }),
    ),
  )

  it.effect('belongs to the last copy when an older one ends late', () =>
    inChat(`[Heron](attn://session/${heron}) [the total](attn://seed/s-4n8r2k)`, (w) =>
      Effect.gen(function* () {
        yield* w.fire(link('Heron'), 'longPress', at)
        yield* w.press(role('menuitem', 'Copy ID'))
        const first = w.take('copy')
        yield* w.fire(link('the total'), 'longPress', at)
        yield* w.press(role('menuitem', 'Copy ID'))
        yield* takesCopy(w, 's-4n8r2k')
        yield* w.refuse(first, 'late')
        yield* w.expect(feedback).toHaveText('Seed id copied')
      }),
    ),
  )
})

describe('a plain id', () => {
  it.effect('copies on a tap in the seed’s own line', () =>
    shown((w) =>
      Effect.gen(function* () {
        yield* w.press(role('tab', 'Garden'))
        yield* w.press(Locator.text('Fix the rounding', { exact: true }))
        yield* w.seedDetail(w.home(personal).request('seed_get'), detail)
        yield* w.fire(role('button', 'Copy s-4n8r2k'), 'press', at)
        yield* takesCopy(w, 's-4n8r2k')
        yield* w.expect(feedback).toHaveText('Seed id copied')
      }),
    ),
  )

  it.effect('in place of a title opens the row on a tap, offers the id on a hold, and copies inside', () =>
    shown((w) =>
      Effect.gen(function* () {
        const held: Locator.Locator = {
          description: 'the row with no title',
          all: (root) =>
            testId('queue-entry')
              .all(root)
              .filter((row) => Locator.text(unnamed).all(row).length > 0),
        }
        yield* w.fire(held, 'longPress', at)
        yield* w.press(role('menuitem', 'Copy ID'))
        yield* takesCopy(w, 'ag-3cp3tk')
        yield* w.fire(held, 'accessibilityAction', { actionName: 'copy' })
        yield* takesCopy(w, 'ag-3cp3tk')
        yield* w.press(Locator.text(unnamed, { exact: true }))
        yield* w.fire(role('button', 'Copy ag-3cp3tk'), 'press', at)
        yield* takesCopy(w, 'ag-3cp3tk')
      }),
    ),
  )
})

const inTerminal = <E>(body: (w: World) => Effect.Effect<void, E, any>, api = homeReferencesApi) =>
  shown(
    (w) =>
      Effect.gen(function* () {
        yield* w.press(Locator.text(unnamed, { exact: true }))
        yield* body(w)
      }),
    api,
  )

const touched = { x: 40, top: 100, bottom: 116 }
const taps = (w: World, ...words: ReadonlyArray<string>) =>
  w.page(personal, 't-1', {
    t: 'tap',
    near: { rows: [words[0]!], spots: [{ row: 0, at: 0 }] },
    named: { words, at: touched },
  })

describe('an id in a terminal', () => {
  it.effect('copies on a tap, once the home says what it names', () =>
    inTerminal((w) =>
      Effect.gen(function* () {
        yield* taps(w, 's-4n8r2k')
        yield* takesCopy(w, 's-4n8r2k')

        yield* taps(w, heronShort)
        const asked = w.home(personal).request('sessions_closed')
        assert.deepStrictEqual(asked.command['refs'], [heronShort])
        yield* w.replyTo(asked, {
          event: 'sessions_closed_result',
          closed: [],
          resolved: [{ ref: heronShort, session_id: heron }],
        })
        yield* takesCopy(w, heronShort)
        yield* w.expect(feedback).toHaveText('Session id copied')
      }),
    ),
  )

  it.effect('takes a slug before the id inside it', () =>
    inTerminal((w) =>
      Effect.gen(function* () {
        yield* taps(w, 'fix-s-4n8r2k', 's-4n8r2k')
        yield* w.replyTo(w.home(personal).request('seed_lookup'), {
          event: 'seed_lookup_result',
          seeds: [],
          resolved_slugs: [{ slug: 'fix-s-4n8r2k', seed_id: 's-0d0d0d' }],
        })
        yield* takesCopy(w, 's-0d0d0d')
      }),
    ),
  )

  it.effect('leaves the clipboard to what was held after the tap', () =>
    inTerminal((w) =>
      Effect.gen(function* () {
        yield* taps(w, heronShort)
        const asked = w.home(personal).request('sessions_closed')
        const target = { kind: 'seed' as const, id: 's-0d0d0d' }
        yield* w.page(personal, 't-1', { t: 'reference', target, held: true, at: touched })
        yield* w.replyTo(asked, {
          event: 'sessions_closed_result',
          closed: [],
          resolved: [{ ref: heronShort, session_id: heron }],
        })
        yield* w.press(role('menuitem', 'Copy ID'))
        yield* takesCopy(w, 's-0d0d0d')
      }),
    ),
  )

  it.effect('copies nothing for a word that names nothing, or on an old home', () =>
    Effect.andThen(
      inTerminal((w) =>
        Effect.gen(function* () {
          yield* taps(w, 'well-known')
          yield* w.replyTo(w.home(personal).request('seed_lookup'), {
            event: 'seed_lookup_result',
            seeds: [{ id: 's-0d0d0d', slug: 'well-known', status: 'growing' }],
            resolved_slugs: [],
          })
          yield* w.expect(feedback).toBeAbsent()
          assert.strictEqual(w.pending().filter(({ kind }) => kind === 'copy').length, 0)
        }),
      ),
      inTerminal(
        (w) =>
          Effect.gen(function* () {
            yield* taps(w, heronShort)
            assert.strictEqual(w.sent('sessions_closed').length, 0)
            assert.strictEqual(w.pending().filter(({ kind }) => kind === 'copy').length, 0)
          }),
        homeReferencesApi - 1,
      ),
    ),
  )

  it.effect('opens as a link on a tap and offers its id on a hold', () =>
    inTerminal((w) =>
      Effect.gen(function* () {
        const target = { kind: 'seed' as const, id: 's-0d0d0d' }
        yield* w.page(personal, 't-1', { t: 'reference', target, held: true, at: touched })
        yield* w.press(role('menuitem', 'Copy ID'))
        yield* takesCopy(w, 's-0d0d0d')
        yield* w.page(personal, 't-1', { t: 'reference', target, held: false, at: touched })
        assert.strictEqual(w.home(personal).request('seed_get').command['seed_id'], 's-0d0d0d')
        assert.deepStrictEqual(browserOpens(w), [])
      }),
    ),
  )
})

describe('a session’s short id in a text', () => {
  const resolves = (w: World, resolved: ReadonlyArray<object>, closed: ReadonlyArray<string> = []) =>
    w.replyTo(w.home(personal).request('sessions_closed'), {
      event: 'sessions_closed_result',
      closed,
      resolved,
    })

  it.effect('links to the one session it names, open or closed, until another could be meant', () =>
    inChat(`Ask ${heronShort}.`, (w) =>
      Effect.gen(function* () {
        yield* w.expect(link(heronShort)).toBeAbsent()
        yield* resolves(w, [{ ref: heronShort, session_id: heron }])
        yield* w.expect(link(heronShort)).toExist()

        yield* w.home(personal).sessions(agents.filter(({ id }) => id !== heron))
        const exact = w
          .home(personal)
          .request('sessions_closed', (command) => (command['ids'] as ReadonlyArray<string>).length > 0)
        assert.deepStrictEqual(exact.command['ids'], [heron])
        yield* w.replyTo(exact, { event: 'sessions_closed_result', closed: [heron], resolved: [] })
        yield* w.expect(link(heronShort)).toExist()
        yield* resolves(w, [])
        yield* w.expect(link(heronShort)).toBeAbsent()
      }),
    ),
  )

  it.effect('keeps the newest answer when an older one comes late', () =>
    inChat(`Ask ${heronShort}.`, (w) =>
      Effect.gen(function* () {
        const first = w.home(personal).request('sessions_closed')
        yield* w.home(personal).sessions(agents.slice(0, 2))
        yield* resolves(w, [{ ref: heronShort, session_id: heron }])
        yield* w.replyTo(first, { event: 'sessions_closed_result', closed: [], resolved: [] })
        yield* w.expect(link(heronShort)).toExist()
      }),
    ),
  )

  it.effect('stays plain when the home answers without the names', () =>
    inChat(`Ask ${heronShort}.`, (w) =>
      Effect.gen(function* () {
        yield* w.replyTo(w.home(personal).request('sessions_closed'), {
          event: 'sessions_closed_result',
          closed: [],
        })
        yield* w.expect(link(heronShort)).toBeAbsent()
      }),
    ),
  )

  it.effect('asks about eight hex digits only when a session starts with them', () =>
    inChat('Commit 1234abcd by 9d4e1b7a.', (w) =>
      Effect.sync(() => {
        const asked = w.home(personal).request('sessions_closed')
        assert.deepStrictEqual(asked.command['refs'], ['9d4e1b7a'])
      }),
    ),
  )
})

it.effect('asks each home about its own words', () =>
  phone({ pairings: [personal, work] }, (w) =>
    Effect.gen(function* () {
      for (const home of [personal, work]) {
        yield* w.home(home).welcome(homeReferencesApi)
        yield* w.home(home).garden([])
      }
      yield* w.home(personal).sessions([chat])
      yield* w.home(work).sessions([{ ...chat, id: 'other', title: 'Other' }])
      yield* w.press(Locator.text('Atlas', { exact: true }))
      yield* says(w, 'See old-export.')
      yield* w.replyTo(w.home(personal).request('seed_lookup'), {
        event: 'seed_lookup_result',
        seeds: [{ id: 's-0d0d0d', slug: 'old-export', status: 'harvested' }],
        resolved_slugs: [{ slug: 'old-export', seed_id: 's-0d0d0d' }],
      })
      yield* w.expect(link('old-export')).toExist()
      yield* w.press(role('button', 'Back'))
      yield* w.press(Locator.text('Other', { exact: true }))
      yield* says(w, 'See old-export.')
      yield* w.expect(link('old-export')).toBeAbsent()
      assert.deepStrictEqual(w.home(work).request('seed_lookup').command['slugs'], ['old-export'])
    }),
  ),
)

const inSeed = <E>(read: Partial<SeedDetail>, body: (w: World) => Effect.Effect<void, E, any>) =>
  shown((w) =>
    Effect.gen(function* () {
      yield* w.press(role('tab', 'Garden'))
      yield* w.press(Locator.text('Fix the rounding', { exact: true }))
      yield* w.seedDetail(w.home(personal).request('seed_get'), { ...detail, ...read })
      yield* body(w)
    }),
  )

const answersNames = (w: World) =>
  Effect.gen(function* () {
    yield* w.replyTo(w.home(personal).request('seed_lookup'), {
      event: 'seed_lookup_result',
      seeds: [{ id: 's-0d0d0d', slug: 'old-export', status: 'harvested' }],
      resolved_slugs: [{ slug: 'old-export', seed_id: 's-0d0d0d' }],
    })
    yield* w.replyTo(w.home(personal).request('sessions_closed'), {
      event: 'sessions_closed_result',
      closed: [],
      resolved: [{ ref: heronShort, session_id: heron }],
    })
  })

describe('a seed’s page', () => {
  it.effect('links the names in its body and its log', () =>
    inSeed(
      {
        body: `After old-export, ask ${heronShort}.`,
        log: [{ id: 'n', kind: 'note', body: 'Done in `old-export`.', author: 'me', createdAt: now }],
        logTotal: 1,
      },
      (w) =>
        Effect.gen(function* () {
          yield* answersNames(w)
          yield* w.expect(link('old-export')).toHaveCount(2)
          yield* w.fire(link(heronShort), 'longPress', at)
          yield* w.press(role('menuitem', 'Copy ID'))
          yield* takesCopy(w, heronShort)
        }),
    ),
  )

  it.effect('links the names and the chips of an attn doc, and asks about their words alone', () =>
    inSeed(
      {
        bodyDocJson: marshalAttnDocCanonical({
          v: 1,
          page: { width: 'wide' },
          blocks: [
            {
              id: 'b_one',
              t: 'p',
              c: [
                { text: `After old-export, ask ${heronShort} or `, marks: [] },
                { text: 'Heron', marks: [{ tag: 'session', args: [heron] }] },
                { text: 'old-export', marks: [{ tag: 'code', args: [] }] },
              ],
            },
          ],
        }),
        bodyDocSha256: 'a',
      },
      (w) =>
        Effect.gen(function* () {
          assert.deepStrictEqual(
            w.sent('seed_lookup').map(({ command }) => command['slugs']),
            [['old-export']],
          )
          yield* answersNames(w)
          yield* w.expect(link('old-export')).toHaveCount(2)
          yield* w.expect(link(heronShort)).toExist()
          yield* w.fire(link('Heron'), 'longPress', at)
          yield* w.press(role('menuitem', 'Copy ID'))
          yield* takesCopy(w, heronShort)
        }),
    ),
  )
})

it.effect('copies the seed’s id from the slug that says who asks', () =>
  shown((w) =>
    Effect.gen(function* () {
      yield* w.home(personal).asks([
        {
          id: 'a-1',
          sessionId: 's1',
          subject: 'Which way?',
          parts: [{ markdown: 'Left or right.', question: null, amendedAt: null }],
          createdAt: now - 60_000,
          seedId: 's-4n8r2k',
          seedSlug: 'fix-the-rounding',
          seedTitle: null,
          crewMember: null,
          bot: null,
          chief: false,
          stranded: false,
          re: null,
          reply: null,
          tooLarge: null,
          files: [],
          commands: [],
          runsAt: null,
          commandBlocks: null,
        },
      ])
      yield* w.press(Locator.text('Which way?'))
      yield* w.fire(role('button', 'Copy s-4n8r2k'), 'press', at)
      yield* takesCopy(w, 's-4n8r2k')
    }),
  ),
)
