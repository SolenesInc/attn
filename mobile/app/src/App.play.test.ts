import { Locator, type TestHost } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import type { PhoneAsk } from 'attn-phone-core/asks/ask'
import type { GardenSeed, SeedDetail } from 'attn-phone-core/garden/seed'
import type { Pairing } from 'attn-phone-core/pairing'
import { HomeGatewayPushLevel, HomeGatewayPushNotify } from 'attn-phone-core/homeGateway/generated'
import type { CrewMemberBetweenSessions, QueueSession } from 'attn-phone-core/queue'
import { Effect } from 'effect'
import type { PushToken } from 'attn-phone-core/push'
import { notificationsOff } from './Phone'
import { roleIcons } from './roleIcons.generated'
import {
  linux,
  minutesAgo,
  now,
  nth,
  personal,
  phone,
  role,
  session,
  testId,
  textbox,
  work,
  type World,
  loadsAskImage,
} from './world'

const entries = (w: World) => w.texts(testId('queue-entry'))

const expectEntries = (w: World, expected: ReadonlyArray<ReadonlyArray<string>>) =>
  Effect.gen(function* () {
    const shown = yield* entries(w)
    assert.strictEqual(shown.length, expected.length, `entries shown: ${JSON.stringify(shown)}`)
    expected.forEach((parts, index) => {
      for (const part of parts) assert.include(shown[index], part)
    })
  })

const expectHeadings = (w: World, headings: ReadonlyArray<string>) =>
  Effect.map(w.texts(role('header')), (shown) =>
    assert.deepStrictEqual(shown, ['Queue', ...headings.map((heading) => heading.toUpperCase())]),
  )

const expectNoStartOffered = (w: World, name: string) =>
  Effect.map(w.texts(role('button')), (buttons) =>
    assert.isFalse(
      buttons.some((text) => text.includes(name)),
      `${name} is offered as something to tap`,
    ),
  )

const disabled = (w: World, locator: Locator.Locator) =>
  Effect.map(
    w.prop(locator, 'accessibilityState'),
    (state) => (state as { disabled?: boolean } | undefined)?.disabled === true,
  )

const count = (w: World, locator: Locator.Locator) => Effect.map(w.all(locator), (nodes) => nodes.length)

const keel = Locator.text('Keel', { exact: true })
const composer = Locator.tag('input')
const send = role('button', 'Send')
const terminal = testId('terminal')

const typeInto = (w: World, text: string) => w.type(composer, text)

const expectTerminal = (w: World, pairing: Pairing, terminalId: string) =>
  Effect.gen(function* () {
    yield* w.page(pairing, terminalId, { t: 'open', cols: 80, rows: 24 })
    const attached = w.terminals().filter((open) => !open.closed)
    assert.deepStrictEqual(
      attached.map((open) => [open.pairingId, open.terminalId]),
      [[pairing.id, terminalId]],
    )
  })

const openSession = (w: World, row: Locator.Locator, pairing: Pairing, terminalId: string) =>
  Effect.andThen(w.press(row), expectTerminal(w, pairing, terminalId))

const backToQueue = (w: World) => w.press(role('button', '‹ Queue'))

const keyboardOpen = (w: World) => Effect.map(count(w, role('button', 'Hide')), (shown) => shown > 0)

const member = (
  sessionId: string,
  crewMember: string,
  name: string,
  state: QueueSession['state'],
  waitingSince: number | null = null,
  chief = false,
): QueueSession => ({
  ...session(sessionId, `${name} day`, state, waitingSince),
  crewMember,
  crewMemberName: name,
  chief,
})

const betweenSessions = (
  crewMember: string,
  name: string,
  chief = false,
  icon: string | null = null,
  iconPng: string | null = null,
): CrewMemberBetweenSessions => ({
  crewMember,
  name,
  icon,
  iconPng,
  chief,
})

const replyToStart = (w: World, pairing: Pairing, crewMember: string, error?: string) =>
  w.replyTo(
    w.home(pairing).request('crew_start', (command) => command['crew_member'] === crewMember),
    { event: 'crew_start_result', ...(error === undefined ? {} : { error }) },
  )

const pendingOf = (w: World, kind: string) => w.pending().filter((call) => call.kind === kind)

const delegated = (
  id: string,
  title: string,
  name: string,
  builtin: string | null,
  icon: string | null = null,
) => ({
  ...session(id, title, 'working'),
  delegationRole: { name, builtin, icon },
})

const marks = (w: World) =>
  Effect.map(w.all(role('image')), (nodes) => nodes.map((node) => node.props?.['accessibilityLabel']))

describe('a queue row shows what its session does', () => {
  it.effect('marks each delegated, crew and Chief session, and no session without a role', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w
          .home(personal)
          .sessions(
            [
              member('c', 'chief', 'Chief', 'working', null, true),
              delegated('1', 'A builder', 'Builder', 'builder'),
              delegated('2', 'B pathfinder', 'Pathfinder', 'pathfinder'),
              delegated('3', 'C debugger', 'Debugger', null, 'bug'),
              delegated('4', 'D gardener', 'Gardener', null),
              session('5', 'E plain', 'working'),
            ],
            [betweenSessions('keel', 'Keel')],
          )
        assert.deepStrictEqual(yield* marks(w), [
          'Crew',
          'Crew',
          'Builder',
          'Pathfinder',
          'Debugger',
          'Gardener',
        ])
        yield* w.expect(role('image', 'Gardener')).toHaveText('G')
      }),
    ),
  )
})

describe('a crew row shows the icon its member was given', () => {
  it.effect('draws an emoji as text, a named icon or drawing as its image, and the crew sun by default', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).sessions(
          [
            { ...member('c', 'chief', 'Chief', 'working', null, true), crewMemberIcon: '🦉' },
            { ...member('k', 'keel', 'Keel', 'working'), crewMemberIcon: 'bug' },
          ],
          [
            betweenSessions('alder', 'Alder', false, 'spark'),
            betweenSessions('fern', 'Fern'),
            betweenSessions('ivy', 'Ivy', false, null, 'iVBORw0KGgo='),
          ],
        )
        const sources = Effect.map(w.all(role('image')), (nodes) =>
          nodes.map((node) => {
            const source = node.props?.['source'] as { uri: string } | undefined
            if (source === undefined) return Locator.textOf(node as never)
            const named = Object.entries(roleIcons).find(([, icon]) => icon.uri === source.uri)
            return named?.[0] ?? source.uri
          }),
        )
        assert.deepStrictEqual(yield* sources, [
          '🦉',
          'spark',
          'crew',
          'data:image/png;base64,iVBORw0KGgo=',
          'bug',
        ])
      }),
    ),
  )
})

describe('the queue merges every pairing into one list', () => {
  it.effect('puts waiting agents first, longest waiting first, across homes and profiles', () =>
    phone({ pairings: [personal, work, linux] }, (w) =>
      Effect.gen(function* () {
        yield* w
          .home(personal)
          .sessions([
            session('a', 'Refactor parser', 'working'),
            session('b', 'Land the fix', 'waiting', minutesAgo(3)),
            session('c', 'Old idea', 'idle'),
          ])
        yield* w
          .home(work)
          .sessions([
            session('a', 'Approve deploy', 'needs_approval', minutesAgo(12)),
            session('d', 'Write docs', 'working'),
          ])
        yield* w.home(linux).sessions([session('e', 'Bisect flake', 'waiting', minutesAgo(7))])
        yield* expectEntries(w, [
          ['Approve deploy', 'Mac · work', 'needs approval', '12m'],
          ['Bisect flake', 'Box · default', 'waiting', '7m'],
          ['Land the fix', 'Mac · personal', 'waiting', '3m'],
          ['Refactor parser', 'Mac · personal', 'working'],
          ['Write docs', 'Mac · work', 'working'],
          ['Old idea', 'Mac · personal', 'idle'],
        ])
      }),
    ),
  )

  it.effect('follows a session that changes state on its home', () =>
    phone({ pairings: [personal, work] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).sessions([session('a', 'Refactor parser', 'working')])
        yield* w.home(work).sessions([session('b', 'Write docs', 'waiting', minutesAgo(1))])
        yield* expectEntries(w, [
          ['Write docs', 'waiting'],
          ['Refactor parser', 'working'],
        ])
        yield* w.home(personal).sessions([session('a', 'Refactor parser', 'waiting', minutesAgo(5))])
        yield* expectEntries(w, [
          ['Refactor parser', 'Mac · personal', 'waiting', '5m'],
          ['Write docs', 'Mac · work', 'waiting'],
        ])
      }),
    ),
  )

  it.effect(
    'shows a home that went offline as offline entries that keep its last sessions, below the live ones',
    () =>
      phone({ pairings: [personal, linux] }, (w) =>
        Effect.gen(function* () {
          yield* w
            .home(personal)
            .sessions([
              session('a', 'Land the fix', 'waiting', minutesAgo(30)),
              session('b', 'Refactor parser', 'working'),
            ])
          yield* w.home(linux).sessions([session('c', 'Bisect flake', 'working')])
          yield* w.home(personal).offline()
          yield* expectEntries(w, [
            ['Bisect flake', 'Box · default', 'working'],
            ['Mac · personal', 'Mac is offline', 'offline'],
            ['Land the fix', 'Mac · personal', 'offline'],
            ['Refactor parser', 'Mac · personal', 'offline'],
          ])
          yield* w.home(personal).sessions([session('b', 'Refactor parser', 'working')])
          yield* expectEntries(w, [
            ['Bisect flake', 'working'],
            ['Refactor parser', 'Mac · personal', 'working'],
          ])
        }),
      ),
  )

  it.effect('names the home and the address when a home cannot be reached', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        const reason = 'Mac did not answer at wss://cloud.attn.codes/v1/homes/mac/device within 10 s'
        yield* w.home(personal).lost(reason)
        yield* expectEntries(w, [['Mac · personal', reason, 'unreachable']])
      }),
    ),
  )

  it.effect('says when a home no longer allows this phone, and keeps the other homes live', () =>
    phone({ pairings: [personal, linux] }, (w) =>
      Effect.gen(function* () {
        const reason = 'Mac no longer allows this phone; pair it again from Settings → Phones'
        yield* w.home(personal).sessions([session('a', 'Land the fix', 'working')])
        yield* w.home(linux).sessions([session('b', 'Bisect flake', 'working')])
        yield* w.home(personal).closed(reason, true)
        yield* expectEntries(w, [
          ['Bisect flake', 'Box · default', 'working'],
          ['Mac · personal', reason, 'not allowed'],
          ['Land the fix', 'Mac · personal', 'offline'],
        ])
      }),
    ),
  )

  it.effect('shows the names the home welcomes the phone with, after a rename on the home', () =>
    phone({ pairings: [personal, work] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).welcome(4, { profileName: 'side projects' })
        assert.deepStrictEqual(w.saves().at(-1), [{ ...personal, profileName: 'side projects' }, work])
        yield* w.home(personal).sessions([session('a', 'Land the fix', 'working')])
        yield* w.home(work).sessions([session('b', 'Write docs', 'working')])
        yield* expectEntries(w, [
          ['Land the fix', 'Mac · side projects'],
          ['Write docs', 'Mac · work'],
        ])
      }),
    ),
  )

  it.effect('forgets a home that is not connected from its queue entry, and keeps its other pairings', () =>
    phone({ pairings: [personal, work] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(work).sessions([session('b', 'Write docs', 'working')])
        yield* w.home(personal).offline()
        yield* expectEntries(w, [
          ['Write docs', 'Mac · work', 'working'],
          ['Mac · personal', 'Mac is offline', 'offline'],
        ])
        const forget = Locator.inside(nth(testId('queue-entry'), -1), role('button', 'Forget'))
        yield* w.press(forget)
        assert.deepStrictEqual(w.saves(), [])
        yield* w
          .expect(role('alert'))
          .toHaveText(
            'Mac is not connected, so it cannot revoke this phone now. Its notifications keep arriving until you revoke this phone in attn → Settings → Phones on Mac.',
          )
        yield* w.press(role('button', 'Keep'))
        yield* w.expect(role('alert')).toBeAbsent()
        yield* expectEntries(w, [
          ['Write docs', 'Mac · work', 'working'],
          ['Mac · personal', 'Mac is offline', 'offline'],
        ])
        yield* w.press(forget)
        yield* w.press(role('button', 'Forget anyway'))
        assert.deepStrictEqual(w.saves().at(-1), [work])
        yield* expectEntries(w, [['Write docs', 'Mac · work', 'working']])
      }),
    ),
  )

  it.effect('revokes a pairing on its home before it drops the pairing from the phone', () =>
    phone({ pairings: [personal, work] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).welcome(13)
        yield* w.home(personal).sessions([session('a', 'Land the fix', 'waiting', minutesAgo(2))])
        yield* w.home(work).sessions([session('b', 'Write docs', 'working')])
        yield* w.press(role('tab', 'Pairings'))
        yield* w.press(Locator.inside(nth(testId('pairing-row'), 0), role('button', 'Forget')))
        const revoke = w.home(personal).request('pairing_revoke')
        const forgetting = Locator.inside(nth(testId('pairing-row'), 0), role('button', 'Forgetting…'))
        assert.deepStrictEqual(yield* w.prop(forgetting, 'accessibilityState'), { disabled: true })
        assert.strictEqual(yield* count(w, testId('pairing-row')), 2)
        assert.deepStrictEqual(w.saves(), [])
        yield* w.replyTo(revoke, { event: 'pairing_revoke_result' })
        assert.deepStrictEqual(w.saves().at(-1), [work])
        yield* w.press(role('tab', 'Queue'))
        yield* expectEntries(w, [['Write docs', 'Mac · work', 'working']])
      }),
    ),
  )

  it.effect(
    'keeps the pairing and says what keeps arriving when the home refuses the revoke or is too old for it',
    () =>
      phone({ pairings: [personal, work] }, (w) =>
        Effect.gen(function* () {
          yield* w.home(personal).welcome(13)
          yield* w.home(work).welcome(12)
          yield* w.press(role('tab', 'Pairings'))
          yield* w.press(Locator.inside(nth(testId('pairing-row'), 0), role('button', 'Forget')))
          yield* w.refuse(w.home(personal).request('pairing_revoke'), 'Mac went offline')
          yield* w
            .expect(Locator.inside(nth(testId('pairing-row'), 0), role('alert')))
            .toHaveText(
              'Mac did not revoke this phone: Mac went offline. Its notifications keep arriving until you revoke this phone in attn → Settings → Phones on Mac.',
            )
          yield* w.press(Locator.inside(nth(testId('pairing-row'), -1), role('button', 'Forget')))
          assert.deepStrictEqual(w.sent('pairing_revoke').length, 1)
          yield* w
            .expect(Locator.inside(nth(testId('pairing-row'), -1), role('alert')))
            .toHaveText(
              'attn on Mac is too old to revoke this phone from here. Its notifications keep arriving until you revoke this phone in attn → Settings → Phones on Mac.',
            )
          assert.strictEqual(yield* count(w, testId('pairing-row')), 2)
          assert.deepStrictEqual(w.saves(), [])
        }),
      ),
  )

  it.effect('forgets at once a pairing its home already ended, but warns on a non-revoked refusal', () =>
    phone({ pairings: [personal, work] }, (w) =>
      Effect.gen(function* () {
        yield* w
          .home(personal)
          .closed('Mac no longer allows this phone; pair it again from Settings → Phones', true)
        yield* w.home(work).closed('Mac refused this phone: Phone access is off', false)
        yield* w.press(role('tab', 'Pairings'))
        yield* w.press(Locator.inside(nth(testId('pairing-row'), 0), role('button', 'Forget')))
        assert.deepStrictEqual(w.saves().at(-1), [work])
        assert.strictEqual(yield* count(w, testId('pairing-row')), 1)
        yield* w.press(Locator.inside(nth(testId('pairing-row'), 0), role('button', 'Forget')))
        yield* w
          .expect(role('alert'))
          .toHaveText(
            'Mac is not connected, so it cannot revoke this phone now. Its notifications keep arriving until you revoke this phone in attn → Settings → Phones on Mac.',
          )
        assert.strictEqual(yield* count(w, testId('pairing-row')), 1)
        assert.strictEqual(w.saves().length, 1)
        assert.deepStrictEqual(w.sent('pairing_revoke'), [])
      }),
    ),
  )

  it.effect('clears a stale forget warning when the home reconnects or closes', () =>
    phone({ pairings: [personal, work] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).offline()
        yield* w.home(work).offline()
        yield* w.press(role('tab', 'Pairings'))
        yield* w.press(Locator.inside(nth(testId('pairing-row'), 0), role('button', 'Forget')))
        yield* w.press(Locator.inside(nth(testId('pairing-row'), -1), role('button', 'Forget')))
        assert.strictEqual(yield* count(w, role('alert')), 2)
        yield* w.home(personal).welcome(13)
        assert.strictEqual(yield* count(w, role('alert')), 1)
        yield* w
          .home(work)
          .closed('Mac ended this pairing; to use it again, pair from Settings → Phones', true)
        yield* w.expect(role('alert')).toBeAbsent()
      }),
    ),
  )
})

describe('the crew stays anchored at the top', () => {
  it.effect('lists the Chief first and keeps a member in its row as its state changes', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w
          .home(personal)
          .sessions(
            [
              session('s-plain', 'plain agent', 'waiting', minutesAgo(20)),
              member('s-keel', 'keel', 'Keel', 'working'),
              member('s-chief', 'z-chief', 'Tendril', 'idle', null, true),
            ],
            [betweenSessions('alder', 'Alder')],
          )
        yield* expectHeadings(w, ['Crew · 3', 'Your turn · 1'])
        yield* expectEntries(w, [
          ['Tendril', 'Chief', 'idle'],
          ['Alder', 'between sessions'],
          ['Keel', 'working'],
          ['plain agent'],
        ])
        yield* w.expect(Locator.text('1 waiting')).toExist()

        yield* w
          .home(personal)
          .sessions(
            [
              session('s-plain', 'plain agent', 'waiting', minutesAgo(20)),
              member('s-keel', 'keel', 'Keel', 'waiting', minutesAgo(5)),
              member('s-chief', 'z-chief', 'Tendril', 'idle', null, true),
            ],
            [betweenSessions('alder', 'Alder')],
          )
        yield* expectHeadings(w, ['Crew · 3', 'Your turn · 1'])
        yield* expectEntries(w, [['Tendril'], ['Alder'], ['Keel', 'waiting', '5m'], ['plain agent']])
        yield* w.expect(Locator.text('2 waiting')).toExist()
      }),
    ),
  )

  it.effect(
    'shows a member on an unreachable outpost, or on a home that went offline, offline in its row',
    () =>
      phone({ pairings: [personal] }, (w) =>
        Effect.gen(function* () {
          yield* w
            .home(personal)
            .sessions(
              [{ ...member('s-keel', 'keel', 'Keel', 'waiting', minutesAgo(5)), host: 'gpu', offline: true }],
              [betweenSessions('alder', 'Alder')],
            )
          yield* expectHeadings(w, ['Crew · 2'])
          yield* expectEntries(w, [
            ['Alder', 'between sessions'],
            ['Keel', 'gpu', 'offline'],
          ])
          yield* w.expect(Locator.text('1 waiting')).toBeAbsent()

          yield* w.home(personal).offline()
          yield* expectHeadings(w, ['Crew · 2', 'Offline · 1'])
          yield* expectEntries(w, [
            ['Alder', 'offline'],
            ['Keel', 'offline'],
            ['Mac', 'offline'],
          ])
        }),
      ),
  )

  it.effect('names the home of each member when several homes are paired', () =>
    phone({ pairings: [personal, linux] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(linux).sessions([], [betweenSessions('chief-box', 'Moss', true)])
        yield* w
          .home(personal)
          .sessions(
            [member('s-keel', 'keel', 'Keel', 'idle')],
            [betweenSessions('chief-mac', 'Tendril', true)],
          )
        yield* expectEntries(w, [
          ['Moss', 'Box'],
          ['Tendril', 'Mac'],
          ['Keel', 'Mac'],
        ])
      }),
    ),
  )

  it.effect('counts a crew between sessions as something to show instead of saying there are no agents', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).sessions([], [betweenSessions('alder', 'Alder')])
        yield* w.expect(Locator.text('No agents yet.')).toBeAbsent()
      }),
    ),
  )

  it.effect('shows a home on api 7 as before, with no Crew section and nothing to start', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).welcome(7)
        yield* w
          .home(personal)
          .sessions([
            session('s-waits', 'waits', 'waiting', minutesAgo(5)),
            session('s-works', 'works', 'working'),
            session('s-rests', 'rests', 'idle'),
          ])
        yield* expectHeadings(w, ['Your turn · 1', 'Working · 1', 'Other agents · 1'])
        yield* w.expect(Locator.text('between sessions')).toBeAbsent()
      }),
    ),
  )
})

describe('forgetting a pairing', () => {
  const pushToken: PushToken = { platform: 'apns', environment: 'production', token: 'aa'.repeat(32) }
  const waitSeed = (id: string, title: string, tender: string): GardenSeed => ({
    id,
    slug: title.toLowerCase().replaceAll(' ', '-'),
    title,
    status: 'growing',
    tender,
    claimed: true,
    ready: false,
    plotId: null,
    waitsFor: [],
    progress: null,
    checks: null,
    stateChangedAt: minutesAgo(5),
    reason: null,
    wait: {
      note: 'Wait for green',
      deadline: now + 60 * 60_000,
      conditions: [],
      wakes: 'open_session',
      tenderSession: null,
      resumeBlocked: null,
      atRisk: null,
      ended: null,
    },
  })
  const personalSeed = waitSeed('s-1', 'Ship personal', 'Keel')
  const workSeed = waitSeed('s-2', 'Ship work', 'Alder')
  const detailOf = (seed: GardenSeed): SeedDetail => ({
    seed,
    body: seed.title,
    bodyTooLarge: null,
    bodyDocJson: null,
    bodyDocSha256: null,
    bodyDocTooLarge: null,
    checks: [],
    children: [],
    log: [],
    logTotal: 0,
  })
  const askWithShot = (id: string, subject: string, age: number): PhoneAsk => ({
    id,
    sessionId: 's-1',
    subject,
    parts: [{ markdown: '![shot](shot.png)', question: null, amendedAt: null }],
    createdAt: minutesAgo(age),
    seedSlug: null,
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
  })
  const personalAsk = askWithShot('a-1', 'Check personal', 3)
  const workAsk = askWithShot('a-2', 'Check work', 2)
  const linuxAsk = askWithShot('a-3', 'Check box', 1)
  const loadShot = (w: World, pairing: Pairing, askId: string) =>
    w.answer(
      w.take('fetchImage', (call) => call.pairingId === pairing.id && loadsAskImage('shot.png', askId)(call)),
      'data:image/png;base64,c2hvdA==',
    )
  const mentioned = (w: World, pairing: Pairing, askId: string) =>
    w.replyTo(
      w.home(pairing).request('ask_seed_mentions', (command) => command['ask_id'] === askId),
      { event: 'ask_seed_mentions_result', mentions: [] },
    )
  const openSeed = (w: World, pairing: Pairing, seed: GardenSeed) =>
    Effect.gen(function* () {
      yield* w.press(role('button', seed.title))
      yield* w.seedDetail(
        w.home(pairing).request('seed_get', (command) => command['seed_id'] === seed.id),
        detailOf(seed),
      )
    })
  const noteOf = (w: World) => w.prop(textbox('Note'), 'value')
  const cancelWaitShown = (w: World) =>
    count(w, Locator.text('End the wait without waking anyone?', { exact: true }))
  const refusePush = (w: World, homeId: string, message: string) =>
    w.refuse(
      w.take('registerPush', (call) => call.home.homeId === homeId),
      message,
    )

  it.effect(
    "drops the forgotten pairing's refusals, notes, drafts and waits, keeps the other pairings, and loads its images again",
    () =>
      phone({ pairings: [personal, work, linux] }, (w) =>
        Effect.gen(function* () {
          yield* w.pushToken(pushToken)
          yield* w.home(personal).welcome(13)
          yield* refusePush(w, 'mac', 'mac refused')
          yield* w.home(work).welcome(13)
          yield* refusePush(w, 'mac', 'mac refused')
          yield* w.home(linux).welcome(13)
          yield* refusePush(w, 'box', 'box refused')
          yield* w
            .home(personal)
            .sessions(
              [{ ...session('s-1', 'Land the fix', 'waiting', minutesAgo(2)), terminalId: 't-1' }],
              [betweenSessions('keel', 'Keel')],
            )
          yield* w
            .home(work)
            .sessions(
              [{ ...session('s-2', 'Write docs', 'waiting', minutesAgo(1)), terminalId: 't-2' }],
              [betweenSessions('alder', 'Alder')],
            )
          yield* w.home(linux).sessions([])
          yield* w.home(personal).garden([personalSeed])
          yield* w.home(work).garden([workSeed])
          yield* w.home(personal).asks([personalAsk])
          yield* loadShot(w, personal, 'a-1')
          yield* w.home(work).asks([workAsk])
          yield* loadShot(w, work, 'a-2')
          yield* w.home(linux).asks([linuxAsk])
          yield* loadShot(w, linux, 'a-3')

          yield* w.press(keel)
          yield* replyToStart(w, personal, 'keel', 'Keel gone')
          yield* w.press(Locator.text('Alder', { exact: true }))
          yield* replyToStart(w, work, 'alder', 'Alder gone')
          yield* w.press(nth(role('button', 'Cancel'), 0))
          yield* w.press(nth(role('button', 'Cancel'), 0))
          assert.strictEqual(yield* cancelWaitShown(w), 2)

          yield* openSession(w, Locator.text('Land the fix', { exact: true }), personal, 't-1')
          yield* typeInto(w, 'personal draft')
          yield* backToQueue(w)
          yield* openSession(w, Locator.text('Write docs', { exact: true }), work, 't-2')
          yield* typeInto(w, 'work draft')
          yield* backToQueue(w)

          yield* w.press(nth(testId('ask-entry'), 0))
          yield* mentioned(w, personal, 'a-1')
          yield* w.type(textbox('Note'), 'personal ask note')
          yield* w.press(testId('ask-send'))
          yield* w.refuse(w.home(personal).request('ask_answer'), 'personal offline')
          yield* w.press(role('button', '‹ Queue'))
          yield* w.press(nth(testId('ask-entry'), 1))
          yield* mentioned(w, work, 'a-2')
          yield* w.type(textbox('Note'), 'work ask note')
          yield* w.press(testId('ask-send'))
          yield* w.refuse(w.home(work).request('ask_answer'), 'work offline')
          yield* w.press(role('button', '‹ Queue'))

          yield* w.press(role('tab', 'Garden'))
          yield* openSeed(w, personal, personalSeed)
          yield* w.type(textbox('Note'), 'personal seed note')
          yield* w.press(role('button', '‹ Garden'))
          yield* openSeed(w, work, workSeed)
          yield* w.type(textbox('Note'), 'work seed note')

          yield* w.press(role('tab', 'Pairings'))
          yield* w.home(personal).closed('Mac ended this pairing', true)
          yield* w.home(linux).closed('Box ended this pairing', true)
          yield* w.press(Locator.inside(nth(testId('pairing-row'), 0), role('button', 'Forget')))
          assert.deepStrictEqual(w.saves().at(-1), [work, linux])
          yield* w.expect(Locator.text('Mac: mac refused')).toExist()
          yield* w.expect(Locator.text('Box: box refused')).toExist()
          yield* w.press(Locator.inside(nth(testId('pairing-row'), -1), role('button', 'Forget')))
          assert.deepStrictEqual(w.saves().at(-1), [work])
          yield* w.expect(Locator.text('Mac: mac refused')).toExist()
          yield* w.expect(Locator.text('Box: box refused')).toBeAbsent()

          yield* w.press(role('tab', 'Queue'))
          yield* w.expect(Locator.text('Alder gone')).toExist()
          assert.strictEqual(yield* cancelWaitShown(w), 1)
          yield* w.press(nth(testId('ask-entry'), 0))
          yield* mentioned(w, work, 'a-2')
          assert.strictEqual(yield* noteOf(w), 'work ask note')
          yield* w.expect(Locator.text('Not sent: work offline')).toExist()
          yield* w.press(role('button', '‹ Queue'))
          yield* openSession(w, Locator.text('Write docs', { exact: true }), work, 't-2')
          assert.strictEqual(yield* w.prop(composer, 'value'), 'work draft')
          yield* backToQueue(w)
          yield* w.press(role('tab', 'Garden'))
          yield* openSeed(w, work, workSeed)
          assert.strictEqual(yield* noteOf(w), 'work seed note')

          const again = { ...personal, pairedAt: personal.pairedAt + 60_000 }
          yield* w.press(role('tab', 'Pairings'))
          yield* w.type(textbox('Pairing code'), 'code')
          yield* w.press(role('button', 'Pair'))
          yield* w.answer(w.take('pair'), again)
          assert.deepStrictEqual(w.saves().at(-1), [work, again])
          yield* w.home(again).welcome(13)
          yield* w.answer(
            w.take('registerPush', (call) => call.home.homeId === again.homeId),
            undefined,
          )
          yield* w
            .home(again)
            .sessions(
              [{ ...session('s-1', 'Land the fix', 'waiting', minutesAgo(2)), terminalId: 't-1' }],
              [betweenSessions('keel', 'Keel')],
            )
          yield* w.home(again).garden([personalSeed])
          yield* w.home(again).asks([personalAsk])
          yield* loadShot(w, again, 'a-1')

          yield* w.press(role('tab', 'Queue'))
          yield* w.expect(Locator.text('Keel gone')).toBeAbsent()
          yield* w.expect(Locator.text('Alder gone')).toExist()
          assert.strictEqual(yield* cancelWaitShown(w), 1)
          yield* w.expect(role('button', 'Wake now')).toExist()
          yield* w.press(nth(testId('ask-entry'), 0))
          yield* mentioned(w, again, 'a-1')
          assert.strictEqual(yield* noteOf(w), '')
          yield* w.expect(Locator.text('Not sent: personal offline')).toBeAbsent()
          yield* w.press(role('button', '‹ Queue'))
          yield* w.press(role('tab', 'Garden'))
          yield* openSeed(w, again, personalSeed)
          assert.strictEqual(yield* noteOf(w), '')
          yield* w.press(role('tab', 'Queue'))
          yield* openSession(w, Locator.text('Land the fix', { exact: true }), again, 't-1')
          assert.strictEqual(yield* w.prop(composer, 'value'), '')
        }),
      ),
  )
})

describe('starting a member between sessions from the phone', () => {
  const keelBetweenSessions = (w: World) => w.home(personal).sessions([], [betweenSessions('keel', 'Keel')])
  const starts = (w: World) => w.sent('crew_start').length

  it.effect('sends the start on a tap, shows it is starting, and the same row becomes the live session', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* keelBetweenSessions(w)
        yield* expectEntries(w, [['Keel', 'between sessions']])

        yield* w.press(keel)
        assert.deepStrictEqual(w.sent('crew_start'), [
          { pairingId: personal.id, command: { cmd: 'crew_start', crew_member: 'keel' } },
        ])
        yield* expectEntries(w, [['Keel', 'starting…']])

        yield* replyToStart(w, personal, 'keel')
        yield* w
          .home(personal)
          .sessions([{ ...member('s-keel', 'keel', 'Keel', 'launching'), terminalId: 't-keel' }])
        yield* expectEntries(w, [['Keel', 'launching']])

        yield* openSession(w, keel, personal, 't-keel')
        yield* w.expect(composer).toExist()
      }),
    ),
  )

  it.effect("names the member, not the session title, on a crew session's row", () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w
          .home(personal)
          .sessions([{ ...member('s-keel', 'keel', 'Keel', 'idle'), terminalId: 't-keel' }])
        yield* expectEntries(w, [['Keel']])
        yield* w.expect(Locator.text('Keel day')).toBeAbsent()
      }),
    ),
  )

  it.effect('names the member, not the session title, at the top of the session a crew row opens', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w
          .home(personal)
          .sessions([{ ...member('s-keel', 'keel', 'Keel', 'idle'), terminalId: 't-keel' }])
        yield* openSession(w, keel, personal, 't-keel')
        yield* w.expect(role('button', '‹ Queue')).toExist()
        yield* w.expect(Locator.text('Keel', { exact: true })).toExist()
        yield* w.expect(Locator.text('Keel day')).toBeAbsent()
      }),
    ),
  )

  it.effect('sends one start however many times the starting row is tapped', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* keelBetweenSessions(w)
        yield* w.press(keel)
        assert.strictEqual(starts(w), 1)
        yield* expectNoStartOffered(w, 'Keel')
        assert.strictEqual(starts(w), 1)
        yield* replyToStart(w, personal, 'keel')
      }),
    ),
  )

  it.effect('shows the reason the home refused the start, and lets the person try again', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        const reason = 'Keel launches in /gone, which is not there'
        yield* keelBetweenSessions(w)
        yield* w.press(keel)
        yield* replyToStart(w, personal, 'keel', reason)
        yield* expectEntries(w, [['Keel', 'between sessions', reason]])

        yield* w.press(keel)
        assert.strictEqual(starts(w), 2)
        yield* expectEntries(w, [['Keel', 'starting…']])
        yield* replyToStart(w, personal, 'keel')
      }),
    ),
  )

  it.effect('offers the start again when the woken session ended before the home ever listed it', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* keelBetweenSessions(w)
        yield* w.press(keel)
        yield* replyToStart(w, personal, 'keel')
        yield* expectEntries(w, [['Keel', 'between sessions']])

        yield* w.press(keel)
        assert.strictEqual(starts(w), 2)
        yield* expectEntries(w, [['Keel', 'starting…']])
        yield* replyToStart(w, personal, 'keel')
      }),
    ),
  )

  it.effect('offers no start on a home that is offline', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* keelBetweenSessions(w)
        yield* w.home(personal).offline()
        yield* expectEntries(w, [
          ['Keel', 'offline'],
          ['Mac', 'offline'],
        ])
        yield* expectNoStartOffered(w, 'Keel')
      }),
    ),
  )
})

describe('a session that is starting', () => {
  it.effect('shows the step its launch runs on its row, then the step that failed with its error', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).welcome(11)
        yield* w.home(personal).sessions([
          {
            ...session('a', 'Land the fix', 'launching'),
            launch: { step: 'Create worktree brisk-heron from origin/main', error: null },
          },
        ])
        yield* expectEntries(w, [
          ['Land the fix', 'Create worktree brisk-heron from origin/main', 'launching'],
        ])
        yield* w.home(personal).sessions([
          {
            ...session('a', 'Land the fix', 'launching'),
            launch: { step: 'Start Claude Code', error: 'claude: command not found' },
          },
        ])
        yield* expectEntries(w, [
          ['Land the fix', 'Start Claude Code failed: claude: command not found', 'failed'],
        ])
        yield* w.home(personal).sessions([session('a', 'Land the fix', 'working')])
        const shown = yield* entries(w)
        assert.strictEqual(shown.length, 1)
        assert.notInclude(shown[0], 'Start Claude Code')
      }),
    ),
  )

  it.effect(
    'shows the launch step in the session, then failed with its error, with keys and Send off until a terminal arrives',
    () =>
      phone({ pairings: [personal] }, (w) =>
        Effect.gen(function* () {
          yield* w.home(personal).welcome(11)
          yield* w.home(personal).sessions([
            {
              ...session('a', 'Land the fix', 'launching'),
              launch: { step: 'Create worktree brisk-heron from origin/main', error: null },
            },
          ])
          yield* w.press(Locator.text('Land the fix', { exact: true }))
          yield* w.expect(terminal).toBeAbsent()
          yield* w.expect(Locator.text('launching · Mac · personal', { exact: true })).toExist()
          yield* w
            .expect(Locator.text('Create worktree brisk-heron from origin/main', { exact: true }))
            .toExist()
          assert.isTrue(yield* disabled(w, role('button', '^C')))
          assert.isTrue(yield* disabled(w, send))

          yield* w.home(personal).sessions([
            {
              ...session('a', 'Land the fix', 'launching'),
              launch: { step: 'Start Claude Code', error: 'claude: command not found' },
            },
          ])
          yield* w.expect(terminal).toBeAbsent()
          yield* w.expect(Locator.text('failed · Mac · personal', { exact: true })).toExist()
          yield* w.expect(Locator.text('launching · Mac · personal', { exact: true })).toBeAbsent()
          yield* w
            .expect(Locator.text('Start Claude Code failed: claude: command not found', { exact: true }))
            .toExist()
          assert.isTrue(yield* disabled(w, role('button', '^C')))
          assert.isTrue(yield* disabled(w, send))

          yield* w
            .home(personal)
            .sessions([{ ...session('a', 'Land the fix', 'working'), terminalId: 't-a' }])
          yield* expectTerminal(w, personal, 't-a')
          yield* w.expect(Locator.text('working · Mac · personal', { exact: true })).toExist()
          assert.isFalse(yield* disabled(w, role('button', '^C')))
          assert.isFalse(yield* disabled(w, send))
        }),
      ),
  )
})

describe('a link in a session terminal', () => {
  it.effect('opens in the browser when the terminal reports a tap on it', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        const url = 'https://example.com/pull/16482'
        yield* w.home(personal).welcome(13)
        yield* w.home(personal).sessions([{ ...session('a', 'Land the fix', 'working'), terminalId: 't-a' }])
        yield* openSession(w, Locator.text('Land the fix', { exact: true }), personal, 't-a')
        yield* w.page(personal, 't-a', { t: 'link', url })
        assert.deepInclude(w.device.log(), { _tag: 'OpenURL', url })
      }),
    ),
  )
})

describe('an empty queue', () => {
  it.effect('says there are no agents only once the welcomed home has listed its sessions', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).welcome(4)
        yield* w.expect(Locator.text('No agents yet.')).toBeAbsent()
        yield* w.home(personal).sessions([])
        yield* w.expect(Locator.text('No agents yet.')).toExist()
      }),
    ),
  )
})

describe('pairing', () => {
  const code = JSON.stringify({ v: 1, home_id: 'mac' })
  const newPairing: Pairing = { ...personal, pairedAt: personal.pairedAt + 60_000 }
  const onPairings = <E>(body: (w: World) => Effect.Effect<void, E, TestHost.TestHost>) =>
    phone({ pairings: [] }, (w) => Effect.andThen(w.press(role('tab', 'Pairings')), body(w)))

  it.effect('loads the pairings this phone keeps when it starts, and links to each', () =>
    phone({ pairings: [personal, linux] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).sessions([session('a', 'Land the fix', 'working')])
        yield* w.home(linux).sessions([session('b', 'Bisect flake', 'working')])
        yield* expectEntries(w, [
          ['Bisect flake', 'Box · default'],
          ['Land the fix', 'Mac · personal'],
        ])
      }),
    ),
  )

  it.effect('says on the queue and on Pairings when this phone cannot read its pairings', () =>
    phone({ unreadablePairings: 'the message failed authentication' }, (w) =>
      Effect.gen(function* () {
        const said = 'attn could not read this phone’s pairings: the message failed authentication'
        yield* w.expect(role('alert')).toHaveText(said)
        yield* w.press(role('tab', 'Pairings'))
        yield* w.expect(role('alert')).toHaveText(said)
      }),
    ),
  )

  it.effect('asks to pair when this phone has no pairings', () =>
    phone({ pairings: [] }, (w) =>
      Effect.gen(function* () {
        yield* w.expect(Locator.text('Pair this phone with attn to see your agents here.')).toExist()
        yield* w.press(role('button', 'Pair a home'))
        yield* w.expect(role('button', 'Scan a pairing code')).toExist()
      }),
    ),
  )

  it.effect('pairs with a scanned code, saves the pairing and shows its queue', () =>
    onPairings((w) =>
      Effect.gen(function* () {
        yield* w.press(role('button', 'Scan a pairing code'))
        yield* w.answer(w.take('scan'), code)
        const pairing = w.take('pair')
        assert.strictEqual(pairing.code, code)
        yield* w.expect(role('button', 'Pairing…')).toExist()
        yield* w.answer(pairing, newPairing)
        assert.deepStrictEqual(w.saves().at(-1), [newPairing])
        yield* w.expect(role('header', 'Queue')).toExist()
        yield* w.home(newPairing).sessions([session('a', 'Land the fix', 'working')])
        yield* expectEntries(w, [['Land the fix', 'Mac · personal']])
      }),
    ),
  )

  it.effect('pairs with a pasted code', () =>
    onPairings((w) =>
      Effect.gen(function* () {
        yield* w.type(textbox('Pairing code'), `  ${code}\n`)
        yield* w.press(role('button', 'Pair'))
        const pairing = w.take('pair')
        assert.strictEqual(pairing.code, code)
        yield* w.answer(pairing, newPairing)
        assert.deepStrictEqual(w.saves().at(-1), [newPairing])
        yield* w.home(newPairing).sessions([session('a', 'Land the fix', 'working')])
        yield* expectEntries(w, [['Land the fix', 'Mac · personal']])
      }),
    ),
  )

  it.effect('connects afresh even when the home and profile are the ones already paired', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).closed('Mac ended this pairing', true)
        yield* w.press(role('tab', 'Pairings'))
        yield* w.type(textbox('Pairing code'), code)
        yield* w.press(role('button', 'Pair'))
        yield* w.answer(w.take('pair'), newPairing)
        assert.deepStrictEqual(w.links(), [
          `open ${personal.id}`,
          `close ${personal.id}`,
          `open ${personal.id}`,
        ])
        yield* w.home(newPairing).sessions([session('a', 'Land the fix', 'working')])
        yield* w.press(role('tab', 'Queue'))
        yield* expectEntries(w, [['Land the fix', 'Mac · personal']])
      }),
    ),
  )

  it.effect('keeps every link running when only a profile name changes', () =>
    phone({ pairings: [personal, work] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).welcome(4, { profileName: 'side projects' })
        assert.deepStrictEqual(w.links(), [`open ${personal.id}`, `open ${work.id}`])
      }),
    ),
  )

  it.effect('shows why pairing failed, and keeps the code to try again', () =>
    onPairings((w) =>
      Effect.gen(function* () {
        const reason =
          'That QR code is not an attn pairing code. Open Settings → Phones on your computer and scan the code it shows.'
        yield* w.type(textbox('Pairing code'), 'hello')
        yield* w.press(role('button', 'Pair'))
        yield* w.refuse(w.take('pair'), reason)
        yield* w.expect(role('alert')).toHaveText(reason)
        yield* w.press(role('button', 'Pair'))
        const again = w.take('pair')
        assert.strictEqual(again.code, 'hello')
        yield* w.refuse(again, reason)
      }),
    ),
  )

  it.effect('goes back to the Scan button when the person cancels the scan', () =>
    onPairings((w) =>
      Effect.gen(function* () {
        yield* w.press(role('button', 'Scan a pairing code'))
        yield* w.answer(w.take('scan'), null)
        assert.deepStrictEqual(pendingOf(w, 'pair'), [])
        yield* w.expect(role('button', 'Scan a pairing code')).toExist()
      }),
    ),
  )
})

describe("the app's place on the screen", () => {
  const withSessions = (w: World) =>
    Effect.gen(function* () {
      yield* w.home(personal).welcome(4)
      yield* w.home(personal).sessions([
        { ...session('a', 'Land the fix', 'waiting', minutesAgo(2)), terminalId: 't-a' },
        { ...session('b', 'Write docs', 'waiting', minutesAgo(1)), terminalId: 't-b' },
      ])
    })
  const comesBack = (w: World) =>
    Effect.gen(function* () {
      w.device.setAppState('background')
      yield* w.settle
      w.device.setAppState('active')
      yield* w.settle
    })
  const tap = (w: World, sessionId: string) =>
    w.tap({ homeId: personal.homeId, profileId: personal.profileId, sessionId, askId: '', call: '' })
  const expectConnecting = (w: World) =>
    Effect.gen(function* () {
      yield* w.expect(Locator.text('Connecting to Mac…')).toExist()
      yield* w.expect(Locator.text('This session is gone.')).toBeAbsent()
      yield* w.expect(testId('home-offline')).toBeAbsent()
    })

  it.effect(
    'keeps the open terminal on its session while the app is away, and live again once the home is back',
    () =>
      phone({ pairings: [personal] }, (w) =>
        Effect.gen(function* () {
          yield* withSessions(w)
          yield* openSession(w, Locator.text('Land the fix', { exact: true }), personal, 't-a')
          w.device.setAppState('background')
          yield* w.settle
          yield* expectTerminal(w, personal, 't-a')
          w.device.setAppState('active')
          yield* w.settle
          yield* w.home(personal).welcome(4)
          yield* expectTerminal(w, personal, 't-a')
          yield* w.expect(testId('home-offline')).toBeAbsent()
          assert.isFalse(yield* disabled(w, role('button', '^C')))
        }),
      ),
  )

  it.effect('shows the tapped session connecting, never offline or gone, while the app comes back', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* withSessions(w)
        yield* comesBack(w)
        yield* tap(w, 'c')
        yield* expectConnecting(w)
        yield* w.home(personal).welcome(4)
        yield* expectConnecting(w)
        yield* w
          .home(personal)
          .sessions([{ ...session('c', 'Ship the release', 'waiting', minutesAgo(1)), terminalId: 't-c' }])
        yield* expectTerminal(w, personal, 't-c')
        yield* w.expect(Locator.text('Ship the release', { exact: true })).toExist()
      }),
    ),
  )

  it.effect('shows a cached session connecting, not offline, until its home is back', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* withSessions(w)
        yield* comesBack(w)
        yield* tap(w, 'a')
        yield* expectTerminal(w, personal, 't-a')
        yield* w.expect(Locator.text('connecting… · Mac · personal', { exact: true })).toExist()
        yield* w.expect(testId('home-offline')).toBeAbsent()
        yield* w.home(personal).welcome(4)
        yield* w.expect(Locator.text('waiting · Mac · personal', { exact: true })).toExist()
        yield* w.expect(testId('home-offline')).toBeAbsent()
      }),
    ),
  )

  it.effect('drops every link while the app is in the background, and links again when it returns', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).sessions([session('a', 'Land the fix', 'working')])
        w.device.setAppState('background')
        yield* w.settle
        assert.deepStrictEqual(w.links(), [`open ${personal.id}`, `close ${personal.id}`])
        yield* w.home(personal).sessions([session('a', 'Land the fix', 'waiting', minutesAgo(1))])
        yield* expectEntries(w, [['Land the fix', 'working']])
        w.device.setAppState('active')
        yield* w.settle
        assert.deepStrictEqual(w.links().at(-1), `open ${personal.id}`)
        yield* expectEntries(w, [['Land the fix', 'waiting']])
      }),
    ),
  )
})

describe('push notifications', () => {
  const register = (w: World, pairing: Pairing, pushToken: PushToken) =>
    w.answer(
      w.take(
        'registerPush',
        (call) =>
          call.home.cloud === pairing.cloud &&
          call.home.homeId === pairing.homeId &&
          call.token.token === pushToken.token,
      ),
      undefined,
    )

  it.effect('registers every welcomed home, and each again when the push service rotates the token', () =>
    phone({ pairings: [personal, work, linux] }, (w) =>
      Effect.gen(function* () {
        const first: PushToken = { platform: 'fcm', token: 'first-token:APA91b' }
        const rotated: PushToken = { platform: 'fcm', token: 'rotated-token:APA91b' }
        yield* w.home(personal).welcome(4)
        assert.deepStrictEqual(pendingOf(w, 'registerPush'), [])
        yield* w.home(personal).sessions([])
        yield* w.home(work).sessions([])
        yield* w.pushToken(first)
        yield* register(w, personal, first)
        assert.deepStrictEqual(pendingOf(w, 'registerPush'), [])
        yield* w.home(linux).welcome(4)
        yield* register(w, linux, first)
        yield* w.home(linux).sessions([])
        yield* w.pushToken(rotated)
        yield* register(w, personal, rotated)
        yield* register(w, linux, rotated)
        assert.deepStrictEqual(pendingOf(w, 'registerPush'), [])
      }),
    ),
  )

  it.effect(
    'names each home that refused the token until it accepts one, and says when notifications are off',
    () =>
      phone({ pairings: [personal, linux] }, (w) =>
        Effect.gen(function* () {
          const pushToken: PushToken = { platform: 'fcm', token: 'a-token:APA91b' }
          const refusal = 'Attn Cloud refused this phone’s push token (403): device is not on the allowlist'
          const off = notificationsOff('android')
          yield* w.pushToken(pushToken)
          yield* w.home(personal).welcome(4)
          yield* w.refuse(
            w.take('registerPush', (call) => call.home.homeId === personal.homeId),
            refusal,
          )
          yield* w.home(linux).welcome(4)
          yield* register(w, linux, pushToken)
          yield* w.expect(Locator.text(`Mac: ${refusal}`)).toExist()
          yield* w.home(personal).welcome(4)
          yield* register(w, personal, pushToken)
          yield* w.expect(Locator.text(`Mac: ${refusal}`)).toBeAbsent()
          yield* w.refusePush(off)
          yield* w.expect(Locator.text(off)).toExist()
        }),
      ),
  )

  it.effect('opens the session a notification names when it is tapped', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.press(role('tab', 'Pairings'))
        yield* w.home(personal).welcome(4)
        yield* w
          .home(personal)
          .sessions([{ ...session('a', 'Land the fix', 'waiting', minutesAgo(2)), terminalId: 't-a' }])
        yield* w.tap({
          homeId: personal.homeId,
          profileId: personal.profileId,
          sessionId: 'a',
          askId: '',
          call: '',
        })
        yield* expectTerminal(w, personal, 't-a')
        yield* w.expect(Locator.text('Land the fix', { exact: true })).toExist()
      }),
    ),
  )

  it.effect('shows the tapped session connecting when the tap launches the app', () =>
    phone({ pairings: [personal], pairingsLoad: 'pending' }, (w) =>
      Effect.gen(function* () {
        yield* w.tap({
          homeId: personal.homeId,
          profileId: personal.profileId,
          sessionId: 'a',
          askId: '',
          call: '',
        })
        yield* w.expect(Locator.text('Connecting…')).toExist()
        yield* w.answer(w.take('loadPairings'), [personal])
        yield* w.expect(Locator.text('Connecting to Mac…')).toExist()
        yield* w.home(personal).welcome(4)
        yield* w
          .home(personal)
          .sessions([{ ...session('a', 'Land the fix', 'waiting', minutesAgo(2)), terminalId: 't-a' }])
        yield* expectTerminal(w, personal, 't-a')
      }),
    ),
  )

  it.effect(
    'reconciles delivered notifications once both sessions and asks arrive, on later updates, after reconnect, and on forget',
    () =>
      phone({ pairings: [personal] }, (w) =>
        Effect.gen(function* () {
          const openAsk = {
            id: 'a-open',
            sessionId: 's-wait',
            subject: 'Ship it?',
            parts: [],
            createdAt: minutesAgo(3),
            seedSlug: null,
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
          }
          const answeredAsk = {
            ...openAsk,
            id: 'a-done',
            reply: { answers: [], note: '', files: [], dismissed: false, answeredAt: minutesAgo(1) },
          }

          yield* w.home(personal).welcome(17)
          yield* w
            .home(personal)
            .sessions([
              { ...session('s-wait', 'Waiter', 'waiting', minutesAgo(2)), turnOwed: true },
              { ...session('s-approve', 'Approver', 'needs_approval', minutesAgo(1)), turnOwed: true },
              { ...session('s-work', 'Worker', 'working'), turnOwed: true },
              { ...session('s-idle', 'Idler', 'idle'), turnOwed: true },
              session('s-quiet', 'Quiet', 'idle'),
            ])
          assert.deepStrictEqual(w.reconciled(), [])

          yield* w.home(personal).asks([openAsk, answeredAsk])
          assert.deepStrictEqual(w.reconciled(), [
            {
              homeId: personal.homeId,
              profileId: personal.profileId,
              activeIds: ['s:s-wait', 's:s-approve', 's:s-work', 's:s-idle', 'a:a-open'],
            },
          ])

          yield* w
            .home(personal)
            .sessions([
              session('s-wait', 'Waiter', 'working'),
              { ...session('s-approve', 'Approver', 'needs_approval', minutesAgo(1)), turnOwed: true },
            ])
          assert.deepStrictEqual(w.reconciled().at(-1), {
            homeId: personal.homeId,
            profileId: personal.profileId,
            activeIds: ['s:s-approve', 'a:a-open'],
          })

          yield* w.home(personal).asks([{ ...openAsk, reply: answeredAsk.reply }])
          assert.deepStrictEqual(w.reconciled().at(-1), {
            homeId: personal.homeId,
            profileId: personal.profileId,
            activeIds: ['s:s-approve'],
          })

          const countBeforeReconnect = w.reconciled().length
          yield* w.home(personal).welcome(17)
          yield* w
            .home(personal)
            .sessions([
              { ...session('s-approve', 'Approver', 'needs_approval', minutesAgo(1)), turnOwed: true },
            ])
          assert.strictEqual(w.reconciled().length, countBeforeReconnect)
          yield* w.home(personal).asks([])
          assert.strictEqual(w.reconciled().length, countBeforeReconnect + 1)

          yield* w.home(personal).closed('revoked', true)
          yield* w.press(role('tab', 'Pairings'))
          yield* w.press(role('button', 'Forget'))
          assert.deepStrictEqual(w.reconciled().at(-1), {
            homeId: personal.homeId,
            profileId: personal.profileId,
            activeIds: [],
          })
        }),
      ),
  )
})

describe('push reconciliation with an older home', () => {
  it.effect(
    'leaves delivered notifications alone while the home does not report which sessions owe a turn',
    () =>
      phone({ pairings: [personal] }, (w) =>
        Effect.gen(function* () {
          yield* w.home(personal).welcome(16)
          yield* w.home(personal).sessions([session('s-idle', 'Idler', 'idle')])
          yield* w.home(personal).asks([])
          assert.deepStrictEqual(w.reconciled(), [])
        }),
      ),
  )
})

describe('answering an agent from the phone', () => {
  const withSessions = (api: number) => (w: World) =>
    Effect.gen(function* () {
      yield* w.home(personal).welcome(api)
      yield* w.home(personal).sessions([
        { ...session('a', 'Land the fix', 'waiting', minutesAgo(2)), terminalId: 't-a' },
        { ...session('b', 'Write docs', 'waiting', minutesAgo(1)), terminalId: 't-b' },
      ])
    })
  const landTheFix = Locator.text('Land the fix', { exact: true })
  const writeDocs = Locator.text('Write docs', { exact: true })
  const prompted = (w: World, sessionId: string, text: string) =>
    w
      .home(personal)
      .request('submit_prompt', (command) => command['session_id'] === sessionId && command['text'] === text)

  it.effect('keeps the words in the composer until the home delivers them', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* withSessions(4)(w)
        yield* openSession(w, landTheFix, personal, 't-a')
        yield* typeInto(w, 'Yes, land it.')
        yield* w.press(send)
        yield* w.replyTo(prompted(w, 'a', 'Yes, land it.'), {
          event: 'submit_result',
          delivered: false,
          message: 'session input blocked by pending approval',
        })
        assert.strictEqual(yield* w.prop(composer, 'value'), 'Yes, land it.')
        yield* w.expect(Locator.text('session input blocked by pending approval')).toExist()
        yield* w.press(send)
        yield* w.replyTo(prompted(w, 'a', 'Yes, land it.'), { event: 'submit_result', delivered: true })
        assert.strictEqual(yield* w.prop(composer, 'value'), '')
        yield* w.expect(Locator.text('session input blocked by pending approval')).toBeAbsent()
      }),
    ),
  )

  it.effect('keeps each session’s draft while the person moves between sessions', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* withSessions(4)(w)
        yield* openSession(w, landTheFix, personal, 't-a')
        yield* typeInto(w, 'Half a thought')
        yield* backToQueue(w)
        yield* openSession(w, writeDocs, personal, 't-b')
        assert.strictEqual(yield* w.prop(composer, 'value'), '')
        yield* typeInto(w, 'Ship the docs.')
        yield* backToQueue(w)
        yield* openSession(w, landTheFix, personal, 't-a')
        assert.strictEqual(yield* w.prop(composer, 'value'), 'Half a thought')
      }),
    ),
  )

  it.effect('keeps words typed while an earlier prompt was being delivered', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* withSessions(4)(w)
        yield* openSession(w, writeDocs, personal, 't-b')
        yield* typeInto(w, 'Ship the docs.')
        yield* w.press(send)
        const delivering = prompted(w, 'b', 'Ship the docs.')
        yield* typeInto(w, 'And the changelog.')
        yield* w.replyTo(delivering, { event: 'submit_result', delivered: true })
        assert.strictEqual(yield* w.prop(composer, 'value'), 'And the changelog.')
        assert.isFalse(yield* disabled(w, send))
      }),
    ),
  )

  it.effect('sends a key to the terminal, and turns the keys off where no terminal shows', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).welcome(4)
        yield* w
          .home(personal)
          .sessions([
            { ...session('a', 'Land the fix', 'waiting', minutesAgo(2)), terminalId: 't-a' },
            session('c', 'No terminal yet', 'working', minutesAgo(1)),
          ])
        yield* openSession(w, landTheFix, personal, 't-a')
        yield* w.press(role('button', '^C'))
        assert.deepStrictEqual(w.posted().at(-1), { t: 'key', key: 'CtrlC' })
        yield* w.expect(testId('terminal-status')).toBeAbsent()
        yield* backToQueue(w)
        yield* w.press(Locator.text('No terminal yet', { exact: true }))
        yield* w.expect(Locator.text('This session has no terminal.')).toExist()
        assert.isTrue(yield* disabled(w, role('button', '^C')))
      }),
    ),
  )

  it.effect('shows what the terminal says, and what it could not send', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* withSessions(4)(w)
        yield* w.press(landTheFix)
        yield* w.page(personal, 't-a', { t: 'input', data: 'y' })
        yield* w.expect(testId('terminal-status')).toHaveText('Not sent: Mac is not connected.')
        yield* w.page(personal, 't-a', { t: 'status', text: 'opening…' })
        yield* w.expect(testId('terminal-status')).toHaveText('opening…')
        yield* w.page(personal, 't-a', { t: 'status', text: '' })
        yield* w.expect(testId('terminal-status')).toBeAbsent()
      }),
    ),
  )

  it.effect('closes the keyboard when the person taps the terminal, and only then', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* withSessions(4)(w)
        yield* openSession(w, landTheFix, personal, 't-a')
        yield* w.page(personal, 't-a', { t: 'tap', near: { rows: ['$ '], spots: [{ row: 0, at: 0 }] } })
        w.device.showKeyboard(336)
        yield* w.settle
        assert.isTrue(yield* keyboardOpen(w))
        yield* w.page(personal, 't-a', { t: 'tap', near: { rows: ['$ '], spots: [{ row: 0, at: 0 }] } })
        assert.isFalse(yield* keyboardOpen(w))
      }),
    ),
  )

  it.effect('goes back to the queue on Android Back from a session', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* withSessions(4)(w)
        yield* openSession(w, landTheFix, personal, 't-a')
        w.device.showKeyboard(336)
        yield* w.settle
        assert.isTrue(yield* keyboardOpen(w))
        w.device.pressBack()
        yield* w.settle
        assert.strictEqual(yield* w.screenHeader(), 'Queue')
        yield* w.press(landTheFix)
        assert.isFalse(yield* keyboardOpen(w))
      }),
    ),
  )

  it.effect('says the home is not connected and turns the keys and Send off until it is back', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* withSessions(4)(w)
        yield* openSession(w, landTheFix, personal, 't-a')
        yield* typeInto(w, 'Yes')
        yield* w.home(personal).lost('Mac: no answer for 10 s; reconnecting')
        yield* w
          .expect(testId('home-offline'))
          .toHaveText('Mac: no answer for 10 s; reconnecting. Keys and Send work again when it is back.')
        assert.isTrue(yield* disabled(w, role('button', '^C')))
        assert.isTrue(yield* disabled(w, send))
        yield* w.home(personal).welcome(4)
        yield* w.expect(testId('home-offline')).toBeAbsent()
        assert.isFalse(yield* disabled(w, role('button', '^C')))
        yield* expectTerminal(w, personal, 't-a')
      }),
    ),
  )

  it.effect('offers Hide to close the keyboard only while the keyboard is open', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* withSessions(4)(w)
        yield* openSession(w, landTheFix, personal, 't-a')
        yield* w.expect(role('button', 'Hide')).toBeAbsent()
        w.device.showKeyboard(336)
        yield* w.settle
        yield* w.press(role('button', 'Hide'))
        yield* w.expect(role('button', 'Hide')).toBeAbsent()
      }),
    ),
  )

  it.effect('says why when the home is too old to open terminals', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* withSessions(3)(w)
        yield* w.press(landTheFix)
        yield* w.expect(terminal).toBeAbsent()
        yield* w
          .expect(
            Locator.text(
              'attn on Mac is too old to open terminals from a phone. Update it to the latest attn.',
            ),
          )
          .toExist()
        assert.isTrue(yield* disabled(w, role('button', '^C')))
      }),
    ),
  )

  it.effect('sets, shows, and clears a session bell override on api 16 and hides it on older homes', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).welcome(15)
        yield* w.home(personal).sessions([{ ...session('a', 'Land the fix', 'working'), terminalId: 't-a' }])
        yield* w.press(landTheFix)
        yield* w.expect(testId('session-bell-button')).toBeAbsent()

        yield* w.home(personal).welcome(16, {
          pushPrefs: { default_level: HomeGatewayPushLevel.All },
        })
        yield* w.expect(testId('session-bell-button')).toHaveText('Bell')

        yield* w.press(testId('session-bell-button'))
        yield* w.expect(testId('session-bell-panel')).toExist()
        yield* w.press(role('button', 'All phones'))
        yield* w.press(role('button', '1h'))
        yield* w.press(role('button', 'Muted'))

        const setCall = w.home(personal).request('push_bell_set')
        assert.deepStrictEqual(setCall.command, {
          cmd: 'push_bell_set',
          session_id: 'a',
          level: 'none',
          scope: 'session',
          until: new Date(now + 60 * 60_000).toISOString(),
        })
        yield* w.replyTo(setCall, { event: 'push_bell_set_result', session_id: 'a' })

        yield* w.home(personal).sessions([
          {
            ...session('a', 'Land the fix', 'working'),
            terminalId: 't-a',
            pushBell: { level: 'none', scope: 'session', until: now + 60 * 60_000 },
          },
        ])
        yield* w.expect(testId('session-bell-button')).toHaveText('Muted')
        yield* w.press(role('button', 'Reset to default'))

        const clearCall = w.home(personal).request('push_bell_clear')
        assert.deepStrictEqual(clearCall.command, {
          cmd: 'push_bell_clear',
          session_id: 'a',
          scope: 'session',
        })
        yield* w.replyTo(clearCall, {
          event: 'push_bell_clear_result',
          session_id: 'a',
          error: 'session closed',
        })
        yield* w.expect(role('alert', 'session closed')).toExist()

        yield* w.press(role('button', 'Reset to default'))
        const retryClear = w.home(personal).request('push_bell_clear')
        yield* w.replyTo(retryClear, { event: 'push_bell_clear_result', session_id: 'a' })
        yield* w.home(personal).sessions([{ ...session('a', 'Land the fix', 'working'), terminalId: 't-a' }])
        yield* w.expect(testId('session-bell-button')).toHaveText('Bell')
        yield* w.expect(role('button', 'Reset to default')).toBeAbsent()
      }),
    ),
  )

  it.effect('shows and changes per-pairing push default and pause state on PairingsScreen at api 16', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.press(role('tab', 'Pairings'))
        yield* w.home(personal).welcome(15)
        yield* w.expect(role('button', 'Pause')).toBeAbsent()

        yield* w.home(personal).welcome(16, {
          pushPrefs: { default_level: HomeGatewayPushLevel.All },
        })
        yield* w.expect(role('button', 'Pause')).toExist()

        yield* w.press(role('button', 'Attention'))
        const levelCall = w.home(personal).request('push_prefs_set')
        assert.deepStrictEqual(levelCall.command, {
          cmd: 'push_prefs_set',
          default_level: 'attention',
        })
        yield* w.replyTo(levelCall, { event: 'push_prefs_set_result' })
        yield* w.home(personal).pushPrefs({ default_level: HomeGatewayPushLevel.Attention })
        assert.deepStrictEqual(yield* w.prop(role('button', 'Attention'), 'accessibilityState'), {
          selected: true,
          disabled: false,
        })

        yield* w.press(role('button', 'Pause'))
        const pauseCall = w.home(personal).request('push_prefs_set')
        assert.deepStrictEqual(pauseCall.command, { cmd: 'push_prefs_set', paused: true })
        yield* w.replyTo(pauseCall, { event: 'push_prefs_set_result' })
        yield* w.home(personal).pushPrefs({
          default_level: HomeGatewayPushLevel.Attention,
          paused: true,
        })
        yield* w.expect(Locator.text('online · notifications paused')).toExist()

        yield* w.press(role('button', 'Resume'))
        const resumeCall = w.home(personal).request('push_prefs_set')
        assert.deepStrictEqual(resumeCall.command, { cmd: 'push_prefs_set', paused: false })
        yield* w.replyTo(resumeCall, { event: 'push_prefs_set_result', error: 'pairing missing' })
        yield* w.expect(role('alert', 'pairing missing')).toExist()
      }),
    ),
  )

  it.effect('chooses which roles notify on the Notifications screen at api 24', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.press(role('tab', 'Pairings'))
        yield* w.home(personal).welcome(23, { pushPrefs: { default_level: HomeGatewayPushLevel.All } })
        yield* w.expect(role('button', 'Notifications')).toBeAbsent()

        const all = { notify: HomeGatewayPushNotify.All, roles: [], asks_always: true }
        yield* w
          .home(personal)
          .welcome(24, { pushPrefs: { default_level: HomeGatewayPushLevel.All, rules: all } })
        yield* w.press(role('button', 'Notifications'))
        yield* w.expect(role('switch', 'All agents')).toExist()
        assert.deepStrictEqual(yield* w.prop(role('switch', 'All agents'), 'accessibilityState'), {
          checked: true,
          disabled: false,
        })
        yield* w.expect(role('switch', 'Builder')).toBeAbsent()

        yield* w.press(role('switch', 'Chosen roles'))
        const chose = w.home(personal).request('push_prefs_set')
        assert.deepStrictEqual(chose.command, {
          cmd: 'push_prefs_set',
          rules: {
            notify: 'roles',
            roles: ['crew', 'orchestrator', 'builder', 'pathfinder', 'prototyper', 'other'],
            asks_always: true,
          },
        })
        yield* w.replyTo(chose, { event: 'push_prefs_set_result' })
        yield* w.home(personal).pushPrefs({
          default_level: HomeGatewayPushLevel.All,
          rules: { notify: HomeGatewayPushNotify.Roles, roles: ['crew', 'builder'], asks_always: true },
        })
        assert.deepStrictEqual(yield* w.prop(role('switch', 'Pathfinder'), 'accessibilityState'), {
          checked: false,
          disabled: false,
        })
        yield* w.expect(role('image', 'Crew')).toExist()

        const sent = w.sent('push_prefs_set').length
        yield* Effect.exit(w.press(role('switch', 'Chosen roles')))
        assert.strictEqual(w.sent('push_prefs_set').length, sent)

        yield* w.press(role('switch', 'Builder'))
        const muted = w.home(personal).request('push_prefs_set')
        assert.deepStrictEqual(muted.command, {
          cmd: 'push_prefs_set',
          rules: { notify: 'roles', roles: ['crew'], asks_always: true },
        })
        yield* w.replyTo(muted, { event: 'push_prefs_set_result' })

        yield* w.press(role('switch', 'Always notify asks'))
        const asks = w.home(personal).request('push_prefs_set')
        assert.deepStrictEqual(asks.command, {
          cmd: 'push_prefs_set',
          rules: { notify: 'roles', roles: ['crew', 'builder'], asks_always: false },
        })
        yield* w.replyTo(asks, { event: 'push_prefs_set_result', error: 'home refused' })
        yield* w.expect(role('alert', 'home refused')).toExist()
      }),
    ),
  )
})
