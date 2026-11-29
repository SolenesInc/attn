import { Locator, Scene } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import { linkTarget, type Pairing } from 'attn-phone-core/pairing'
import type { Home, QueueSession } from 'attn-phone-core/queue'
import { Effect } from 'effect'
import {
  AppMessage,
  AppNoDeps,
  LoadPairings,
  PairWithCode,
  RegisterPush,
  SavePairings,
  RevokePairing,
  ScanCode,
  StartCrewMember,
  linkTo,
  notificationTaps,
  pushTokens,
  type AppModel,
} from './App'
import { notificationsOff, pushHomeKey, type PushToken } from './push'

const personal: Pairing = {
  id: 'mac/p-personal',
  cloud: 'https://cloud.attn.codes',
  homeId: 'mac',
  homeNoisePub: 'key',
  homeName: 'Mac',
  profileId: 'p-personal',
  profileName: 'personal',
  pairedAt: Date.parse('2026-11-01T09:00:00Z'),
}
const work: Pairing = { ...personal, id: 'mac/p-work', profileId: 'p-work', profileName: 'work' }
const linux: Pairing = {
  ...personal,
  id: 'box/p-default',
  homeId: 'box',
  homeName: 'Box',
  profileId: 'p-default',
  profileName: 'default',
}

const now = Date.parse('2026-11-02T12:00:00Z')
const minutesAgo = (minutes: number) => now - minutes * 60_000

const session = (
  id: string,
  title: string,
  state: QueueSession['state'],
  waitingSince: number | null = null,
): QueueSession => ({
  id,
  title,
  agent: 'claude',
  state,
  waitingSince,
  host: null,
  offline: false,
  terminalId: null,
  crewMember: null,
  crewMemberName: null,
  chief: false,
  launch: null,
})

const home = (pairing: Pairing): Home => ({
  pairing,
  api: 4,
  link: 0,
  status: 'connecting',
  reason: '',
  revoked: false,
  sessions: [],
  crewBetweenSessions: [],
  listed: false,
  asks: [],
  garden: null,
})

const paired = (...pairings: ReadonlyArray<Pairing>): AppModel => ({
  screen: 'queue',
  dark: false,
  loaded: true,
  unreadablePairings: '',
  foreground: true,
  homes: pairings.map(home),
  crewStarts: {},
  forgets: {},
  pairingFlow: 'idle',
  pairingMessage: '',
  typedCode: '',
  now,
  pushToken: null,
  pushNote: '',
  pushRefusals: {},
})

const link = (pairing: Pairing) => linkTo(linkTarget(pairing)).key

const testId = (id: string): Locator.Locator => ({
  description: `testID ${JSON.stringify(id)}`,
  all: (root) => Locator.elements(root).filter((node) => node.props?.['testID'] === id),
})

const role = (name: string, label?: string): Locator.Locator => ({
  description: `role ${name}${label === undefined ? '' : ` ${JSON.stringify(label)}`}`,
  all: (root) =>
    Locator.elements(root).filter(
      (node) =>
        node.props?.['accessibilityRole'] === name &&
        (label === undefined || node.props['accessibilityLabel'] === label || Locator.textOf(node) === label),
    ),
})

const nth = (locator: Locator.Locator, index: number): Locator.Locator => ({
  description: `${locator.description} #${index}`,
  all: (root) => {
    const found = locator.all(root)
    const node = found.at(index)
    return node === undefined ? [] : [node]
  },
})

type S = Scene.Steps<typeof AppNoDeps>

const shownEntries = (s: S) => s.all(testId('queue-entry')).map(Locator.textOf)

const expectEntries = (s: S, expected: ReadonlyArray<ReadonlyArray<string>>) => {
  const shown = shownEntries(s)
  assert.strictEqual(shown.length, expected.length, `entries shown: ${JSON.stringify(shown)}`)
  expected.forEach((parts, index) => {
    for (const part of parts) assert.include(shown[index], part)
  })
}

const expectHeadings = (s: S, headings: ReadonlyArray<string>) =>
  assert.deepStrictEqual(s.all(role('header')).map(Locator.textOf), [
    'Queue',
    ...headings.map((heading) => heading.toUpperCase()),
  ])

const press = (s: S, locator: Locator.Locator) => s.fire(locator, 'press', {})

const expectNoStartOffered = (s: S, name: string) =>
  assert.isFalse(
    s.all(role('button')).some((node) => Locator.textOf(node).includes(name)),
    `${name} is offered as something to tap`,
  )

const keel = Locator.text('Keel', { exact: true })

const welcomed = (pairing: Pairing, api: number) =>
  AppMessage.WelcomedByHome({
    pairingId: pairing.id,
    api,
    homeName: pairing.homeName,
    profileName: pairing.profileName,
  })

const sessions = (pairing: Pairing, list: ReadonlyArray<QueueSession>) =>
  AppMessage.ReceivedSessions({ pairingId: pairing.id, sessions: list })

describe('the queue merges every pairing into one list', () => {
  it.effect('puts waiting agents first, longest waiting first, across homes and profiles', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given(paired(personal, work, linux))
        .subscription(
          link(personal),
          sessions(personal, [
            session('a', 'Refactor parser', 'working'),
            session('b', 'Land the fix', 'waiting', minutesAgo(3)),
            session('c', 'Old idea', 'idle'),
          ]),
        )
        .subscription(
          link(work),
          sessions(work, [
            session('a', 'Approve deploy', 'needs_approval', minutesAgo(12)),
            session('d', 'Write docs', 'working'),
          ]),
        )
        .subscription(link(linux), sessions(linux, [session('e', 'Bisect flake', 'waiting', minutesAgo(7))]))
      expectEntries(s, [
        ['Approve deploy', 'Mac · work', 'needs approval', '12m'],
        ['Bisect flake', 'Box · default', 'waiting', '7m'],
        ['Land the fix', 'Mac · personal', 'waiting', '3m'],
        ['Refactor parser', 'Mac · personal', 'working'],
        ['Write docs', 'Mac · work', 'working'],
        ['Old idea', 'Mac · personal', 'idle'],
      ])
    }),
  )

  it.effect('follows a session that changes state on its home', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given(paired(personal, work))
        .subscription(link(personal), sessions(personal, [session('a', 'Refactor parser', 'working')]))
        .subscription(link(work), sessions(work, [session('b', 'Write docs', 'waiting', minutesAgo(1))]))
      expectEntries(s, [
        ['Write docs', 'waiting'],
        ['Refactor parser', 'working'],
      ])
      s.subscription(
        link(personal),
        sessions(personal, [session('a', 'Refactor parser', 'waiting', minutesAgo(5))]),
      )
      expectEntries(s, [
        ['Refactor parser', 'Mac · personal', 'waiting', '5m'],
        ['Write docs', 'Mac · work', 'waiting'],
      ])
    }),
  )

  it.effect(
    'shows a home that went offline as offline entries that keep its last sessions, below the live ones',
    () =>
      Effect.gen(function* () {
        const s = yield* Scene.make(AppNoDeps, {})
        s.given(paired(personal, linux))
          .subscription(
            link(personal),
            sessions(personal, [
              session('a', 'Land the fix', 'waiting', minutesAgo(30)),
              session('b', 'Refactor parser', 'working'),
            ]),
          )
          .subscription(link(linux), sessions(linux, [session('c', 'Bisect flake', 'working')]))
          .subscription(link(personal), AppMessage.WentOffline({ pairingId: personal.id }))
        expectEntries(s, [
          ['Bisect flake', 'Box · default', 'working'],
          ['Mac · personal', 'Mac is offline', 'offline'],
          ['Land the fix', 'Mac · personal', 'offline'],
          ['Refactor parser', 'Mac · personal', 'offline'],
        ])
        s.subscription(link(personal), sessions(personal, [session('b', 'Refactor parser', 'working')]))
        expectEntries(s, [
          ['Bisect flake', 'working'],
          ['Refactor parser', 'Mac · personal', 'working'],
        ])
      }),
  )

  it.effect('names the home and the address when a home cannot be reached', () =>
    Effect.gen(function* () {
      const reason = 'Mac did not answer at wss://cloud.attn.codes/v1/homes/mac/device within 10 s'
      const s = yield* Scene.make(AppNoDeps, {})
      s.given(paired(personal)).subscription(
        link(personal),
        AppMessage.LostHome({ pairingId: personal.id, reason }),
      )
      expectEntries(s, [['Mac · personal', reason, 'unreachable']])
    }),
  )

  it.effect('says when a home no longer allows this phone, and keeps the other homes live', () =>
    Effect.gen(function* () {
      const reason = 'Mac no longer allows this phone; pair it again from Settings → Phones'
      const s = yield* Scene.make(AppNoDeps, {})
      s.given(paired(personal, linux))
        .subscription(link(personal), sessions(personal, [session('a', 'Land the fix', 'working')]))
        .subscription(link(linux), sessions(linux, [session('b', 'Bisect flake', 'working')]))
        .subscription(
          link(personal),
          AppMessage.ClosedByHome({ pairingId: personal.id, reason, revoked: true }),
        )
      expectEntries(s, [
        ['Bisect flake', 'Box · default', 'working'],
        ['Mac · personal', reason, 'not allowed'],
        ['Land the fix', 'Mac · personal', 'offline'],
      ])
    }),
  )

  it.effect('shows the names the home welcomes the phone with, after a rename on the home', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given(paired(personal, work))
        .subscription(
          link(personal),
          AppMessage.WelcomedByHome({
            api: 4,
            pairingId: personal.id,
            homeName: 'Mac',
            profileName: 'side projects',
          }),
        )
        .expectExact(SavePairings.make({ pairings: [{ ...personal, profileName: 'side projects' }, work] }))
        .resolve(SavePairings, AppMessage.SucceededSavePairings())
        .subscription(link(personal), sessions(personal, [session('a', 'Land the fix', 'working')]))
        .subscription(link(work), sessions(work, [session('b', 'Write docs', 'working')]))
      expectEntries(s, [
        ['Land the fix', 'Mac · side projects'],
        ['Write docs', 'Mac · work'],
      ])
    }),
  )

  it.effect('forgets a home that is not connected from its queue entry, and keeps its other pairings', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given(paired(personal, work))
        .subscription(link(work), sessions(work, [session('b', 'Write docs', 'working')]))
        .subscription(link(personal), AppMessage.WentOffline({ pairingId: personal.id }))
      expectEntries(s, [
        ['Write docs', 'Mac · work', 'working'],
        ['Mac · personal', 'Mac is offline', 'offline'],
      ])
      press(s, Locator.inside(nth(testId('queue-entry'), -1), role('button', 'Forget'))).expectNone()
      s.expect(role('alert')).toHaveText(
        'Mac is not connected, so it cannot revoke this phone now. Its notifications keep arriving until you revoke this phone in attn → Settings → Phones on Mac.',
      )
      press(s, role('button', 'Keep'))
      s.expect(role('alert')).toBeAbsent()
      expectEntries(s, [
        ['Write docs', 'Mac · work', 'working'],
        ['Mac · personal', 'Mac is offline', 'offline'],
      ])
      press(s, Locator.inside(nth(testId('queue-entry'), -1), role('button', 'Forget')))
      press(s, role('button', 'Forget anyway'))
        .expectExact(SavePairings.make({ pairings: [work] }))
        .resolve(SavePairings, AppMessage.SucceededSavePairings())
      expectEntries(s, [['Write docs', 'Mac · work', 'working']])
    }),
  )

  it.effect('revokes a pairing on its home before it drops the pairing from the phone', () =>
    Effect.gen(function* () {
      const revoke = RevokePairing.make({ pairingId: personal.id })
      const s = yield* Scene.make(AppNoDeps, {})
      s.given({ ...paired(personal, work), screen: 'pairings' })
        .subscription(link(personal), welcomed(personal, 13))
        .subscription(
          link(personal),
          sessions(personal, [session('a', 'Land the fix', 'waiting', minutesAgo(2))]),
        )
        .subscription(link(work), sessions(work, [session('b', 'Write docs', 'working')]))
      press(s, Locator.inside(nth(testId('pairing-row'), 0), role('button', 'Forget')))
        .expectExact(revoke)
        .keepPending(revoke)
      const forgetting = Locator.inside(nth(testId('pairing-row'), 0), role('button', 'Forgetting…'))
      assert.deepStrictEqual(s.all(forgetting)[0]?.props?.['accessibilityState'], { disabled: true })
      assert.strictEqual(s.all(testId('pairing-row')).length, 2)
      s.resolve(revoke, AppMessage.SucceededRevokePairing({ pairingId: personal.id }))
        .expectExact(SavePairings.make({ pairings: [work] }))
        .resolve(SavePairings, AppMessage.SucceededSavePairings())
      press(s, role('tab', 'Queue'))
      expectEntries(s, [['Write docs', 'Mac · work', 'working']])
    }),
  )

  it.effect(
    'keeps the pairing and says what keeps arriving when the home refuses the revoke or is too old for it',
    () =>
      Effect.gen(function* () {
        const revoke = RevokePairing.make({ pairingId: personal.id })
        const s = yield* Scene.make(AppNoDeps, {})
        s.given({ ...paired(personal, work), screen: 'pairings' })
          .subscription(link(personal), welcomed(personal, 13))
          .subscription(link(work), welcomed(work, 12))
        press(s, Locator.inside(nth(testId('pairing-row'), 0), role('button', 'Forget')))
          .expectExact(revoke)
          .resolve(
            revoke,
            AppMessage.FailedRevokePairing({ pairingId: personal.id, message: 'Mac went offline' }),
          )
        s.expect(Locator.inside(nth(testId('pairing-row'), 0), role('alert'))).toHaveText(
          'Mac did not revoke this phone: Mac went offline. Its notifications keep arriving until you revoke this phone in attn → Settings → Phones on Mac.',
        )
        press(s, Locator.inside(nth(testId('pairing-row'), -1), role('button', 'Forget'))).expectNone()
        s.expect(Locator.inside(nth(testId('pairing-row'), -1), role('alert'))).toHaveText(
          'attn on Mac is too old to revoke this phone from here. Its notifications keep arriving until you revoke this phone in attn → Settings → Phones on Mac.',
        )
        assert.strictEqual(s.all(testId('pairing-row')).length, 2)
      }),
  )

  it.effect('forgets at once a pairing its home already ended, but warns on a non-revoked refusal', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given({ ...paired(personal, work), screen: 'pairings' })
        .subscription(
          link(personal),
          AppMessage.ClosedByHome({
            pairingId: personal.id,
            reason: 'Mac no longer allows this phone; pair it again from Settings → Phones',
            revoked: true,
          }),
        )
        .subscription(
          link(work),
          AppMessage.ClosedByHome({
            pairingId: work.id,
            reason: 'Mac refused this phone: Phone access is off',
            revoked: false,
          }),
        )
      press(s, Locator.inside(nth(testId('pairing-row'), 0), role('button', 'Forget')))
        .expectExact(SavePairings.make({ pairings: [work] }))
        .resolve(SavePairings, AppMessage.SucceededSavePairings())
      assert.strictEqual(s.all(testId('pairing-row')).length, 1)
      press(s, Locator.inside(nth(testId('pairing-row'), 0), role('button', 'Forget'))).expectNone()
      s.expect(role('alert')).toHaveText(
        'Mac is not connected, so it cannot revoke this phone now. Its notifications keep arriving until you revoke this phone in attn → Settings → Phones on Mac.',
      )
      assert.strictEqual(s.all(testId('pairing-row')).length, 1)
    }),
  )

  it.effect('clears a stale forget warning when the home reconnects or closes', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given({ ...paired(personal, work), screen: 'pairings' })
        .subscription(link(personal), AppMessage.WentOffline({ pairingId: personal.id }))
        .subscription(link(work), AppMessage.WentOffline({ pairingId: work.id }))
      press(s, Locator.inside(nth(testId('pairing-row'), 0), role('button', 'Forget')))
      press(s, Locator.inside(nth(testId('pairing-row'), -1), role('button', 'Forget')))
      assert.strictEqual(s.all(role('alert')).length, 2)
      s.subscription(link(personal), welcomed(personal, 13))
      assert.strictEqual(s.all(role('alert')).length, 1)
      s.subscription(
        link(work),
        AppMessage.ClosedByHome({
          pairingId: work.id,
          reason: 'Mac ended this pairing; to use it again, pair from Settings → Phones',
          revoked: true,
        }),
      )
      s.expect(role('alert')).toBeAbsent()
    }),
  )
})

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

const betweenSessions = (crewMember: string, name: string, chief = false) => ({ crewMember, name, chief })

describe('the crew stays anchored at the top', () => {
  it.effect('lists the Chief first and keeps a member in its row as its state changes', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given(paired(personal)).subscription(
        link(personal),
        AppMessage.ReceivedSessions({
          pairingId: personal.id,
          sessions: [
            session('s-plain', 'plain agent', 'waiting', minutesAgo(20)),
            member('s-keel', 'keel', 'Keel', 'working'),
            member('s-chief', 'z-chief', 'Tendril', 'idle', null, true),
          ],
          crewBetweenSessions: [betweenSessions('alder', 'Alder')],
        }),
      )
      expectHeadings(s, ['Crew · 3', 'Your turn · 1'])
      expectEntries(s, [
        ['Tendril', 'Chief', 'idle'],
        ['Alder', 'between sessions'],
        ['Keel', 'working'],
        ['plain agent'],
      ])
      s.expect(Locator.text('1 waiting')).toExist()

      s.subscription(
        link(personal),
        AppMessage.ReceivedSessions({
          pairingId: personal.id,
          sessions: [
            session('s-plain', 'plain agent', 'waiting', minutesAgo(20)),
            member('s-keel', 'keel', 'Keel', 'waiting', minutesAgo(5)),
            member('s-chief', 'z-chief', 'Tendril', 'idle', null, true),
          ],
          crewBetweenSessions: [betweenSessions('alder', 'Alder')],
        }),
      )
      expectHeadings(s, ['Crew · 3', 'Your turn · 1'])
      expectEntries(s, [['Tendril'], ['Alder'], ['Keel', 'waiting', '5m'], ['plain agent']])
      s.expect(Locator.text('2 waiting')).toExist()
    }),
  )

  it.effect(
    'shows a member on an unreachable outpost, or on a home that went offline, offline in its row',
    () =>
      Effect.gen(function* () {
        const s = yield* Scene.make(AppNoDeps, {})
        s.given(paired(personal)).subscription(
          link(personal),
          AppMessage.ReceivedSessions({
            pairingId: personal.id,
            sessions: [
              { ...member('s-keel', 'keel', 'Keel', 'waiting', minutesAgo(5)), host: 'gpu', offline: true },
            ],
            crewBetweenSessions: [betweenSessions('alder', 'Alder')],
          }),
        )
        expectHeadings(s, ['Crew · 2'])
        expectEntries(s, [
          ['Alder', 'between sessions'],
          ['Keel', 'gpu', 'offline'],
        ])
        s.expect(Locator.text('1 waiting')).toBeAbsent()

        s.subscription(link(personal), AppMessage.WentOffline({ pairingId: personal.id }))
        expectHeadings(s, ['Crew · 2', 'Offline · 1'])
        expectEntries(s, [
          ['Alder', 'offline'],
          ['Keel', 'offline'],
          ['Mac', 'offline'],
        ])
      }),
  )

  it.effect('names the home of each member when several homes are paired', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given(paired(personal, linux))
        .subscription(
          link(linux),
          AppMessage.ReceivedSessions({
            pairingId: linux.id,
            sessions: [],
            crewBetweenSessions: [betweenSessions('chief-box', 'Moss', true)],
          }),
        )
        .subscription(
          link(personal),
          AppMessage.ReceivedSessions({
            pairingId: personal.id,
            sessions: [member('s-keel', 'keel', 'Keel', 'idle')],
            crewBetweenSessions: [betweenSessions('chief-mac', 'Tendril', true)],
          }),
        )
      expectEntries(s, [
        ['Moss', 'Box'],
        ['Tendril', 'Mac'],
        ['Keel', 'Mac'],
      ])
    }),
  )

  it.effect('counts a crew between sessions as something to show instead of saying there are no agents', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given(paired(personal))
        .subscription(
          link(personal),
          AppMessage.ReceivedSessions({
            pairingId: personal.id,
            sessions: [],
            crewBetweenSessions: [betweenSessions('alder', 'Alder')],
          }),
        )
        .expect(Locator.text('No agents yet.'))
        .toBeAbsent()
    }),
  )

  it.effect('shows a home on api 7 as before, with no Crew section and nothing to start', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given(paired(personal))
        .subscription(
          link(personal),
          AppMessage.WelcomedByHome({
            pairingId: personal.id,
            api: 7,
            homeName: 'Mac',
            profileName: 'personal',
          }),
        )
        .subscription(
          link(personal),
          sessions(personal, [
            session('s-waits', 'waits', 'waiting', minutesAgo(5)),
            session('s-works', 'works', 'working'),
            session('s-rests', 'rests', 'idle'),
          ]),
        )
      expectHeadings(s, ['Your turn · 1', 'Working · 1', 'Other agents · 1'])
      s.expect(Locator.text('between sessions')).toBeAbsent()
    }),
  )
})

describe('starting a member between sessions from the phone', () => {
  const key = `${personal.id}/crew/keel`
  const startKeel = StartCrewMember.make({ key, pairingId: personal.id, crewMember: 'keel' })
  const keelBetweenSessions = AppMessage.ReceivedSessions({
    pairingId: personal.id,
    sessions: [],
    crewBetweenSessions: [betweenSessions('keel', 'Keel')],
  })

  it.effect('sends the start on a tap, shows it is starting, and the same row becomes the live session', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given(paired(personal)).subscription(link(personal), keelBetweenSessions)
      expectEntries(s, [['Keel', 'between sessions']])

      press(s, keel).expectExact(startKeel)
      expectEntries(s, [['Keel', 'starting…']])

      s.resolve(startKeel, AppMessage.SucceededStartCrewMember({ key })).subscription(
        link(personal),
        AppMessage.ReceivedSessions({
          pairingId: personal.id,
          sessions: [{ ...member('s-keel', 'keel', 'Keel', 'launching'), terminalId: 't-keel' }],
          crewBetweenSessions: [],
        }),
      )
      expectEntries(s, [['Keel', 'launching']])
    }),
  )

  it.effect("names the member, not the session title, on a crew session's row", () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given(paired(personal)).subscription(
        link(personal),
        AppMessage.ReceivedSessions({
          pairingId: personal.id,
          sessions: [{ ...member('s-keel', 'keel', 'Keel', 'idle'), terminalId: 't-keel' }],
          crewBetweenSessions: [],
        }),
      )
      expectEntries(s, [['Keel']])
      s.expect(Locator.text('Keel day')).toBeAbsent()
    }),
  )

  it.effect('sends one start however many times the starting row is tapped', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given(paired(personal)).subscription(link(personal), keelBetweenSessions)
      press(s, keel).expectExact(startKeel)
      expectNoStartOffered(s, 'Keel')
      s.resolve(startKeel, AppMessage.SucceededStartCrewMember({ key }))
    }),
  )

  it.effect('shows the reason the home refused the start, and lets the person try again', () =>
    Effect.gen(function* () {
      const reason = 'Keel launches in /gone, which is not there'
      const s = yield* Scene.make(AppNoDeps, {})
      s.given(paired(personal)).subscription(link(personal), keelBetweenSessions)
      press(s, keel).resolve(startKeel, AppMessage.FailedStartCrewMember({ key, message: reason }))
      expectEntries(s, [['Keel', 'between sessions', reason]])

      press(s, keel).expectExact(startKeel)
      expectEntries(s, [['Keel', 'starting…']])
      s.resolve(startKeel, AppMessage.SucceededStartCrewMember({ key }))
    }),
  )

  it.effect('offers the start again when the woken session ended before the home ever listed it', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given(paired(personal)).subscription(link(personal), keelBetweenSessions)
      press(s, keel).resolve(startKeel, AppMessage.SucceededStartCrewMember({ key }))
      expectEntries(s, [['Keel', 'between sessions']])

      press(s, keel).expectExact(startKeel)
      expectEntries(s, [['Keel', 'starting…']])
      s.resolve(startKeel, AppMessage.SucceededStartCrewMember({ key }))
    }),
  )

  it.effect('offers no start on a home that is offline', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given(paired(personal))
        .subscription(link(personal), keelBetweenSessions)
        .subscription(link(personal), AppMessage.WentOffline({ pairingId: personal.id }))
      expectEntries(s, [
        ['Keel', 'offline'],
        ['Mac', 'offline'],
      ])
      expectNoStartOffered(s, 'Keel')
    }),
  )
})

describe('a session that is starting', () => {
  it.effect('shows the step its launch runs on its row, then the step that failed with its error', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given(paired(personal))
        .subscription(
          link(personal),
          AppMessage.WelcomedByHome({
            api: 11,
            pairingId: personal.id,
            homeName: 'Mac',
            profileName: 'personal',
          }),
        )
        .subscription(
          link(personal),
          sessions(personal, [
            {
              ...session('a', 'Land the fix', 'launching'),
              launch: { step: 'Create worktree brisk-heron from origin/main', error: null },
            },
          ]),
        )
      expectEntries(s, [['Land the fix', 'Create worktree brisk-heron from origin/main', 'launching']])
      s.subscription(
        link(personal),
        sessions(personal, [
          {
            ...session('a', 'Land the fix', 'launching'),
            launch: { step: 'Start Claude Code', error: 'claude: command not found' },
          },
        ]),
      )
      expectEntries(s, [['Land the fix', 'Start Claude Code failed: claude: command not found', 'failed']])
      s.subscription(link(personal), sessions(personal, [session('a', 'Land the fix', 'working')]))
      const shown = shownEntries(s)
      assert.strictEqual(shown.length, 1)
      assert.notInclude(shown[0], 'Start Claude Code')
    }),
  )
})

describe('an empty queue', () => {
  it.effect('says there are no agents only once the welcomed home has listed its sessions', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given(paired(personal))
        .subscription(
          link(personal),
          AppMessage.WelcomedByHome({
            api: 4,
            pairingId: personal.id,
            homeName: 'Mac',
            profileName: 'personal',
          }),
        )
        .expect(Locator.text('No agents yet.'))
        .toBeAbsent()
        .subscription(link(personal), sessions(personal, []))
        .expect(Locator.text('No agents yet.'))
        .toExist()
    }),
  )
})

describe('pairing', () => {
  const code = JSON.stringify({ v: 1, home_id: 'mac' })
  const newPairing: Pairing = { ...personal, pairedAt: personal.pairedAt + 60_000 }

  it.effect('loads the pairings this phone keeps when it starts, and links to each', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.resolve(LoadPairings, AppMessage.SucceededLoadPairings({ pairings: [personal, linux] }))
      assert.includeMembers([...s.subscriptions], [link(personal), link(linux)])
    }),
  )

  it.effect('says on the queue and on Pairings when this phone cannot read its pairings', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.resolve(LoadPairings, AppMessage.FailedLoadPairings({ message: 'the message failed authentication' }))
      const said = 'attn could not read this phone’s pairings: the message failed authentication'
      s.expect(role('alert')).toHaveText(said)
      press(s, role('tab', 'Pairings'))
      s.expect(role('alert')).toHaveText(said)
    }),
  )

  it.effect('asks to pair when this phone has no pairings', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given({ ...paired(), homes: [] })
      s.expect(Locator.text('Pair this phone with attn to see your agents here.')).toExist()
      press(s, role('button', 'Pair a home'))
      s.expect(role('button', 'Scan a pairing code')).toExist()
    }),
  )

  it.effect('pairs with a scanned code, saves the pairing and shows its queue', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given({ ...paired(), homes: [], screen: 'pairings' })
      press(s, role('button', 'Scan a pairing code'))
        .expectExact(ScanCode.make())
        .resolve(ScanCode, AppMessage.ScannedCode({ code }))
        .expectExact(PairWithCode.make({ code }))
        .expect(role('button', 'Pairing…'))
        .toExist()
        .resolve(PairWithCode, AppMessage.SucceededPair({ pairing: newPairing }))
        .expectExact(SavePairings.make({ pairings: [newPairing] }))
        .resolve(SavePairings, AppMessage.SucceededSavePairings())
      assert.include([...s.subscriptions], link(newPairing))
      s.expect(role('header', 'Queue')).toExist()
    }),
  )

  it.effect('pairs with a pasted code', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given({ ...paired(), homes: [], screen: 'pairings' }).fire(Locator.tag('input'), 'input', {
        value: `  ${code}\n`,
      })
      press(s, role('button', 'Pair'))
        .expectExact(PairWithCode.make({ code }))
        .resolve(PairWithCode, AppMessage.SucceededPair({ pairing: newPairing }))
        .resolve(SavePairings, AppMessage.SucceededSavePairings())
      assert.include([...s.subscriptions], link(newPairing))
    }),
  )

  it.effect('shows why pairing failed, and keeps the code to try again', () =>
    Effect.gen(function* () {
      const reason =
        'That QR code is not an attn pairing code. Open Settings → Phones on your computer and scan the code it shows.'
      const s = yield* Scene.make(AppNoDeps, {})
      s.given({ ...paired(), homes: [], screen: 'pairings' }).fire(Locator.tag('input'), 'input', {
        value: 'hello',
      })
      press(s, role('button', 'Pair')).resolve(PairWithCode, AppMessage.FailedPair({ message: reason }))
      s.expect(role('alert')).toHaveText(reason)
      press(s, role('button', 'Pair')).expectExact(PairWithCode.make({ code: 'hello' }))
      s.resolve(PairWithCode, AppMessage.FailedPair({ message: reason }))
    }),
  )

  it.effect('goes back to the Scan button when the person cancels the scan', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given({ ...paired(), homes: [], screen: 'pairings' })
      press(s, role('button', 'Scan a pairing code'))
        .resolve(ScanCode, AppMessage.CancelledScan())
        .expectNone()
      s.expect(role('button', 'Scan a pairing code')).toExist()
    }),
  )
})

describe('pairing again', () => {
  it.effect('connects afresh even when the home and profile are the ones already paired', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given(paired(personal)).subscription(
        link(personal),
        AppMessage.ClosedByHome({ pairingId: personal.id, reason: 'Mac ended this pairing', revoked: true }),
      )
      const before = s.subscriptions
      const again = { ...personal, pairedAt: personal.pairedAt + 60_000 }
      s.subscription(link(personal), AppMessage.SucceededPair({ pairing: again })).resolve(
        SavePairings,
        AppMessage.SucceededSavePairings(),
      )
      assert.notInclude([...s.subscriptions], link(personal))
      assert.include([...s.subscriptions], link(again))
      assert.strictEqual(s.subscriptions.filter((key) => key.startsWith('link:')).length, 1)
      assert.notDeepEqual(s.subscriptions, before)
    }),
  )

  it.effect('keeps every link running when only a profile name changes', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given(paired(personal, work))
      const before = s.subscriptions
      s.subscription(
        link(personal),
        AppMessage.WelcomedByHome({
          api: 4,
          pairingId: personal.id,
          homeName: 'Mac',
          profileName: 'side projects',
        }),
      ).resolve(SavePairings, AppMessage.SucceededSavePairings())
      assert.deepStrictEqual(s.subscriptions, before)
    }),
  )
})

describe("the app's place on the screen", () => {
  it.effect('drops every link while the app is in the background, and links again when it returns', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given(paired(personal)).subscription(
        link(personal),
        sessions(personal, [session('a', 'Land the fix', 'working')]),
      )
      s.subscription('@effect/ui-native/kit/AppState', AppMessage.ChangedAppState({ state: 'background' }))
      assert.notInclude([...s.subscriptions], link(personal))
      s.subscription('@effect/ui-native/kit/AppState', AppMessage.ChangedAppState({ state: 'active' }))
      assert.include([...s.subscriptions], link(personal))
      expectEntries(s, [['Land the fix', 'working']])
    }),
  )
})

describe('push notifications', () => {
  const registered = (pairing: Pairing) => AppMessage.RegisteredPush({ homeKey: pushHomeKey(pairing) })
  const at = (pairing: Pairing, pushToken: PushToken) =>
    RegisterPush.make({ cloud: pairing.cloud, homeId: pairing.homeId, pushToken })
  const tokens = pushTokens.key

  it.effect('registers every welcomed home, and each again when the push service rotates the token', () =>
    Effect.gen(function* () {
      const first: PushToken = { platform: 'fcm', token: 'first-token:APA91b' }
      const rotated: PushToken = { platform: 'fcm', token: 'rotated-token:APA91b' }
      const s = yield* Scene.make(AppNoDeps, {})
      s.given(paired(personal, work, linux))
        .subscription(link(personal), welcomed(personal, 4))
        .expectNone()
        .subscription(link(personal), sessions(personal, []))
        .subscription(link(work), sessions(work, []))
        .subscription(tokens, AppMessage.ReceivedPushToken({ pushToken: first }))
        .expectExact(at(personal, first))
        .resolve(at(personal, first), registered(personal))
        .subscription(link(linux), welcomed(linux, 4))
        .expectExact(at(linux, first))
        .resolve(at(linux, first), registered(linux))
        .subscription(link(linux), sessions(linux, []))
        .subscription(tokens, AppMessage.ReceivedPushToken({ pushToken: rotated }))
        .expectExact(at(personal, rotated), at(linux, rotated))
        .resolve(at(personal, rotated), registered(personal))
        .resolve(at(linux, rotated), registered(linux))
    }),
  )

  it.effect(
    'names each home that refused the token until it accepts one, and says when notifications are off',
    () =>
      Effect.gen(function* () {
        const pushToken: PushToken = { platform: 'fcm', token: 'a-token:APA91b' }
        const refusal = 'Attn Cloud refused this phone’s push token (403): device is not on the allowlist'
        const off = notificationsOff('android')
        const s = yield* Scene.make(AppNoDeps, {})
        s.given({ ...paired(personal, linux), pushToken })
          .subscription(link(personal), welcomed(personal, 4))
          .resolve(RegisterPush, AppMessage.FailedPush({ homeKey: pushHomeKey(personal), message: refusal }))
          .subscription(link(linux), welcomed(linux, 4))
          .resolve(RegisterPush, registered(linux))
          .expect(Locator.text(`Mac: ${refusal}`))
          .toExist()
          .subscription(link(personal), welcomed(personal, 4))
          .resolve(RegisterPush, registered(personal))
          .expect(Locator.text(`Mac: ${refusal}`))
          .toBeAbsent()
          .subscription(tokens, AppMessage.RefusedPush({ message: off }))
          .expect(Locator.text(off))
          .toExist()
      }),
  )

  it.effect('brings the queue forward when a notification is tapped', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given({ ...paired(personal), screen: 'pairings' }).subscription(
        notificationTaps.key,
        AppMessage.TappedNotification({ pairingId: personal.id, sessionId: 'a', askId: '' }),
      )
      assert.strictEqual(Locator.textOf(s.all(role('header'))[0]!), 'Queue')
    }),
  )
})
