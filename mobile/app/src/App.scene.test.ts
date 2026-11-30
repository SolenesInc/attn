import { Keyboard } from '@effect/ui-native/kit'
import * as Component from '@effect/ui/Component'
import { Locator, Scene } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import type { PhoneAsk } from 'attn-phone-core/asks/ask'
import type { GardenSeed, SeedDetail } from 'attn-phone-core/garden/seed'
import type { Pairing } from 'attn-phone-core/pairing'
import type { QueueSession } from 'attn-phone-core/queue'
import { Effect } from 'effect'
import {
  AppMessage,
  AppNoDeps,
  GetAskSeedMentions,
  GetSeed,
  LoadImage,
  LoadPairings,
  PairWithCode,
  RegisterPush,
  SavePairings,
  RevokePairing,
  ScanCode,
  SendAnswer,
  SendKey,
  SendPrompt,
  StartCrewMember,
  imageKey,
  notificationTaps,
  pushTokens,
} from './App'
import { notificationsOff, pushHomeKey, type PushToken } from './push'
import {
  link,
  linux,
  minutesAgo,
  now,
  nth,
  paired,
  personal,
  press,
  role,
  session,
  sessions,
  testId,
  textbox,
  type,
  welcomed,
  work,
  type S,
} from './scenes'
import { TerminalIsland } from './terminal/Island'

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

const expectNoStartOffered = (s: S, name: string) =>
  assert.isFalse(
    s.all(role('button')).some((node) => Locator.textOf(node).includes(name)),
    `${name} is offered as something to tap`,
  )

const keel = Locator.text('Keel', { exact: true })

const composer = Locator.tag('input')

const propOf = (s: S, locator: Locator.Locator, name: string): unknown => s.get(locator).props?.[name]

const disabled = (s: S, locator: Locator.Locator) =>
  (propOf(s, locator, 'accessibilityState') as { disabled?: boolean } | undefined)?.disabled === true

const typeInto = (s: S, text: string) => s.fire(Locator.tag('input'), 'input', { value: text })

const openSession = (s: S, row: Locator.Locator, terminalId: string) =>
  press(s, row).expectMount(TerminalIsland({ pairingId: personal.id, terminalId, scrollToBottom: null }))

const dismissKeyboard = (s: S) => s.resolve(Keyboard.Dismiss.make(), undefined)

const backToQueue = (s: S) =>
  dismissKeyboard(press(s, role('button', '‹ Queue')).expectExact(Keyboard.Dismiss.make()))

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
    chief: false,
    stranded: false,
    re: null,
    reply: null,
    tooLarge: null,
    files: [],
    commands: [],
    runsAt: null,
  })
  const personalAsk = askWithShot('a-1', 'Check personal', 3)
  const workAsk = askWithShot('a-2', 'Check work', 2)
  const linuxAsk = askWithShot('a-3', 'Check box', 1)
  const shot = (pairing: Pairing, askId: string) =>
    LoadImage.make({ pairingId: pairing.id, askId, src: 'shot.png' })
  const loadShot = (s: S, pairing: Pairing, askId: string) =>
    s.resolve(
      shot(pairing, askId),
      AppMessage.SucceededLoadImage({
        key: imageKey(pairing.id, askId, 'shot.png'),
        url: 'data:image/png;base64,c2hvdA==',
      }),
    )
  const registerAt = (pairing: Pairing) =>
    RegisterPush.make({ cloud: pairing.cloud, homeId: pairing.homeId, pushToken })
  const mentioned = (s: S, pairing: Pairing, askId: string, version: number) =>
    s.resolve(
      GetAskSeedMentions.make({ pairingId: pairing.id, askId, version }),
      AppMessage.SucceededGetAskSeedMentions({ pairingId: pairing.id, askId, version, mentions: [] }),
    )
  const openSeed = (s: S, pairing: Pairing, seed: GardenSeed) =>
    press(s, role('button', seed.title)).resolve(
      GetSeed.make({ pairingId: pairing.id, seedId: seed.id }),
      AppMessage.SucceededGetSeed({ pairingId: pairing.id, seedId: seed.id, detail: detailOf(seed) }),
    )
  const startFor = (pairing: Pairing, crewMember: string) => {
    const key = `${pairing.id}/crew/${crewMember}`
    return { key, start: StartCrewMember.make({ key, pairingId: pairing.id, crewMember }) }
  }
  const noteOf = (s: S) => propOf(s, textbox('Note'), 'value')
  const cancelWaitShown = (s: S) =>
    s.all(Locator.text('End the wait without waking anyone?', { exact: true })).length

  it.effect(
    "drops the forgotten pairing's refusals, notes, drafts and waits, keeps the other pairings, and loads its images again",
    () =>
      Effect.gen(function* () {
        const s = yield* Scene.make(AppNoDeps, {})
        s.given({ ...paired(personal, work, linux), pushToken })
        for (const [pairing, message] of [
          [personal, 'mac refused'],
          [work, 'mac refused'],
          [linux, 'box refused'],
        ] as const)
          s.subscription(link(pairing), welcomed(pairing, 13)).resolve(
            registerAt(pairing),
            AppMessage.FailedPush({ homeKey: pushHomeKey(pairing), message }),
          )
        s.subscription(
          link(personal),
          AppMessage.ReceivedSessions({
            pairingId: personal.id,
            sessions: [{ ...session('s-1', 'Land the fix', 'waiting', minutesAgo(2)), terminalId: 't-1' }],
            crewBetweenSessions: [betweenSessions('keel', 'Keel')],
          }),
        )
          .subscription(
            link(work),
            AppMessage.ReceivedSessions({
              pairingId: work.id,
              sessions: [{ ...session('s-2', 'Write docs', 'waiting', minutesAgo(1)), terminalId: 't-2' }],
              crewBetweenSessions: [betweenSessions('alder', 'Alder')],
            }),
          )
          .subscription(link(linux), sessions(linux, []))
          .subscription(
            link(personal),
            AppMessage.ReceivedGarden({ pairingId: personal.id, seeds: [personalSeed] }),
          )
          .subscription(link(work), AppMessage.ReceivedGarden({ pairingId: work.id, seeds: [workSeed] }))
        loadShot(
          s.subscription(
            link(personal),
            AppMessage.ReceivedAsks({ pairingId: personal.id, asks: [personalAsk] }),
          ),
          personal,
          'a-1',
        )
        loadShot(
          s.subscription(link(work), AppMessage.ReceivedAsks({ pairingId: work.id, asks: [workAsk] })),
          work,
          'a-2',
        )
        loadShot(
          s.subscription(link(linux), AppMessage.ReceivedAsks({ pairingId: linux.id, asks: [linuxAsk] })),
          linux,
          'a-3',
        )

        const keelStart = startFor(personal, 'keel')
        press(s, keel).resolve(
          keelStart.start,
          AppMessage.FailedStartCrewMember({ key: keelStart.key, message: 'Keel gone' }),
        )
        const alderStart = startFor(work, 'alder')
        press(s, Locator.text('Alder', { exact: true })).resolve(
          alderStart.start,
          AppMessage.FailedStartCrewMember({ key: alderStart.key, message: 'Alder gone' }),
        )
        press(s, nth(role('button', 'Cancel'), 0))
        press(s, nth(role('button', 'Cancel'), 0))
        assert.strictEqual(cancelWaitShown(s), 2)

        openSession(s, Locator.text('Land the fix', { exact: true }), 't-1')
        typeInto(s, 'personal draft')
        backToQueue(s)
        press(s, Locator.text('Write docs', { exact: true })).expectMount(
          TerminalIsland({ pairingId: work.id, terminalId: 't-2', scrollToBottom: null }),
        )
        typeInto(s, 'work draft')
        backToQueue(s)

        press(s, nth(testId('ask-entry'), 0))
        mentioned(s, personal, 'a-1', 1)
        type(s, textbox('Note'), 'personal ask note')
        press(s, testId('ask-send')).resolve(
          SendAnswer,
          AppMessage.FailedSendAnswer({ pairingId: personal.id, askId: 'a-1', message: 'personal offline' }),
        )
        press(s, role('button', '‹ Queue'))
        press(s, nth(testId('ask-entry'), 1))
        mentioned(s, work, 'a-2', 2)
        type(s, textbox('Note'), 'work ask note')
        press(s, testId('ask-send')).resolve(
          SendAnswer,
          AppMessage.FailedSendAnswer({ pairingId: work.id, askId: 'a-2', message: 'work offline' }),
        )
        press(s, role('button', '‹ Queue'))

        press(s, role('tab', 'Garden'))
        openSeed(s, personal, personalSeed)
        type(s, textbox('Note'), 'personal seed note')
        press(s, role('button', '‹ Garden'))
        openSeed(s, work, workSeed)
        type(s, textbox('Note'), 'work seed note')

        press(s, role('tab', 'Pairings'))
        s.subscription(
          link(personal),
          AppMessage.ClosedByHome({
            pairingId: personal.id,
            reason: 'Mac ended this pairing',
            revoked: true,
          }),
        ).subscription(
          link(linux),
          AppMessage.ClosedByHome({ pairingId: linux.id, reason: 'Box ended this pairing', revoked: true }),
        )
        press(s, Locator.inside(nth(testId('pairing-row'), 0), role('button', 'Forget')))
          .expectExact(SavePairings.make({ pairings: [work, linux] }))
          .resolve(SavePairings, AppMessage.SucceededSavePairings())
        s.expect(Locator.text('Mac: mac refused')).toExist()
        s.expect(Locator.text('Box: box refused')).toExist()
        press(s, Locator.inside(nth(testId('pairing-row'), -1), role('button', 'Forget')))
          .expectExact(SavePairings.make({ pairings: [work] }))
          .resolve(SavePairings, AppMessage.SucceededSavePairings())
        s.expect(Locator.text('Mac: mac refused')).toExist()
        s.expect(Locator.text('Box: box refused')).toBeAbsent()

        press(s, role('tab', 'Queue'))
        s.expect(Locator.text('Alder gone')).toExist()
        assert.strictEqual(cancelWaitShown(s), 1)
        press(s, nth(testId('ask-entry'), 0))
        mentioned(s, work, 'a-2', 3)
        assert.strictEqual(noteOf(s), 'work ask note')
        s.expect(Locator.text('Not sent: work offline')).toExist()
        press(s, role('button', '‹ Queue'))
        press(s, Locator.text('Write docs', { exact: true })).expectMount(
          TerminalIsland({ pairingId: work.id, terminalId: 't-2', scrollToBottom: null }),
        )
        assert.strictEqual(propOf(s, composer, 'value'), 'work draft')
        backToQueue(s)
        press(s, role('tab', 'Garden'))
        openSeed(s, work, workSeed)
        assert.strictEqual(noteOf(s), 'work seed note')

        const again = { ...personal, pairedAt: personal.pairedAt + 60_000 }
        s.subscription(link(work), AppMessage.SucceededPair({ pairing: again })).resolve(
          SavePairings,
          AppMessage.SucceededSavePairings(),
        )
        s.subscription(link(again), welcomed(again, 13))
          .resolve(registerAt(again), AppMessage.RegisteredPush({ homeKey: pushHomeKey(again) }))
          .subscription(
            link(again),
            AppMessage.ReceivedSessions({
              pairingId: again.id,
              sessions: [{ ...session('s-1', 'Land the fix', 'waiting', minutesAgo(2)), terminalId: 't-1' }],
              crewBetweenSessions: [betweenSessions('keel', 'Keel')],
            }),
          )
          .subscription(
            link(again),
            AppMessage.ReceivedGarden({ pairingId: again.id, seeds: [personalSeed] }),
          )
        loadShot(
          s
            .subscription(link(again), AppMessage.ReceivedAsks({ pairingId: again.id, asks: [personalAsk] }))
            .expectExact(shot(again, 'a-1')),
          again,
          'a-1',
        )

        press(s, role('tab', 'Queue'))
        s.expect(Locator.text('Keel gone')).toBeAbsent()
        s.expect(Locator.text('Alder gone')).toExist()
        assert.strictEqual(cancelWaitShown(s), 1)
        s.expect(role('button', 'Wake now')).toExist()
        press(s, nth(testId('ask-entry'), 0))
        mentioned(s, again, 'a-1', 4)
        assert.strictEqual(noteOf(s), '')
        s.expect(Locator.text('Not sent: personal offline')).toBeAbsent()
        press(s, role('button', '‹ Queue'))
        press(s, role('tab', 'Garden'))
        openSeed(s, again, personalSeed)
        assert.strictEqual(noteOf(s), '')
        press(s, role('tab', 'Queue'))
        openSession(s, Locator.text('Land the fix', { exact: true }), 't-1')
        assert.strictEqual(propOf(s, composer, 'value'), '')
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

      openSession(s, keel, 't-keel')
      s.expect(composer).toExist()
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

  it.effect('names the member, not the session title, at the top of the session a crew row opens', () =>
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
      openSession(s, keel, 't-keel')
      s.expect(role('button', '‹ Queue')).toExist()
      s.expect(Locator.text('Keel', { exact: true })).toExist()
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
  it.effect(
    'shows the launch step in the session, then failed with its error, with keys and Send off until a terminal arrives',
    () =>
      Effect.gen(function* () {
        const send = role('button', 'Send')
        const s = yield* Scene.make(AppNoDeps, {})
        s.given(paired(personal))
          .subscription(link(personal), welcomed(personal, 11))
          .subscription(
            link(personal),
            sessions(personal, [
              {
                ...session('a', 'Land the fix', 'launching'),
                launch: { step: 'Create worktree brisk-heron from origin/main', error: null },
              },
            ]),
          )
        press(s, Locator.text('Land the fix', { exact: true }))
        s.expect(testId('terminal')).toBeAbsent()
        s.expect(Locator.text('launching · Mac · personal', { exact: true })).toExist()
        s.expect(Locator.text('Create worktree brisk-heron from origin/main', { exact: true })).toExist()
        assert.isTrue(disabled(s, role('button', '^C')))
        assert.isTrue(disabled(s, send))

        s.subscription(
          link(personal),
          sessions(personal, [
            {
              ...session('a', 'Land the fix', 'launching'),
              launch: { step: 'Start Claude Code', error: 'claude: command not found' },
            },
          ]),
        )
        s.expect(testId('terminal')).toBeAbsent()
        s.expect(Locator.text('failed · Mac · personal', { exact: true })).toExist()
        s.expect(Locator.text('launching · Mac · personal', { exact: true })).toBeAbsent()
        s.expect(
          Locator.text('Start Claude Code failed: claude: command not found', { exact: true }),
        ).toExist()
        assert.isTrue(disabled(s, role('button', '^C')))
        assert.isTrue(disabled(s, send))

        s.subscription(
          link(personal),
          sessions(personal, [{ ...session('a', 'Land the fix', 'working'), terminalId: 't-a' }]),
        ).expectMount(TerminalIsland({ pairingId: personal.id, terminalId: 't-a', scrollToBottom: null }))
        s.expect(Locator.text('working · Mac · personal', { exact: true })).toExist()
        assert.isFalse(disabled(s, role('button', '^C')))
        assert.isFalse(disabled(s, send))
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
  const appState = (s: S, state: string) =>
    s.subscription('@effect/ui-native/kit/AppState', AppMessage.ChangedAppState({ state }))
  const comesBack = (s: S) => appState(appState(s, 'background'), 'active')
  const withSessions = (s: S) =>
    s
      .given(paired(personal))
      .subscription(link(personal), welcomed(personal, 4))
      .subscription(
        link(personal),
        sessions(personal, [
          { ...session('a', 'Land the fix', 'waiting', minutesAgo(2)), terminalId: 't-a' },
          { ...session('b', 'Write docs', 'waiting', minutesAgo(1)), terminalId: 't-b' },
        ]),
      )
  const tap = (s: S, sessionId: string) =>
    s.subscription(
      notificationTaps.key,
      AppMessage.TappedNotification({ pairingId: personal.id, sessionId, askId: '' }),
    )
  const expectConnecting = (s: S) => {
    s.expect(Locator.text('Connecting to Mac…')).toExist()
    s.expect(Locator.text('This session is gone.')).toBeAbsent()
    s.expect(testId('home-offline')).toBeAbsent()
  }

  it.effect(
    'keeps the open terminal on its session while the app is away, and live again once the home is back',
    () =>
      Effect.gen(function* () {
        const s = yield* Scene.make(AppNoDeps, {})
        withSessions(s)
        openSession(s, Locator.text('Land the fix', { exact: true }), 't-a')
        appState(s, 'background')
        assert.notInclude([...s.subscriptions], link(personal))
        s.expectMount(TerminalIsland({ pairingId: personal.id, terminalId: 't-a', scrollToBottom: null }))
        appState(s, 'active')
        assert.include([...s.subscriptions], link(personal))
        s.subscription(link(personal), welcomed(personal, 4))
        s.expectMount(TerminalIsland({ pairingId: personal.id, terminalId: 't-a', scrollToBottom: null }))
        s.expect(testId('home-offline')).toBeAbsent()
        assert.isFalse(disabled(s, role('button', '^C')))
      }),
  )

  it.effect('shows the tapped session connecting, never offline or gone, while the app comes back', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      withSessions(s)
      comesBack(s)
      tap(s, 'c')
      expectConnecting(s)
      s.subscription(link(personal), welcomed(personal, 4))
      expectConnecting(s)
      s.subscription(
        link(personal),
        sessions(personal, [
          { ...session('c', 'Ship the release', 'waiting', minutesAgo(1)), terminalId: 't-c' },
        ]),
      ).expectMount(TerminalIsland({ pairingId: personal.id, terminalId: 't-c', scrollToBottom: null }))
      s.expect(Locator.text('Ship the release', { exact: true })).toExist()
    }),
  )

  it.effect('shows a cached session connecting, not offline, until its home is back', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      withSessions(s)
      comesBack(s)
      tap(s, 'a').expectMount(
        TerminalIsland({ pairingId: personal.id, terminalId: 't-a', scrollToBottom: null }),
      )
      s.expect(Locator.text('connecting… · Mac · personal', { exact: true })).toExist()
      s.expect(testId('home-offline')).toBeAbsent()
      s.subscription(link(personal), welcomed(personal, 4))
      s.expect(Locator.text('waiting · Mac · personal', { exact: true })).toExist()
      s.expect(testId('home-offline')).toBeAbsent()
    }),
  )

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

  it.effect('opens the session a notification names when it is tapped', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given({ ...paired(personal), screen: 'pairings' })
        .subscription(link(personal), welcomed(personal, 4))
        .subscription(
          link(personal),
          sessions(personal, [
            { ...session('a', 'Land the fix', 'waiting', minutesAgo(2)), terminalId: 't-a' },
          ]),
        )
        .subscription(
          notificationTaps.key,
          AppMessage.TappedNotification({ pairingId: personal.id, sessionId: 'a', askId: '' }),
        )
        .expectMount(TerminalIsland({ pairingId: personal.id, terminalId: 't-a', scrollToBottom: null }))
      s.expect(Locator.text('Land the fix', { exact: true })).toExist()
    }),
  )

  it.effect('shows the tapped session connecting when the tap launches the app', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.keepPending(LoadPairings).subscription(
        notificationTaps.key,
        AppMessage.TappedNotification({ pairingId: personal.id, sessionId: 'a', askId: '' }),
      )
      s.expect(Locator.text('Connecting…')).toExist()
      s.resolve(LoadPairings, AppMessage.SucceededLoadPairings({ pairings: [personal] }))
      s.expect(Locator.text('Connecting to Mac…')).toExist()
      s.subscription(link(personal), welcomed(personal, 4))
        .subscription(
          link(personal),
          sessions(personal, [
            { ...session('a', 'Land the fix', 'waiting', minutesAgo(2)), terminalId: 't-a' },
          ]),
        )
        .expectMount(TerminalIsland({ pairingId: personal.id, terminalId: 't-a', scrollToBottom: null }))
    }),
  )
})

describe('answering an agent from the phone', () => {
  const withSessions = (api: number) => (s: S) =>
    s
      .given(paired(personal))
      .subscription(link(personal), welcomed(personal, api))
      .subscription(
        link(personal),
        sessions(personal, [
          { ...session('a', 'Land the fix', 'waiting', minutesAgo(2)), terminalId: 't-a' },
          { ...session('b', 'Write docs', 'waiting', minutesAgo(1)), terminalId: 't-b' },
        ]),
      )
  const landTheFix = Locator.text('Land the fix', { exact: true })
  const writeDocs = Locator.text('Write docs', { exact: true })
  const send = role('button', 'Send')
  const prompt = (text: string) =>
    SendPrompt.make({ key: `${personal.id}/a`, pairingId: personal.id, sessionId: 'a', text })

  it.effect('keeps the words in the composer until the home delivers them', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      withSessions(4)(s)
      openSession(s, landTheFix, 't-a')
      typeInto(s, 'Yes, land it.')
      press(s, send).resolve(
        prompt('Yes, land it.'),
        AppMessage.FailedPrompt({
          key: `${personal.id}/a`,
          message: 'session input blocked by pending approval',
        }),
      )
      assert.strictEqual(propOf(s, Locator.tag('input'), 'value'), 'Yes, land it.')
      s.expect(Locator.text('session input blocked by pending approval')).toExist()
      press(s, send).resolve(
        prompt('Yes, land it.'),
        AppMessage.DeliveredPrompt({ key: `${personal.id}/a`, text: 'Yes, land it.' }),
      )
      assert.strictEqual(propOf(s, Locator.tag('input'), 'value'), '')
      s.expect(Locator.text('session input blocked by pending approval')).toBeAbsent()
    }),
  )

  it.effect('keeps each session’s draft while the person moves between sessions', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      withSessions(4)(s)
      openSession(s, landTheFix, 't-a')
      typeInto(s, 'Half a thought')
      backToQueue(s)
      openSession(s, writeDocs, 't-b')
      assert.strictEqual(propOf(s, Locator.tag('input'), 'value'), '')
      typeInto(s, 'Ship the docs.')
      backToQueue(s)
      openSession(s, landTheFix, 't-a')
      assert.strictEqual(propOf(s, Locator.tag('input'), 'value'), 'Half a thought')
    }),
  )

  it.effect('keeps words typed while an earlier prompt was being delivered', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      withSessions(4)(s)
      openSession(s, writeDocs, 't-b')
      typeInto(s, 'Ship the docs.')
      press(s, send).keepPending(SendPrompt)
      typeInto(s, 'And the changelog.')
      s.resolve(
        SendPrompt.make({
          key: `${personal.id}/b`,
          pairingId: personal.id,
          sessionId: 'b',
          text: 'Ship the docs.',
        }),
        AppMessage.DeliveredPrompt({ key: `${personal.id}/b`, text: 'Ship the docs.' }),
      )
      assert.strictEqual(propOf(s, Locator.tag('input'), 'value'), 'And the changelog.')
      assert.isFalse(disabled(s, send))
    }),
  )

  it.effect('sends a key to the terminal, and turns the keys off where no terminal shows', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.given(paired(personal))
        .subscription(link(personal), welcomed(personal, 4))
        .subscription(
          link(personal),
          sessions(personal, [
            { ...session('a', 'Land the fix', 'waiting', minutesAgo(2)), terminalId: 't-a' },
            session('c', 'No terminal yet', 'working', minutesAgo(1)),
          ]),
        )
      openSession(s, landTheFix, 't-a')
      press(s, role('button', '^C')).resolve(SendKey.make({ key: 'CtrlC' }), Component.noop)
      s.expect(testId('terminal-status')).toBeAbsent()
      backToQueue(s)
      press(s, Locator.text('No terminal yet', { exact: true }))
      s.expect(Locator.text('This session has no terminal.')).toExist()
      assert.isTrue(disabled(s, role('button', '^C')))
    }),
  )

  it.effect('goes back to the queue on Android Back from a session', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      withSessions(4)(s)
      openSession(s, landTheFix, 't-a')
      dismissKeyboard(
        s
          .subscription('@effect/ui-native/kit/BackHandler', AppMessage.PressedBack())
          .expectExact(Keyboard.Dismiss.make()),
      )
      assert.strictEqual(Locator.textOf(s.all(role('header'))[0]!), 'Queue')
    }),
  )

  it.effect('shows what the terminal says, and what it could not send', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      withSessions(4)(s)
      openSession(s, landTheFix, 't-a')
      s.mounted(TerminalIsland, { _tag: 'Status', text: 'opening…' })
      s.expect(testId('terminal-status')).toHaveText('opening…')
      s.mounted(TerminalIsland, { _tag: 'NotSent' })
      s.expect(testId('terminal-status')).toHaveText('Not sent: Mac is not connected.')
      s.mounted(TerminalIsland, { _tag: 'Status', text: '' })
      s.expect(testId('terminal-status')).toBeAbsent()
    }),
  )

  it.effect('says the home is not connected and turns the keys and Send off until it is back', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      withSessions(4)(s)
      openSession(s, landTheFix, 't-a')
      typeInto(s, 'Yes')
      s.subscription(
        link(personal),
        AppMessage.LostHome({ pairingId: personal.id, reason: 'Mac: no answer for 10 s; reconnecting' }),
      )
      s.expect(testId('home-offline')).toHaveText(
        'Mac: no answer for 10 s; reconnecting. Keys and Send work again when it is back.',
      )
      assert.isTrue(disabled(s, role('button', '^C')))
      assert.isTrue(disabled(s, send))
      s.subscription(link(personal), welcomed(personal, 4))
      s.expect(testId('home-offline')).toBeAbsent()
      assert.isFalse(disabled(s, role('button', '^C')))
      s.expectMount(TerminalIsland({ pairingId: personal.id, terminalId: 't-a', scrollToBottom: null }))
    }),
  )

  it.effect('offers Hide to close the keyboard only while the keyboard is open', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      withSessions(4)(s)
      openSession(s, landTheFix, 't-a')
      s.expect(role('button', 'Hide')).toBeAbsent()
      s.subscription('@effect/ui-native/kit/Keyboard', AppMessage.ChangedKeyboard({ height: 336 }))
      dismissKeyboard(press(s, role('button', 'Hide')).expectExact(Keyboard.Dismiss.make()))
      s.subscription('@effect/ui-native/kit/Keyboard', AppMessage.ChangedKeyboard({ height: 0 }))
      s.expect(role('button', 'Hide')).toBeAbsent()
    }),
  )

  it.effect('closes the keyboard when the person taps the terminal, and only then', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      withSessions(4)(s)
      openSession(s, landTheFix, 't-a')
      s.mounted(TerminalIsland, { _tag: 'Tapped' }).expectNone()
      s.subscription('@effect/ui-native/kit/Keyboard', AppMessage.ChangedKeyboard({ height: 336 }))
      dismissKeyboard(s.mounted(TerminalIsland, { _tag: 'Tapped' }).expectExact(Keyboard.Dismiss.make()))
    }),
  )

  it.effect('says why when the home is too old to open terminals', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      withSessions(3)(s)
      press(s, landTheFix)
      s.expect(testId('terminal')).toBeAbsent()
      s.expect(
        Locator.text('attn on Mac is too old to open terminals from a phone. Update it to the latest attn.'),
      ).toExist()
      assert.isTrue(disabled(s, role('button', '^C')))
    }),
  )
})
