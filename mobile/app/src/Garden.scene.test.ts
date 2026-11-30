import { Locator, Scene } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import type { GardenSeed, SeedDetail } from 'attn-phone-core/garden/seed'
import { endedWaitShownMs, type SeedWait } from 'attn-phone-core/garden/wait'
import type { Pairing } from 'attn-phone-core/pairing'
import type { QueueSession } from 'attn-phone-core/queue'
import { Effect } from 'effect'
import {
  AddNote,
  AppMessage,
  AppNoDeps,
  EndWait,
  GetSeed,
  LoadPairings,
  MoveSeed,
  type AppModel,
} from './App'
import {
  link,
  minutesAgo,
  now,
  nth,
  online,
  paired,
  personal,
  press,
  role,
  session,
  testId,
  textbox,
  texts,
  type,
  type S,
} from './scenes'

const seed = (id: string, title: string, fields: Partial<GardenSeed> = {}): GardenSeed => ({
  id,
  slug: title.toLowerCase().replaceAll(' ', '-'),
  title,
  status: 'planted',
  tender: null,
  claimed: false,
  ready: true,
  plotId: null,
  waitsFor: [],
  progress: null,
  checks: null,
  stateChangedAt: now - 60_000,
  reason: null,
  wait: null,
  ...fields,
})

const plot = seed('s-plot', 'Ship the phone', {
  ready: false,
  status: 'growing',
  progress: { total: 3, done: 1, withered: 0, growing: 1, parked: 0, ready: 0, blocked: 1 },
  checks: { confirmed: 1, total: 2 },
})
const reading = seed('s-read', 'Read seeds', {
  status: 'growing',
  ready: false,
  claimed: true,
  tender: 'phone-builder',
  plotId: 's-plot',
  checks: { confirmed: 0, total: 1 },
})
const moving = seed('s-move', 'Move seeds', { ready: false, plotId: 's-plot', waitsFor: ['s-read'] })
const loose = seed('s-loose', 'Tidy the docs')
const shelved = seed('s-shelf', 'Try a widget', { status: 'parked', ready: false })
const finished = seed('s-done', 'Spike', { status: 'harvested', ready: false, reason: 'Proved it' })

const plotDetail: SeedDetail = {
  seed: plot,
  body: '# Plan\n\nThe phone reads the **Garden**.',
  bodyTooLarge: null,
  checks: [{ id: 'C1', text: 'Wire tests pass', state: 'confirmed', from: null }],
  children: [moving, reading, seed('s-done', 'Spike', { status: 'harvested', reason: 'Proved it' })],
  log: [
    {
      id: 'n1',
      kind: 'handoff',
      body: 'Start with reading.',
      author: 'orchestrator',
      createdAt: now - 120_000,
    },
  ],
  logTotal: 1,
}

const readingDetail: SeedDetail = {
  seed: reading,
  body: 'List and read.',
  bodyTooLarge: null,
  checks: [{ id: 'C2', text: 'Reads a plot', state: 'open', from: 's-plot' }],
  children: [],
  log: [],
  logTotal: 0,
}

const withApi = (model: AppModel, api: number): AppModel => ({
  ...model,
  homes: model.homes.map((home) => ({ ...home, api })),
})

const receiveGarden = (s: S, pairing: Pairing, seeds: ReadonlyArray<GardenSeed>) =>
  s.subscription(link(pairing), AppMessage.ReceivedGarden({ pairingId: pairing.id, seeds }))

const gardenOfPersonal = (s: S) =>
  receiveGarden(s, personal, [finished, shelved, loose, moving, reading, plot])

const getSeed = (seedId: string) => GetSeed.make({ pairingId: personal.id, seedId })

const loadSeed = (s: S, detail: SeedDetail) =>
  s.resolve(
    getSeed(detail.seed.id),
    AppMessage.SucceededGetSeed({ pairingId: personal.id, seedId: detail.seed.id, detail }),
  )

const seedRows = (s: S) => texts(s, testId('seed-entry'))

const openGarden = (s: S) => press(s, role('tab', 'Garden'))

const scene = (model: AppModel) =>
  Effect.gen(function* () {
    const s = yield* Scene.make(AppNoDeps, {})
    return s.given(model)
  })

const appState = (s: S, state: string) => {
  const key = s.subscriptions.find((name) => name.includes('AppState'))
  assert.isDefined(key, `subscriptions: ${s.subscriptions.join(', ')}`)
  return s.subscription(key!, AppMessage.ChangedAppState({ state }))
}

describe('the Garden on the phone', () => {
  it.effect('lists plots with their progress, then what grows, is ready, waits and is parked', () =>
    Effect.gen(function* () {
      const s = yield* scene(withApi(online(personal), 6))
      openGarden(s)
      gardenOfPersonal(s)
      for (const heading of [
        'Plots · 1',
        'Growing · 1',
        'Ready · 1',
        'Blocked · 1',
        'Parked · 1',
        'Closed today · 1',
      ])
        s.expect(role('header', heading.toUpperCase())).toExist()
      const rows = seedRows(s)
      assert.include(rows[0], 'Ship the phone')
      assert.include(rows[0], '1/3 done · 1 growing · 1 blocked')
      assert.include(rows[0], '✓1/2')
      assert.include(rows[1], 'Read seeds')
      assert.include(rows[1], 'phone-builder · Ship the phone')
      assert.include(rows[2], 'Tidy the docs')
      assert.include(rows[3], 'Move seeds')
      assert.include(rows[3], 'waits for 1')
      assert.include(rows[4], 'Try a widget')
      assert.include(rows[5], 'Spike')
      assert.include(rows[5], 'Proved it')
    }),
  )

  it.effect('opens a garden of hundreds of seeds with a screenful of rows', () =>
    Effect.gen(function* () {
      const s = yield* scene(withApi(online(personal), 6))
      const ready = Array.from({ length: 600 }, (_, i) => seed(`s-ready-${i}`, `Ready ${i}`))
      openGarden(s)
      receiveGarden(s, personal, ready)
      const shown = seedRows(s).length
      assert.isAbove(shown, 0)
      assert.isAtMost(shown, 40)
      s.expect(role('header', 'READY · 600')).toExist()
      s.expect(Locator.text('Ready 0')).toExist()
    }),
  )

  it.effect('reads a plot, opens its child, adds a note, and parks the child with a reason', () =>
    Effect.gen(function* () {
      const s = yield* scene(withApi(online(personal), 6))
      const key = 'mac/p-personal/s-read'
      openGarden(s)
      gardenOfPersonal(s)
      press(s, nth(testId('seed-entry'), 0))
      loadSeed(s, plotDetail)
      s.expect(role('header', 'Plan')).toExist()
      s.expect(role('button', '‹ Garden')).toExist()
      s.expect(role('header', 'SEEDS · 3')).toExist()
      s.expect(Locator.text('Proved it')).toExist()
      s.expect(Locator.text('Start with reading.')).toExist()
      press(s, role('button', 'Read seeds'))
      loadSeed(s, readingDetail)
      s.expect(role('button', '‹ Ship the phone')).toExist()
      s.expect(Locator.text('growing · tended by phone-builder · Mac · personal', { exact: true })).toExist()

      type(s, textbox('Note'), 'Checked from the phone.')
      press(s, testId('note-send')).resolve(
        AddNote.make({ key, pairingId: personal.id, seedId: 's-read', body: 'Checked from the phone.' }),
        AppMessage.SucceededAddNote({ key, text: 'Checked from the phone.' }),
      )
      loadSeed(s, {
        ...readingDetail,
        log: [
          { id: 'n2', kind: 'note', body: 'Checked from the phone.', author: 'the user', createdAt: now },
        ],
        logTotal: 1,
      })
      assert.strictEqual(s.all(textbox('Note'))[0]?.props?.['value'], '')
      s.expect(testId('log-entry')).toHaveCount(1)

      press(s, role('button', 'Park'))
      s.expect(Locator.text('phone-builder tends this seed; park moves it anyway.')).toExist()
      assert.deepStrictEqual(s.all(testId('move-confirm'))[0]?.props?.['accessibilityState'], {
        disabled: true,
      })
      type(s, textbox('What are you leaving it at?'), 'Waiting on the build.')
      press(s, testId('move-confirm')).resolve(
        MoveSeed.make({
          key,
          pairingId: personal.id,
          seedId: 's-read',
          verb: 'park',
          text: 'Waiting on the build.',
        }),
        AppMessage.SucceededMoveSeed({ key }),
      )
      loadSeed(s, { ...readingDetail, seed: { ...reading, status: 'parked', claimed: false, tender: null } })
      s.expect(Locator.text('parked · Mac · personal', { exact: true })).toExist()
      s.expect(role('button', 'Replant')).toExist()

      press(s, role('button', '‹ Ship the phone'))
      loadSeed(s, plotDetail)
      press(s, role('button', '‹ Garden'))
      s.expect(role('header', 'PLOTS · 1')).toExist()
    }),
  )

  it.effect('keeps a move’s reason and shows why the home refused it', () =>
    Effect.gen(function* () {
      const s = yield* scene(withApi(online(personal), 6))
      const key = 'mac/p-personal/s-loose'
      openGarden(s)
      gardenOfPersonal(s)
      press(s, role('button', 'Tidy the docs'))
      loadSeed(s, { ...readingDetail, seed: loose })
      press(s, role('button', 'Harvest'))
      type(s, textbox('What got done?'), 'Docs are tidy.')
      press(s, testId('move-confirm')).resolve(
        MoveSeed.make({
          key,
          pairingId: personal.id,
          seedId: 's-loose',
          verb: 'harvest',
          text: 'Docs are tidy.',
        }),
        AppMessage.FailedMoveSeed({ key, message: 's-loose is part of an open plot' }),
      )
      s.expect(Locator.text('Not moved: s-loose is part of an open plot')).toExist()
      assert.strictEqual(s.all(textbox('What got done?'))[0]?.props?.['value'], 'Docs are tidy.')
    }),
  )

  it.effect('rereads the open seed when the home says it changed', () =>
    Effect.gen(function* () {
      const s = yield* scene(withApi(online(personal), 6))
      openGarden(s)
      receiveGarden(s, personal, [reading])
      press(s, role('button', 'Read seeds'))
      loadSeed(s, readingDetail)
      receiveGarden(s, personal, [reading]).expectNone()
      receiveGarden(s, personal, [{ ...reading, status: 'parked' }]).expectExact(getSeed('s-read'))
      loadSeed(s, readingDetail)
      receiveGarden(s, personal, []).expectExact(getSeed('s-read'))
      loadSeed(s, readingDetail)
    }),
  )

  it.effect('does not call a Garden it has not received empty', () =>
    Effect.gen(function* () {
      const s = yield* Scene.make(AppNoDeps, {})
      s.resolve(LoadPairings, AppMessage.SucceededLoadPairings({ pairings: [personal] }))
      openGarden(s)
      s.expect(Locator.text('Connecting to Mac · personal…')).toExist()
      s.expect(Locator.text('Nothing is planted.')).toBeAbsent()
      s.subscription(link(personal), AppMessage.WentOffline({ pairingId: personal.id }))
      s.expect(Locator.text('Mac · personal is offline.')).toExist()
      s.expect(Locator.text('Nothing is planted.')).toBeAbsent()
      s.subscription(
        link(personal),
        AppMessage.WelcomedByHome({
          pairingId: personal.id,
          api: 6,
          homeName: 'Mac',
          profileName: 'personal',
        }),
      )
      s.expect(Locator.text('Loading the Garden from Mac · personal…')).toExist()
      receiveGarden(s, personal, [])
      s.expect(Locator.text('Loading the Garden from Mac · personal…')).toBeAbsent()
      s.expect(Locator.text('Nothing is planted.')).toExist()
    }),
  )

  it.effect('marks the seeds of a home that went away until it sends its Garden again', () =>
    Effect.gen(function* () {
      const box: Pairing = {
        ...personal,
        id: 'box/p-work',
        homeId: 'box',
        homeName: 'Box',
        profileId: 'p-work',
        profileName: 'work',
      }
      const s = yield* scene(withApi(online(personal, box), 6))
      const away = 'Mac · personal is offline. Its seeds are as of the last connection.'
      openGarden(s)
      gardenOfPersonal(s)
      receiveGarden(s, box, [seed('s-box', 'Review box')])
      s.subscription(link(personal), AppMessage.WentOffline({ pairingId: personal.id }))
      s.expect(Locator.text(away)).toExist()
      const rows = seedRows(s)
      assert.include(
        rows.find((row) => row.includes('Read seeds')),
        'Mac · personal · offline',
      )
      assert.include(
        rows.find((row) => row.includes('Review box')),
        'Box · work',
      )
      assert.notInclude(
        rows.find((row) => row.includes('Review box')),
        'offline',
      )
      s.subscription(
        link(personal),
        AppMessage.WelcomedByHome({
          pairingId: personal.id,
          api: 6,
          homeName: 'Mac',
          profileName: 'personal',
        }),
      )
      receiveGarden(s, personal, [{ ...reading, status: 'parked' }])
      s.expect(Locator.text(away)).toBeAbsent()
      const back = seedRows(s)
      assert.strictEqual(back.length, 2)
      assert.notInclude(back.join('\n'), 'offline')
      assert.include(
        back.find((row) => row.includes('Read seeds')),
        'parked',
      )
    }),
  )

  it.effect('shows an agent’s new handoff and edited plan on an open seed, live and after a reconnect', () =>
    Effect.gen(function* () {
      const handoff = {
        id: 'n3',
        kind: 'handoff',
        body: 'Handing off: read the new plan.',
        author: 'phone-builder',
        createdAt: now,
      }
      const s = yield* scene(withApi(online(personal), 6))
      openGarden(s)
      gardenOfPersonal(s)
      press(s, role('button', 'Read seeds'))
      loadSeed(s, readingDetail)
      s.expect(Locator.text('List and read.')).toExist()
      s.subscription(link(personal), AppMessage.ChangedSeed({ pairingId: personal.id, seedId: 's-read' }))
      loadSeed(s, { ...readingDetail, log: [handoff], logTotal: 1 })
      s.expect(Locator.text('Handing off: read the new plan.')).toExist()
      appState(s, 'background')
      appState(s, 'active')
      s.subscription(
        link(personal),
        AppMessage.WelcomedByHome({
          pairingId: personal.id,
          api: 7,
          homeName: 'Mac',
          profileName: 'personal',
        }),
      )
      loadSeed(s, { ...readingDetail, body: 'Read seeds, then plots.', log: [handoff], logTotal: 1 })
      s.expect(Locator.text('Read seeds, then plots.')).toExist()
      s.expect(Locator.text('List and read.')).toBeAbsent()
    }),
  )

  it.effect('leaves a seed the phone does not show alone when it changes', () =>
    Effect.gen(function* () {
      const s = yield* scene(withApi(online(personal), 6))
      openGarden(s)
      receiveGarden(s, personal, [reading, loose])
      press(s, role('button', 'Read seeds'))
      loadSeed(s, readingDetail)
      s.subscription(
        link(personal),
        AppMessage.ChangedSeed({ pairingId: personal.id, seedId: 's-loose' }),
      ).expectNone()
      openGarden(s)
      s.subscription(
        link(personal),
        AppMessage.ChangedSeed({ pairingId: personal.id, seedId: 's-read' }),
      ).expectNone()
    }),
  )

  it.effect('says which home is too old to show the Garden', () =>
    Effect.gen(function* () {
      const s = yield* scene(withApi(online(personal), 5))
      openGarden(s)
      s.expect(
        Locator.text('attn on Mac · personal is too old to show the Garden. Update it to the latest attn.'),
      ).toExist()
    }),
  )
})

const member = (
  sessionId: string,
  crewMember: string,
  name: string,
  state: QueueSession['state'],
): QueueSession => ({
  ...session(sessionId, `${name} day`, state),
  crewMember,
  crewMemberName: name,
})

const queueHeadings = (s: S) => texts(s, role('header')).filter((heading) => heading !== 'Queue')

describe('the queue shows asks and waits beside the agents', () => {
  it.effect('keeps the Crew above Asks', () =>
    Effect.gen(function* () {
      const s = yield* scene(paired(personal))
      s.subscription(
        link(personal),
        AppMessage.ReceivedSessions({
          pairingId: personal.id,
          sessions: [member('s-keel', 'keel', 'Keel', 'idle')],
        }),
      )
      s.subscription(
        link(personal),
        AppMessage.ReceivedAsks({
          pairingId: personal.id,
          asks: [
            {
              id: 'a-store',
              sessionId: 's-keel',
              subject: 'Cache store',
              parts: [],
              createdAt: minutesAgo(2),
              seedSlug: null,
              seedTitle: null,
              crewMember: 'keel',
              chief: false,
              stranded: false,
              re: null,
              reply: null,
              tooLarge: null,
              files: [],
              commands: [],
              runsAt: null,
            },
          ],
        }),
      )
      assert.deepStrictEqual(queueHeadings(s), ['CREW · 1', 'ASKS · 1'])
    }),
  )
})

describe('agents waiting on their seeds', () => {
  const openWait = (fields: Partial<SeedWait> = {}): SeedWait => ({
    note: 'When #958 is green, land it.',
    deadline: now + 3 * 60 * 60_000,
    conditions: [],
    wakes: 'open_session',
    tenderSession: null,
    resumeBlocked: null,
    atRisk: null,
    ended: null,
    ...fields,
  })
  const waiting = (id: string, title: string, tender: string, wait: SeedWait): GardenSeed => ({
    ...seed(id, title, {
      status: 'growing',
      tender,
      claimed: true,
      ready: false,
      stateChangedAt: minutesAgo(30),
    }),
    wait,
  })
  const expectWaits = (s: S, expected: ReadonlyArray<ReadonlyArray<string>>) => {
    const shown = texts(s, testId('wait-entry'))
    assert.strictEqual(shown.length, expected.length, `waits shown: ${JSON.stringify(shown)}`)
    expected.forEach((parts, index) => {
      for (const part of parts) assert.include(shown[index], part)
    })
  }
  const start = () => scene(withApi(online(personal), 12))
  const land = waiting('s-land', 'Land the release', 'Release builder', openWait())
  const landKey = `${personal.id}/wait/s-land`
  const wake = EndWait.make({ key: landKey, pairingId: personal.id, seedId: 's-land', action: 'wake_now' })
  const cancel = EndWait.make({ key: landKey, pairingId: personal.id, seedId: 's-land', action: 'cancel' })

  it.effect(
    'lists who waits, for what, until when and who wakes, soonest first, with the waits that ended today below',
    () =>
      Effect.gen(function* () {
        const s = yield* start()
        receiveGarden(s, personal, [
          waiting(
            's-docs',
            'Publish the docs',
            'Docs writer',
            openWait({
              note: 'Publish once the review lands.',
              conditions: [{ kind: 'pull_request', target: 'github.com:o/r#958' }],
              wakes: 'closed_session',
              tenderSession: 'Docs writer session',
            }),
          ),
          waiting(
            's-flake',
            'Bisect the flake',
            'Bisector',
            openWait({
              note: 'Rerun the bisect.',
              deadline: now + 20 * 60_000,
              conditions: [{ kind: 'seed_closes', target: 's-3jq0n8' }],
              atRisk: 'the worktree /src/flake is gone',
            }),
          ),
          waiting(
            's-old',
            'Review the plan',
            'Planner',
            openWait({
              ended: {
                at: minutesAgo(90),
                cause: 'condition',
                detail: 's-3jq0n8 harvested',
                woke: 'Planner',
              },
            }),
          ),
        ])
        assert.deepStrictEqual(queueHeadings(s), ['WAITING · 2', 'ENDED TODAY · 1'])
        expectWaits(s, [
          [
            'Bisect the flake',
            'Bisector',
            'Rerun the bisect.',
            'or when s-3jq0n8 closes',
            'Wakes its open session',
            'Wake at risk: the worktree /src/flake is gone',
            'at risk',
            'in 20m',
          ],
          [
            'Publish the docs',
            'Docs writer',
            'Publish once the review lands.',
            'or on news from o/r#958',
            'Resumes Docs writer session',
            'waiting',
            'in 3h',
          ],
          [
            'Review the plan',
            'Planner',
            'Condition met: s-3jq0n8 harvested',
            'Woke Planner',
            'ended',
            '1h ago',
          ],
        ])
      }),
  )

  it.effect('wakes the tender through the home, and shows the wait ended once the home says so', () =>
    Effect.gen(function* () {
      const s = yield* start()
      receiveGarden(s, personal, [land])
      press(s, role('button', 'Wake now')).expectExact(wake)
      expectWaits(s, [['Land the release', 'Waking…']])
      s.resolve(wake, AppMessage.SucceededEndWait({ key: landKey }))
      receiveGarden(s, personal, [
        {
          ...land,
          wait: openWait({ ended: { at: now, cause: 'wake_now', detail: null, woke: 'Release builder' } }),
        },
      ])
      assert.deepStrictEqual(queueHeadings(s), ['ENDED TODAY · 1'])
      expectWaits(s, [['Land the release', 'Woken now', 'Woke Release builder', 'just now']])
    }),
  )

  it.effect('asks before canceling, keeps the wait on Keep waiting, and cancels on Cancel wait', () =>
    Effect.gen(function* () {
      const s = yield* start()
      receiveGarden(s, personal, [land])
      press(s, role('button', 'Cancel')).expectNone()
      expectWaits(s, [['End the wait without waking anyone?']])
      press(s, role('button', 'Keep waiting'))
      s.expect(role('button', 'Wake now')).toExist()
      press(s, role('button', 'Cancel'))
      press(s, role('button', 'Cancel wait')).expectExact(cancel)
      expectWaits(s, [['Canceling…']])
      s.resolve(cancel, AppMessage.SucceededEndWait({ key: landKey }))
      receiveGarden(s, personal, [
        {
          ...land,
          wait: openWait({
            ended: { at: now, cause: 'canceled', detail: 'cleared by the user', woke: null },
          }),
        },
      ])
      expectWaits(s, [['Land the release', 'Canceled: cleared by the user', 'Woke nobody']])
    }),
  )

  it.effect("shows the home's reason when it refuses, and offers Wake now again", () =>
    Effect.gen(function* () {
      const reason = 's-land no longer waits'
      const s = yield* start()
      receiveGarden(s, personal, [land])
      press(s, role('button', 'Wake now')).resolve(
        wake,
        AppMessage.FailedEndWait({ key: landKey, message: reason }),
      )
      expectWaits(s, [['Land the release', reason]])
      press(s, role('button', 'Wake now'))
        .expectExact(wake)
        .resolve(wake, AppMessage.SucceededEndWait({ key: landKey }))
    }),
  )

  it.effect('names each wait as the desktop does, and offers only Cancel when the resume is blocked', () =>
    Effect.gen(function* () {
      const s = yield* start()
      receiveGarden(s, personal, [
        waiting(
          's-docs',
          'Publish the docs',
          'ag-3xk9pq',
          openWait({
            wakes: 'closed_session',
            tenderSession: 'Docs writer',
            resumeBlocked: 'its harness is gone',
          }),
        ),
        waiting(
          's-moved',
          'Move the seed',
          'New tender',
          openWait({ ended: { at: minutesAgo(5), cause: 'new_tender', detail: null, woke: null } }),
        ),
        waiting(
          's-woke',
          'Review the plan',
          'ag-7mm2kd',
          openWait({ ended: { at: minutesAgo(9), cause: 'deadline', detail: null, woke: 'Planner' } }),
        ),
      ])
      expectWaits(s, [
        ['Publish the docsDocs writer · ', 'Resume blocked: its harness is gone'],
        ['Move the seeds-moved · ', 'Woke nobody'],
        ['Review the planPlanner · ', 'Woke Planner'],
      ])
      assert.notMatch(texts(s, testId('wait-entry')).join('\n'), /ag-|New tender/)
      s.expect(role('button', 'Wake now')).toBeAbsent()
      s.expect(role('button', 'Cancel')).toExist()
    }),
  )

  it.effect('drops ended waits once 24 hours have passed, and forgets a request when its wait ends', () =>
    Effect.gen(function* () {
      const s = yield* start()
      const recentEnd = waiting(
        's-recent',
        'Recent review',
        'Reviewer',
        openWait({
          ended: { at: now - endedWaitShownMs + 60_000, cause: 'deadline', detail: null, woke: 'Reviewer' },
        }),
      )
      const expiredEnd = waiting(
        's-expired',
        'Yesterday review',
        'Reviewer',
        openWait({
          ended: { at: now - endedWaitShownMs, cause: 'deadline', detail: null, woke: 'Reviewer' },
        }),
      )
      receiveGarden(s, personal, [land, recentEnd, expiredEnd])
      assert.deepStrictEqual(queueHeadings(s), ['WAITING · 1', 'ENDED TODAY · 1'])
      expectWaits(s, [
        ['Land the release', 'waiting'],
        ['Recent review', 'ended'],
      ])
      press(s, role('button', 'Cancel'))
      expectWaits(s, [
        ['Land the release', 'End the wait without waking anyone?'],
        ['Recent review', 'ended'],
      ])
      receiveGarden(s, personal, [
        { ...land, wait: openWait({ ended: { at: now, cause: 'canceled', detail: null, woke: null } }) },
        recentEnd,
        expiredEnd,
      ])
      receiveGarden(s, personal, [land, recentEnd])
      expectWaits(s, [
        ['Land the release', 'Wake now', 'Cancel'],
        ['Recent review', 'ended'],
      ])
      s.subscription('clock', AppMessage.Ticked({ now: now + 60_000 }))
      assert.deepStrictEqual(queueHeadings(s), ['WAITING · 1'])
      expectWaits(s, [['Land the release', 'waiting']])
    }),
  )

  it.effect('offers neither Wake now nor Cancel while the home is offline', () =>
    Effect.gen(function* () {
      const s = yield* start()
      receiveGarden(s, personal, [land])
      s.subscription(link(personal), AppMessage.WentOffline({ pairingId: personal.id }))
      expectWaits(s, [['Land the release', 'offline']])
      s.expect(role('button', 'Wake now')).toBeAbsent()
      s.expect(role('button', 'Cancel')).toBeAbsent()
    }),
  )
})
