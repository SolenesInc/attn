import { Scene } from 'foldkit'
import { describe, expect, it } from 'vitest'
import {
  KeepFocus,
  Message,
  RevokePairing,
  RegisterPush,
  pushHomeKey,
  SavePairings,
  HideKeyboard,
  SendPrompt,
  TerminalMount,
  StartCrewMember,
  EndWait,
  subscriptions,
  update,
  view,
  type Model,
} from './main'
import type { Pairing } from 'attn-phone-core/pairing'
import { notificationsOff } from './push'
import type { QueueSession } from 'attn-phone-core/queue'
import type { GardenSeed } from 'attn-phone-core/garden/seed'
import type { SeedWait } from 'attn-phone-core/garden/wait'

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

const paired = (...pairings: ReadonlyArray<Pairing>): Model => ({
  screen: 'queue',
  seedTrail: [],
  seedPage: { status: 'loading' },
  seedNotes: {},
  seedMove: null,
  openAsk: null,
  drafts: {},
  answering: {},
  crewStarts: {},
  waitRequests: {},
  images: {},
  diagrams: {},
  zoom: null,
  copied: null,
  forgets: {},
  openSession: null,
  composers: {},
  terminalStatus: '',
  fullHeight: 800,
  keyboardHeight: 0,
  loaded: true,
  foreground: true,
  homes: pairings.map((pairing) => ({
    pairing,
    api: 4,
    link: 1,
    status: 'connecting',
    reason: '',
    sessions: [],
    crewBetweenSessions: [],
    listed: false,
    asks: [],
    garden: [],
  })),
  pairingFlow: 'idle',
  pairingMessage: '',
  typedCode: '',
  pushToken: null,
  pushNote: '',
  pushRefusals: {},
  now,
})

const expectEntries = (expected: ReadonlyArray<ReadonlyArray<string>>) =>
  Scene.tap<Model, Message>((simulation) => {
    const shown = Scene.getAllByTestId('queue-entry')(simulation.html).map(Scene.textContent)
    expect(shown).toHaveLength(expected.length)
    expected.forEach((parts, index) => {
      for (const part of parts) expect(shown[index]).toContain(part)
    })
  })

describe('the queue merges every pairing into one list', () => {
  it('puts waiting agents first, longest waiting first, across homes and profiles', () => {
    Scene.scene(
      { update, view },
      Scene.given(paired(personal, work, linux)),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: personal.id,
          sessions: [
            session('a', 'Refactor parser', 'working'),
            session('b', 'Land the fix', 'waiting', minutesAgo(3)),
            session('c', 'Old idea', 'idle'),
          ],
        }),
      ),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: work.id,
          sessions: [
            session('a', 'Approve deploy', 'needs_approval', minutesAgo(12)),
            session('d', 'Write docs', 'working'),
          ],
        }),
      ),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: linux.id,
          sessions: [session('e', 'Bisect flake', 'waiting', minutesAgo(7))],
        }),
      ),
      expectEntries([
        ['Approve deploy', 'Mac · work', 'needs approval', '12m'],
        ['Bisect flake', 'Box · default', 'waiting', '7m'],
        ['Land the fix', 'Mac · personal', 'waiting', '3m'],
        ['Refactor parser', 'Mac · personal', 'working'],
        ['Write docs', 'Mac · work', 'working'],
        ['Old idea', 'Mac · personal', 'idle'],
      ]),
    )
  })

  it('follows a session that changes state on its home', () => {
    Scene.scene(
      { update, view },
      Scene.given(paired(personal, work)),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: personal.id,
          sessions: [session('a', 'Refactor parser', 'working')],
        }),
      ),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: work.id,
          sessions: [session('b', 'Write docs', 'waiting', minutesAgo(1))],
        }),
      ),
      expectEntries([
        ['Write docs', 'waiting'],
        ['Refactor parser', 'working'],
      ]),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: personal.id,
          sessions: [session('a', 'Refactor parser', 'waiting', minutesAgo(5))],
        }),
      ),
      expectEntries([
        ['Refactor parser', 'Mac · personal', 'waiting', '5m'],
        ['Write docs', 'Mac · work', 'waiting'],
      ]),
    )
  })

  it('shows a home that went offline as offline entries that keep its last sessions, below the live ones', () => {
    Scene.scene(
      { update, view },
      Scene.given(paired(personal, linux)),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: personal.id,
          sessions: [
            session('a', 'Land the fix', 'waiting', minutesAgo(30)),
            session('b', 'Refactor parser', 'working'),
          ],
        }),
      ),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: linux.id,
          sessions: [session('c', 'Bisect flake', 'working')],
        }),
      ),
      Scene.Subscription.emit(Message.WentOffline({ pairingId: personal.id })),
      expectEntries([
        ['Bisect flake', 'Box · default', 'working'],
        ['Mac · personal', 'Mac is offline', 'offline'],
        ['Land the fix', 'Mac · personal', 'offline'],
        ['Refactor parser', 'Mac · personal', 'offline'],
      ]),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: personal.id,
          sessions: [session('b', 'Refactor parser', 'working')],
        }),
      ),
      expectEntries([
        ['Bisect flake', 'working'],
        ['Refactor parser', 'Mac · personal', 'working'],
      ]),
    )
  })

  it('names the home and the address when a home cannot be reached', () => {
    const reason = 'Mac did not answer at wss://cloud.attn.codes/v1/homes/mac/device within 10 s'
    Scene.scene(
      { update, view },
      Scene.given(paired(personal)),
      Scene.Subscription.emit(Message.LostHome({ pairingId: personal.id, reason })),
      expectEntries([['Mac · personal', reason, 'unreachable']]),
    )
  })

  it('says when a home no longer allows this phone, and keeps the other homes live', () => {
    const reason = 'Mac no longer allows this phone; pair it again from Settings → Phones'
    Scene.scene(
      { update, view },
      Scene.given(paired(personal, linux)),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: personal.id,
          sessions: [session('a', 'Land the fix', 'working')],
        }),
      ),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: linux.id,
          sessions: [session('b', 'Bisect flake', 'working')],
        }),
      ),
      Scene.Subscription.emit(Message.ClosedByHome({ pairingId: personal.id, reason })),
      expectEntries([
        ['Bisect flake', 'Box · default', 'working'],
        ['Mac · personal', reason, 'not allowed'],
        ['Land the fix', 'Mac · personal', 'offline'],
      ]),
    )
  })

  it('shows the names the home welcomes the phone with, after a rename on the home', () => {
    Scene.scene(
      { update, view },
      Scene.given(paired(personal, work)),
      Scene.Subscription.emit(
        Message.WelcomedByHome({
          api: 4,
          pairingId: personal.id,
          homeName: 'Mac',
          profileName: 'side projects',
        }),
      ),
      Scene.Command.resolve(SavePairings, Message.SavedPairings()),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: personal.id,
          sessions: [session('a', 'Land the fix', 'working')],
        }),
      ),
      Scene.Subscription.emit(
        Message.ReceivedSessions({ pairingId: work.id, sessions: [session('b', 'Write docs', 'working')] }),
      ),
      expectEntries([
        ['Land the fix', 'Mac · side projects'],
        ['Write docs', 'Mac · work'],
      ]),
    )
  })

  it('forgets a home that is not connected from its queue entry, and keeps its other pairings', () => {
    Scene.scene(
      { update, view },
      Scene.given(paired(personal, work)),
      Scene.Subscription.emit(
        Message.ReceivedSessions({ pairingId: work.id, sessions: [session('b', 'Write docs', 'working')] }),
      ),
      Scene.Subscription.emit(Message.WentOffline({ pairingId: personal.id })),
      expectEntries([
        ['Write docs', 'Mac · work', 'working'],
        ['Mac · personal', 'Mac is offline', 'offline'],
      ]),
      Scene.click(
        Scene.within(Scene.last(Scene.all.testId('queue-entry')), Scene.role('button', { name: 'Forget' })),
      ),
      Scene.expect(Scene.testId('forget-warning')).toHaveText(
        'Mac is not connected, so it cannot revoke this phone now. Its notifications keep arriving until you revoke this phone in attn → Settings → Phones on Mac.',
      ),
      Scene.click(Scene.role('button', { name: 'Keep' })),
      Scene.expectAll(Scene.all.testId('forget-warning')).toHaveCount(0),
      expectEntries([
        ['Write docs', 'Mac · work', 'working'],
        ['Mac · personal', 'Mac is offline', 'offline'],
      ]),
      Scene.click(
        Scene.within(Scene.last(Scene.all.testId('queue-entry')), Scene.role('button', { name: 'Forget' })),
      ),
      Scene.click(Scene.role('button', { name: 'Forget anyway' })),
      Scene.Command.expectExact(SavePairings({ pairings: [work] })),
      Scene.Command.resolve(SavePairings, Message.SavedPairings()),
      expectEntries([['Write docs', 'Mac · work', 'working']]),
    )
  })

  it('revokes a pairing on its home before it drops the pairing from the phone', () => {
    Scene.scene(
      { update, view },
      Scene.given({ ...paired(personal, work), screen: 'pairings' }),
      Scene.Subscription.emit(
        Message.WelcomedByHome({ pairingId: personal.id, api: 12, homeName: 'Mac', profileName: 'personal' }),
      ),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: personal.id,
          sessions: [session('a', 'Land the fix', 'waiting', minutesAgo(2))],
        }),
      ),
      Scene.Subscription.emit(
        Message.ReceivedSessions({ pairingId: work.id, sessions: [session('b', 'Write docs', 'working')] }),
      ),
      Scene.click(
        Scene.within(Scene.first(Scene.all.testId('pairing-row')), Scene.role('button', { name: 'Forget' })),
      ),
      Scene.Command.expectExact(RevokePairing({ pairingId: personal.id })),
      Scene.expect(
        Scene.within(
          Scene.first(Scene.all.testId('pairing-row')),
          Scene.role('button', { name: 'Forgetting…' }),
        ),
      ).toBeDisabled(),
      Scene.expectAll(Scene.all.testId('pairing-row')).toHaveCount(2),
      Scene.Command.resolve(RevokePairing, Message.RevokedPairing({ pairingId: personal.id })),
      Scene.Command.expectExact(SavePairings({ pairings: [work] })),
      Scene.Command.resolve(SavePairings, Message.SavedPairings()),
      Scene.click(Scene.role('button', { name: 'Queue' })),
      expectEntries([['Write docs', 'Mac · work', 'working']]),
    )
  })

  it('keeps the pairing and says what keeps arriving when the home refuses the revoke or is too old for it', () => {
    Scene.scene(
      { update, view },
      Scene.given({ ...paired(personal, work), screen: 'pairings' }),
      Scene.Subscription.emit(
        Message.WelcomedByHome({ pairingId: personal.id, api: 12, homeName: 'Mac', profileName: 'personal' }),
      ),
      Scene.Subscription.emit(
        Message.WelcomedByHome({ pairingId: work.id, api: 11, homeName: 'Mac', profileName: 'work' }),
      ),
      Scene.click(
        Scene.within(Scene.first(Scene.all.testId('pairing-row')), Scene.role('button', { name: 'Forget' })),
      ),
      Scene.Command.resolve(
        RevokePairing({ pairingId: personal.id }),
        Message.FailedRevoke({ pairingId: personal.id, message: 'Mac went offline' }),
      ),
      Scene.expect(
        Scene.within(Scene.first(Scene.all.testId('pairing-row')), Scene.testId('forget-warning')),
      ).toHaveText(
        'Mac did not revoke this phone: Mac went offline. Its notifications keep arriving until you revoke this phone in attn → Settings → Phones on Mac.',
      ),
      Scene.click(
        Scene.within(Scene.last(Scene.all.testId('pairing-row')), Scene.role('button', { name: 'Forget' })),
      ),
      Scene.Command.expectNone(),
      Scene.expect(
        Scene.within(Scene.last(Scene.all.testId('pairing-row')), Scene.testId('forget-warning')),
      ).toHaveText(
        'attn on Mac is too old to revoke this phone from here. Its notifications keep arriving until you revoke this phone in attn → Settings → Phones on Mac.',
      ),
      Scene.expectAll(Scene.all.testId('pairing-row')).toHaveCount(2),
    )
  })

  it('forgets at once a pairing its home already ended', () => {
    Scene.scene(
      { update, view },
      Scene.given({ ...paired(personal, work), screen: 'pairings' }),
      Scene.Subscription.emit(
        Message.ClosedByHome({
          pairingId: personal.id,
          reason: 'Mac no longer allows this phone; pair it again from Settings → Phones',
        }),
      ),
      Scene.click(
        Scene.within(Scene.first(Scene.all.testId('pairing-row')), Scene.role('button', { name: 'Forget' })),
      ),
      Scene.Command.expectExact(SavePairings({ pairings: [work] })),
      Scene.Command.resolve(SavePairings, Message.SavedPairings()),
      Scene.expectAll(Scene.all.testId('pairing-row')).toHaveCount(1),
    )
  })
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

const expectSectionHeadings = (headings: ReadonlyArray<string>) =>
  Scene.tap<Model, Message>((simulation) => {
    const shown = Scene.getAllByRole('heading')(simulation.html).map(Scene.textContent)
    expect(shown).toEqual(['Queue', ...headings])
  })

describe('the crew stays anchored at the top', () => {
  it('lists the Chief first and keeps a member in its row as its state changes', () => {
    Scene.scene(
      { update, view },
      Scene.given(paired(personal)),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: personal.id,
          sessions: [
            session('s-plain', 'plain agent', 'waiting', minutesAgo(20)),
            member('s-keel', 'keel', 'Keel', 'working'),
            member('s-chief', 'z-chief', 'Tendril', 'idle', null, true),
          ],
          crewBetweenSessions: [betweenSessions('alder', 'Alder')],
        }),
      ),
      expectSectionHeadings(['Crew · 3', 'Your turn · 1']),
      expectEntries([
        ['Tendril', 'Chief', 'idle'],
        ['Alder', 'between sessions'],
        ['Keel', 'working'],
        ['plain agent'],
      ]),
      Scene.expect(Scene.text('1 waiting')).toExist(),

      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: personal.id,
          sessions: [
            session('s-plain', 'plain agent', 'waiting', minutesAgo(20)),
            member('s-keel', 'keel', 'Keel', 'waiting', minutesAgo(5)),
            member('s-chief', 'z-chief', 'Tendril', 'idle', null, true),
          ],
          crewBetweenSessions: [betweenSessions('alder', 'Alder')],
        }),
      ),
      expectSectionHeadings(['Crew · 3', 'Your turn · 1']),
      expectEntries([['Tendril'], ['Alder'], ['Keel', 'waiting', '5m'], ['plain agent']]),
      Scene.expect(Scene.text('2 waiting')).toExist(),
    )
  })

  it('keeps the Crew above Asks', () => {
    Scene.scene(
      { update, view },
      Scene.given(paired(personal)),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: personal.id,
          sessions: [member('s-keel', 'keel', 'Keel', 'idle')],
        }),
      ),
      Scene.Subscription.emit(
        Message.ReceivedAsks({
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
      ),
      expectSectionHeadings(['Crew · 1', 'Asks · 1']),
    )
  })

  it('shows a member on an unreachable outpost, or on a home that went offline, offline in its row', () => {
    Scene.scene(
      { update, view },
      Scene.given(paired(personal)),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: personal.id,
          sessions: [
            { ...member('s-keel', 'keel', 'Keel', 'waiting', minutesAgo(5)), host: 'gpu', offline: true },
          ],
          crewBetweenSessions: [betweenSessions('alder', 'Alder')],
        }),
      ),
      expectSectionHeadings(['Crew · 2']),
      expectEntries([
        ['Alder', 'between sessions'],
        ['Keel', 'gpu', 'offline'],
      ]),
      Scene.expect(Scene.text('1 waiting')).not.toExist(),

      Scene.Subscription.emit(Message.WentOffline({ pairingId: personal.id })),
      expectSectionHeadings(['Crew · 2', 'Offline · 1']),
      expectEntries([
        ['Alder', 'offline'],
        ['Keel', 'offline'],
        ['Mac', 'offline'],
      ]),
    )
  })

  it('names the home of each member when several homes are paired', () => {
    Scene.scene(
      { update, view },
      Scene.given(paired(personal, linux)),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: linux.id,
          sessions: [],
          crewBetweenSessions: [betweenSessions('chief-box', 'Moss', true)],
        }),
      ),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: personal.id,
          sessions: [member('s-keel', 'keel', 'Keel', 'idle')],
          crewBetweenSessions: [betweenSessions('chief-mac', 'Tendril', true)],
        }),
      ),
      expectEntries([
        ['Moss', 'Box'],
        ['Tendril', 'Mac'],
        ['Keel', 'Mac'],
      ]),
    )
  })

  it('counts a crew between sessions as something to show instead of saying there are no agents', () => {
    Scene.scene(
      { update, view },
      Scene.given(paired(personal)),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: personal.id,
          sessions: [],
          crewBetweenSessions: [betweenSessions('alder', 'Alder')],
        }),
      ),
      Scene.expect(Scene.text('No agents yet.')).not.toExist(),
    )
  })

  it('shows a home on api 7 as before, with no Crew section and nothing to start', () => {
    Scene.scene(
      { update, view },
      Scene.given(paired(personal)),
      Scene.Subscription.emit(
        Message.WelcomedByHome({ pairingId: personal.id, api: 7, homeName: 'Mac', profileName: 'personal' }),
      ),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: personal.id,
          sessions: [
            session('s-waits', 'waits', 'waiting', minutesAgo(5)),
            session('s-works', 'works', 'working'),
            session('s-rests', 'rests', 'idle'),
          ],
        }),
      ),
      expectSectionHeadings(['Your turn · 1', 'Working · 1', 'Other agents · 1']),
      Scene.expect(Scene.text('between sessions')).not.toExist(),
    )
  })
})

describe('starting a member between sessions from the phone', () => {
  const startKeel = StartCrewMember({
    key: `${personal.id}/crew/keel`,
    pairingId: personal.id,
    crewMember: 'keel',
  })
  const betweenSessionsHome = Message.ReceivedSessions({
    pairingId: personal.id,
    sessions: [],
    crewBetweenSessions: [betweenSessions('keel', 'Keel')],
  })
  const acceptedKeel = Message.AcceptedStart({ key: `${personal.id}/crew/keel` })

  it('sends the start on a tap, shows it is starting, and the same row becomes the live session', () => {
    Scene.scene(
      { update, view },
      Scene.given(paired(personal)),
      Scene.Subscription.emit(betweenSessionsHome),
      expectEntries([['Keel', 'between sessions']]),

      Scene.click(Scene.text('Keel')),
      Scene.Command.expectExact(startKeel),
      expectEntries([['Keel', 'starting…']]),

      Scene.Command.resolve(startKeel, acceptedKeel),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: personal.id,
          sessions: [{ ...member('s-keel', 'keel', 'Keel', 'launching'), terminalId: 't-keel' }],
          crewBetweenSessions: [],
        }),
      ),
      expectEntries([['Keel', 'launching']]),

      ...openSession('Keel', 't-keel'),
      Scene.expect(composer).toExist(),
    )
  })

  it('names the member, not the session title, at the top of the session a crew row opens', () => {
    Scene.scene(
      { update, view },
      Scene.given(paired(personal)),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: personal.id,
          sessions: [{ ...member('s-keel', 'keel', 'Keel', 'idle'), terminalId: 't-keel' }],
          crewBetweenSessions: [],
        }),
      ),
      ...openSession('Keel', 't-keel'),
      Scene.expect(Scene.role('button', { name: '‹ Queue' })).toExist(),
      Scene.expect(Scene.text('Keel')).toExist(),
      Scene.expect(Scene.text('Keel day')).not.toExist(),
    )
  })

  it('sends one start however many times the starting row is tapped', () => {
    const tapped = update(paired(personal), betweenSessionsHome).model
    const starting = update(
      tapped,
      Message.ClickedMemberBetweenSessions({ pairingId: personal.id, crewMember: 'keel' }),
    )
    expect(starting.commands?.length).toBe(1)
    const again = update(
      starting.model,
      Message.ClickedMemberBetweenSessions({ pairingId: personal.id, crewMember: 'keel' }),
    )
    expect(again.commands ?? []).toEqual([])
  })

  it('shows the reason the home refused the start, and lets the person try again', () => {
    const reason = 'Keel launches in /gone, which is not there'
    Scene.scene(
      { update, view },
      Scene.given(paired(personal)),
      Scene.Subscription.emit(betweenSessionsHome),
      Scene.click(Scene.text('Keel')),
      Scene.Command.resolve(
        startKeel,
        Message.RefusedStart({ key: `${personal.id}/crew/keel`, message: reason }),
      ),
      expectEntries([['Keel', 'between sessions', reason]]),

      Scene.click(Scene.text('Keel')),
      Scene.Command.expectExact(startKeel),
      expectEntries([['Keel', 'starting…']]),
      Scene.Command.resolve(startKeel, acceptedKeel),
    )
  })

  it('offers the start again when the woken session ended before the home ever listed it', () => {
    Scene.scene(
      { update, view },
      Scene.given(paired(personal)),
      Scene.Subscription.emit(betweenSessionsHome),
      Scene.click(Scene.text('Keel')),
      Scene.Command.resolve(startKeel, acceptedKeel),
      expectEntries([['Keel', 'between sessions']]),

      Scene.click(Scene.text('Keel')),
      Scene.Command.expectExact(startKeel),
      expectEntries([['Keel', 'starting…']]),
      Scene.Command.resolve(startKeel, acceptedKeel),
    )
  })

  it('offers no start on a home that is offline', () => {
    Scene.scene(
      { update, view },
      Scene.given(paired(personal)),
      Scene.Subscription.emit(betweenSessionsHome),
      Scene.Subscription.emit(Message.WentOffline({ pairingId: personal.id })),
      expectEntries([
        ['Keel', 'offline'],
        ['Mac', 'offline'],
      ]),
    )
  })
})

describe('a session that is starting', () => {
  it('shows the step its launch runs on its row, then the step that failed with its error', () => {
    Scene.scene(
      { update, view },
      Scene.given(paired(personal)),
      Scene.Subscription.emit(
        Message.WelcomedByHome({ api: 11, pairingId: personal.id, homeName: 'Mac', profileName: 'personal' }),
      ),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: personal.id,
          sessions: [
            {
              ...session('a', 'Land the fix', 'launching'),
              launch: { step: 'Create worktree brisk-heron from origin/main', error: null },
            },
          ],
        }),
      ),
      expectEntries([['Land the fix', 'Create worktree brisk-heron from origin/main', 'launching']]),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: personal.id,
          sessions: [
            {
              ...session('a', 'Land the fix', 'launching'),
              launch: { step: 'Start Claude Code', error: 'claude: command not found' },
            },
          ],
        }),
      ),
      expectEntries([['Land the fix', 'Start Claude Code failed: claude: command not found', 'failed']]),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: personal.id,
          sessions: [session('a', 'Land the fix', 'working')],
        }),
      ),
      Scene.tap<Model, Message>((simulation) => {
        const shown = Scene.getAllByTestId('queue-entry')(simulation.html).map(Scene.textContent)
        expect(shown).toHaveLength(1)
        expect(shown[0]).not.toContain('Start Claude Code')
      }),
    )
  })
})

describe('an empty queue', () => {
  it('says there are no agents only once the welcomed home has listed its sessions', () => {
    Scene.scene(
      { update, view },
      Scene.given(paired(personal)),
      Scene.Subscription.emit(
        Message.WelcomedByHome({ api: 4, pairingId: personal.id, homeName: 'Mac', profileName: 'personal' }),
      ),
      Scene.expect(Scene.text('No agents yet.')).toBeAbsent(),
      Scene.Subscription.emit(Message.ReceivedSessions({ pairingId: personal.id, sessions: [] })),
      Scene.expect(Scene.text('No agents yet.')).toExist(),
    )
  })
})

describe('pairing again', () => {
  it('connects afresh even when the home and profile are the ones already paired', () => {
    const before = {
      ...paired(personal),
      homes: [
        {
          pairing: personal,
          api: 4,
          link: 1,
          status: 'closed' as const,
          reason: 'Mac ended this pairing',
          sessions: [],
          crewBetweenSessions: [],
          listed: false,
          asks: [],
          garden: [],
        },
      ],
    }
    const { model: after } = update(
      before,
      Message.Paired({ pairing: { ...personal, pairedAt: personal.pairedAt + 60_000 } }),
    )
    const links = (model: Model) => subscriptions.links.modelToDependencies(model)
    expect(links(after)).not.toEqual(links(before))
    expect(links(after).connected).toHaveLength(1)
  })

  it('keeps every link running when only a profile name changes', () => {
    const before = paired(personal, work)
    const { model: after } = update(
      before,
      Message.WelcomedByHome({
        api: 4,
        pairingId: personal.id,
        homeName: 'Mac',
        profileName: 'side projects',
      }),
    )
    expect(subscriptions.links.modelToDependencies(after)).toEqual(
      subscriptions.links.modelToDependencies(before),
    )
  })
})

const withSession = (api: number): Model => ({
  ...paired(personal),
  homes: [
    {
      pairing: personal,
      api,
      link: 1,
      status: 'online',
      reason: '',
      crewBetweenSessions: [],
      sessions: [
        { ...session('a', 'Land the fix', 'waiting', minutesAgo(2)), terminalId: 't-a' },
        { ...session('b', 'Write docs', 'waiting', minutesAgo(1)), terminalId: 't-b' },
      ],
      listed: true,
      asks: [],
      garden: [],
    },
  ],
})

const keepFocus = Scene.Mount.resolveAll(
  [KeepFocus, Message.CompletedCommand()],
  [KeepFocus, Message.CompletedCommand()],
)

const composer = Scene.placeholder('Reply to the agent…')

const openSession = (title: string, terminalId: string, link = 1) =>
  [
    Scene.click(Scene.text(title)),
    keepFocus,
    Scene.Mount.expectHas(TerminalMount({ pairingId: personal.id, terminalId, link })),
    Scene.Mount.resolve(TerminalMount, Message.ChangedTerminalStatus({ text: '' })),
  ] as const

const backToQueue = (terminalId: string) =>
  [
    Scene.click(Scene.role('button', { name: '‹ Queue' })),
    Scene.Mount.expectEnded(
      TerminalMount({ pairingId: personal.id, terminalId, link: 1 }),
      KeepFocus(),
      KeepFocus(),
    ),
    Scene.Command.resolve(HideKeyboard, Message.CompletedCommand()),
  ] as const

describe('answering an agent from the phone', () => {
  it('keeps the words in the composer until the home delivers them', () => {
    Scene.scene(
      { update, view },
      Scene.given(withSession(4)),
      ...openSession('Land the fix', 't-a'),
      Scene.type(composer, 'Yes, land it.'),
      Scene.click(Scene.role('button', { name: 'Send' })),
      Scene.Command.resolve(
        SendPrompt,
        Message.FailedPrompt({
          key: `${personal.id}/a`,
          message: 'session input blocked by pending approval',
        }),
      ),
      Scene.expect(composer).toHaveValue('Yes, land it.'),
      Scene.expect(Scene.text('session input blocked by pending approval')).toExist(),
      Scene.click(Scene.role('button', { name: 'Send' })),
      Scene.Command.resolve(
        SendPrompt,
        Message.DeliveredPrompt({ key: `${personal.id}/a`, text: 'Yes, land it.' }),
      ),
      Scene.expect(composer).toHaveValue(''),
      Scene.expect(Scene.text('session input blocked by pending approval')).not.toExist(),
    )
  })

  it('keeps each session’s draft while the person moves between sessions', () => {
    Scene.scene(
      { update, view },
      Scene.given(withSession(4)),
      ...openSession('Land the fix', 't-a'),
      Scene.type(composer, 'Half a thought'),
      ...backToQueue('t-a'),
      ...openSession('Write docs', 't-b'),
      Scene.expect(composer).toHaveValue(''),
      Scene.type(composer, 'Ship the docs.'),
      ...backToQueue('t-b'),
      ...openSession('Land the fix', 't-a'),
      Scene.expect(composer).toHaveValue('Half a thought'),
    )
  })

  it('keeps words typed while an earlier prompt was being delivered', () => {
    const key = `${personal.id}/b`
    const sending: Model = {
      ...withSession(4),
      screen: 'session',
      openSession: { pairingId: personal.id, sessionId: 'b' },
      composers: { [key]: { text: 'Ship the docs.', sending: true, note: '' } },
    }
    const typed = update(sending, Message.ChangedComposer({ value: 'And the changelog.' })).model
    const delivered = update(typed, Message.DeliveredPrompt({ key, text: 'Ship the docs.' })).model
    expect(delivered.composers[key]).toEqual({ text: 'And the changelog.', sending: false, note: '' })
    const elsewhere = update(
      { ...typed, openSession: { pairingId: personal.id, sessionId: 'a' } },
      Message.DeliveredPrompt({ key, text: 'Ship the docs.' }),
    ).model
    expect(elsewhere.composers[key]?.text).toBe('And the changelog.')
  })

  it('opens the terminal again on the new connection after the app returns to the foreground', () => {
    Scene.scene(
      { update, view },
      Scene.given(withSession(4)),
      ...openSession('Land the fix', 't-a'),
      Scene.Subscription.emit(Message.ChangedForeground({ foreground: false })),
      Scene.Mount.expectEnded(TerminalMount),
      Scene.Subscription.emit(Message.ChangedForeground({ foreground: true })),
      Scene.Subscription.emit(Message.StartedLink({ pairingId: personal.id, link: 2 })),
      Scene.Mount.expectHas(TerminalMount({ pairingId: personal.id, terminalId: 't-a', link: 2 })),
      Scene.Mount.resolve(TerminalMount, Message.ChangedTerminalStatus({ text: '' })),
    )
  })

  it('says the home is not connected and turns the keys and Send off until it is back', () => {
    Scene.scene(
      { update, view },
      Scene.given(withSession(4)),
      ...openSession('Land the fix', 't-a'),
      Scene.type(composer, 'Yes'),
      Scene.Subscription.emit(
        Message.LostHome({ pairingId: personal.id, reason: 'Mac: no answer for 10 s; reconnecting' }),
      ),
      Scene.expect(Scene.testId('home-offline')).toHaveText(
        'Mac: no answer for 10 s; reconnecting. Keys and Send work again when it is back.',
      ),
      Scene.expect(Scene.role('button', { name: '^C' })).toBeDisabled(),
      Scene.expect(Scene.role('button', { name: 'Send' })).toBeDisabled(),
      Scene.Subscription.emit(
        Message.WelcomedByHome({ pairingId: personal.id, api: 4, homeName: 'Mac', profileName: 'personal' }),
      ),
      Scene.expect(Scene.testId('home-offline')).not.toExist(),
      Scene.expect(Scene.role('button', { name: '^C' })).not.toBeDisabled(),
    )
  })

  it('offers Hide to close the keyboard only while the keyboard is open', () => {
    Scene.scene(
      { update, view },
      Scene.given(withSession(4)),
      ...openSession('Land the fix', 't-a'),
      Scene.expect(Scene.role('button', { name: 'Hide' })).not.toExist(),
      Scene.Subscription.emit(Message.ChangedKeyboard({ height: 336 })),
      Scene.click(Scene.role('button', { name: 'Hide' })),
      Scene.Command.expectHas(HideKeyboard),
      Scene.Command.resolve(HideKeyboard, Message.CompletedCommand()),
      Scene.Subscription.emit(Message.ChangedKeyboard({ height: 0 })),
      Scene.expect(Scene.role('button', { name: 'Hide' })).not.toExist(),
    )
  })

  it('closes the keyboard when the person taps the terminal', () => {
    Scene.scene(
      { update, view },
      Scene.given({ ...withSession(4), keyboardHeight: 336 }),
      Scene.click(Scene.text('Land the fix')),
      keepFocus,
      Scene.Mount.resolve(TerminalMount, Message.TappedTerminal()),
      Scene.Command.expectHas(HideKeyboard),
      Scene.Command.resolve(HideKeyboard, Message.CompletedCommand()),
    )
  })

  it('ignores a tap on the terminal while the keyboard is closed', () => {
    Scene.scene(
      { update, view },
      Scene.given(withSession(4)),
      Scene.click(Scene.text('Land the fix')),
      keepFocus,
      Scene.Mount.resolve(TerminalMount, Message.TappedTerminal()),
      Scene.Command.expectNone(),
    )
  })

  it('says why when the home is too old to open terminals', () => {
    Scene.scene(
      { update, view },
      Scene.given(withSession(3)),
      Scene.click(Scene.text('Land the fix')),
      Scene.Mount.expectNone(),
      Scene.expect(
        Scene.text('attn on Mac is too old to open terminals from a phone. Update it to the latest attn.'),
      ).toExist(),
    )
  })
})

describe('push notifications', () => {
  it('registers every welcomed home, and each again when iOS rotates the token', () => {
    const first = { token: 'aa'.repeat(32), environment: 'production' as const }
    const rotated = { token: 'bb'.repeat(32), environment: 'production' as const }
    const at = (pairing: Pairing, pushToken: typeof first) =>
      RegisterPush({ cloud: pairing.cloud, homeId: pairing.homeId, pushToken })
    const registered = (pairing: Pairing) =>
      Message.RegisteredPush({ homeKey: pushHomeKey(pairing.cloud, pairing.homeId) })
    Scene.scene(
      { update, view },
      Scene.given(paired(personal, work, linux)),
      Scene.Subscription.emit(
        Message.WelcomedByHome({ api: 4, pairingId: personal.id, homeName: 'Mac', profileName: 'personal' }),
      ),
      Scene.Command.expectNone(),
      Scene.Subscription.emit(Message.ReceivedSessions({ pairingId: personal.id, sessions: [] })),
      Scene.Subscription.emit(Message.ReceivedSessions({ pairingId: work.id, sessions: [] })),
      Scene.Subscription.emit(Message.ReceivedPushToken({ pushToken: first })),
      Scene.Command.expectExact(at(personal, first)),
      Scene.Command.resolve(at(personal, first), registered(personal)),
      Scene.Subscription.emit(
        Message.WelcomedByHome({ api: 4, pairingId: linux.id, homeName: 'Box', profileName: 'default' }),
      ),
      Scene.Command.expectExact(at(linux, first)),
      Scene.Command.resolve(at(linux, first), registered(linux)),
      Scene.Subscription.emit(Message.ReceivedSessions({ pairingId: linux.id, sessions: [] })),
      Scene.Subscription.emit(Message.ReceivedPushToken({ pushToken: rotated })),
      Scene.Command.expectExact(at(personal, rotated), at(linux, rotated)),
      Scene.Command.resolve(at(personal, rotated), registered(personal)),
      Scene.Command.resolve(at(linux, rotated), registered(linux)),
    )
  })

  it('names each home that refused the token until it accepts one, and says when notifications are off', () => {
    const pushToken = { token: 'aa'.repeat(32), environment: 'production' as const }
    const refusal = 'Attn Cloud refused this phone’s push token (403): device is not on the allowlist'
    Scene.scene(
      { update, view },
      Scene.given({ ...paired(personal, linux), pushToken }),
      Scene.Subscription.emit(
        Message.WelcomedByHome({ api: 4, pairingId: personal.id, homeName: 'Mac', profileName: 'personal' }),
      ),
      Scene.Command.resolve(
        RegisterPush,
        Message.FailedPush({ homeKey: pushHomeKey(personal.cloud, personal.homeId), message: refusal }),
      ),
      Scene.Subscription.emit(
        Message.WelcomedByHome({ api: 4, pairingId: linux.id, homeName: 'Box', profileName: 'default' }),
      ),
      Scene.Command.resolve(
        RegisterPush,
        Message.RegisteredPush({ homeKey: pushHomeKey(linux.cloud, linux.homeId) }),
      ),
      Scene.expect(Scene.text(`Mac: ${refusal}`)).toExist(),
      Scene.Subscription.emit(
        Message.WelcomedByHome({ api: 4, pairingId: personal.id, homeName: 'Mac', profileName: 'personal' }),
      ),
      Scene.Command.resolve(
        RegisterPush,
        Message.RegisteredPush({ homeKey: pushHomeKey(personal.cloud, personal.homeId) }),
      ),
      Scene.expect(Scene.text(`Mac: ${refusal}`)).not.toExist(),
      Scene.Subscription.emit(Message.RefusedPush({ message: notificationsOff })),
      Scene.expect(Scene.text(notificationsOff)).toExist(),
    )
  })

  it('opens the waiting agent’s session when its notification is tapped', () => {
    Scene.scene(
      { update, view },
      Scene.given(withSession(4)),
      Scene.Subscription.emit(
        Message.TappedNotification({ pairingId: personal.id, sessionId: 'a', askId: '' }),
      ),
      keepFocus,
      Scene.Mount.expectHas(TerminalMount({ pairingId: personal.id, terminalId: 't-a', link: 1 })),
      Scene.Mount.resolve(TerminalMount, Message.ChangedTerminalStatus({ text: '' })),
    )
  })

  it('shows the tapped session connecting, never offline or gone, while the app comes back', () => {
    const started = session('c', 'Ship the release', 'waiting', minutesAgo(1))
    Scene.scene(
      { update, view },
      Scene.given(withSession(4)),
      Scene.Subscription.emit(Message.ChangedForeground({ foreground: false })),
      Scene.Subscription.emit(Message.ChangedForeground({ foreground: true })),
      Scene.Subscription.emit(
        Message.TappedNotification({ pairingId: personal.id, sessionId: 'c', askId: '' }),
      ),
      ...connectingTo('Mac'),
      Scene.Subscription.emit(Message.StartedLink({ pairingId: personal.id, link: 2 })),
      Scene.Subscription.emit(
        Message.WelcomedByHome({ pairingId: personal.id, api: 4, homeName: 'Mac', profileName: 'personal' }),
      ),
      ...connectingTo('Mac'),
      Scene.Subscription.emit(
        Message.ReceivedSessions({ pairingId: personal.id, sessions: [{ ...started, terminalId: 't-c' }] }),
      ),
      keepFocus,
      Scene.Mount.expectHas(TerminalMount({ pairingId: personal.id, terminalId: 't-c', link: 2 })),
      Scene.Mount.resolve(TerminalMount, Message.ChangedTerminalStatus({ text: '' })),
      Scene.expect(Scene.text('Ship the release')).toExist(),
    )
  })

  it('shows a cached session connecting, not offline, until its home is back', () => {
    Scene.scene(
      { update, view },
      Scene.given(withSession(4)),
      Scene.Subscription.emit(Message.ChangedForeground({ foreground: false })),
      Scene.Subscription.emit(Message.ChangedForeground({ foreground: true })),
      Scene.Subscription.emit(
        Message.TappedNotification({ pairingId: personal.id, sessionId: 'a', askId: '' }),
      ),
      keepFocus,
      Scene.expect(Scene.text('Connecting to Mac…')).toExist(),
      Scene.expect(Scene.testId('home-offline')).not.toExist(),
      Scene.expect(Scene.text('connecting… · Mac · personal')).toExist(),
      Scene.Subscription.emit(Message.StartedLink({ pairingId: personal.id, link: 2 })),
      Scene.Mount.expectHas(TerminalMount({ pairingId: personal.id, terminalId: 't-a', link: 2 })),
      Scene.Mount.resolve(TerminalMount, Message.ChangedTerminalStatus({ text: '' })),
      Scene.expect(Scene.testId('home-offline')).not.toExist(),
    )
  })

  it('shows the tapped session connecting when the tap launches the app', () => {
    Scene.scene(
      { update, view },
      Scene.given({ ...paired(), loaded: false }),
      Scene.Subscription.emit(
        Message.TappedNotification({ pairingId: personal.id, sessionId: 'a', askId: '' }),
      ),
      ...connectingTo(''),
      Scene.Subscription.emit(Message.LoadedPairings({ pairings: [personal] })),
      ...connectingTo('Mac'),
      Scene.Subscription.emit(Message.StartedLink({ pairingId: personal.id, link: 1 })),
      Scene.Subscription.emit(
        Message.WelcomedByHome({ pairingId: personal.id, api: 4, homeName: 'Mac', profileName: 'personal' }),
      ),
      Scene.Subscription.emit(
        Message.ReceivedSessions({
          pairingId: personal.id,
          sessions: [{ ...session('a', 'Land the fix', 'waiting', minutesAgo(2)), terminalId: 't-a' }],
        }),
      ),
      keepFocus,
      Scene.Mount.expectHas(TerminalMount({ pairingId: personal.id, terminalId: 't-a', link: 1 })),
      Scene.Mount.resolve(TerminalMount, Message.ChangedTerminalStatus({ text: '' })),
    )
  })
})

const connectingTo = (homeName: string) =>
  [
    Scene.expect(Scene.text(homeName ? `Connecting to ${homeName}…` : 'Connecting…')).toExist(),
    Scene.expect(Scene.text('This session is gone.')).not.toExist(),
    Scene.expect(Scene.testId('home-offline')).not.toExist(),
  ] as const

describe('agents waiting on their seeds', () => {
  const online = (model: Model): Model => ({
    ...model,
    homes: model.homes.map((home) => ({ ...home, status: 'online', api: 12, listed: true })),
  })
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
    stateChangedAt: minutesAgo(30),
    reason: null,
    wait,
  })
  const garden = (...seeds: ReadonlyArray<GardenSeed>) =>
    Scene.Subscription.emit(Message.ReceivedGarden({ pairingId: personal.id, seeds }))
  const expectWaits = (expected: ReadonlyArray<ReadonlyArray<string>>) =>
    Scene.tap<Model, Message>((simulation) => {
      const shown = Scene.getAllByTestId('wait-entry')(simulation.html).map(Scene.textContent)
      expect(shown).toHaveLength(expected.length)
      expected.forEach((parts, index) => {
        for (const part of parts) expect(shown[index]).toContain(part)
      })
    })
  const land = waiting('s-land', 'Land the release', 'Release builder', openWait())
  const landKey = `${personal.id}/wait/s-land`
  const wake = EndWait({ key: landKey, pairingId: personal.id, seedId: 's-land', action: 'wake_now' })
  const cancel = EndWait({ key: landKey, pairingId: personal.id, seedId: 's-land', action: 'cancel' })

  it('lists who waits, for what, until when and who wakes, soonest first, with the waits that ended today below', () => {
    Scene.scene(
      { update, view },
      Scene.given(online(paired(personal))),
      garden(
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
            ended: { at: minutesAgo(90), cause: 'condition', detail: 's-3jq0n8 harvested', woke: 'Planner' },
          }),
        ),
      ),
      expectSectionHeadings(['Waiting · 2', 'Ended today · 1']),
      expectWaits([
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
      ]),
    )
  })

  it('wakes the tender through the home, and shows the wait ended once the home says so', () => {
    Scene.scene(
      { update, view },
      Scene.given(online(paired(personal))),
      garden(land),
      Scene.click(Scene.role('button', { name: 'Wake now' })),
      Scene.Command.expectExact(wake),
      expectWaits([['Land the release', 'Waking…']]),
      Scene.Command.resolve(wake, Message.EndedWait({ key: landKey })),
      garden({
        ...land,
        wait: openWait({ ended: { at: now, cause: 'wake_now', detail: null, woke: 'Release builder' } }),
      }),
      expectSectionHeadings(['Ended today · 1']),
      expectWaits([['Land the release', 'Woken now', 'Woke Release builder', 'just now']]),
    )
  })

  it('asks before canceling, keeps the wait on Keep waiting, and cancels on Cancel wait', () => {
    Scene.scene(
      { update, view },
      Scene.given(online(paired(personal))),
      garden(land),
      Scene.click(Scene.role('button', { name: 'Cancel' })),
      Scene.Command.expectNone(),
      expectWaits([['End the wait without waking anyone?']]),
      Scene.click(Scene.role('button', { name: 'Keep waiting' })),
      Scene.expect(Scene.role('button', { name: 'Wake now' })).toExist(),

      Scene.click(Scene.role('button', { name: 'Cancel' })),
      Scene.click(Scene.role('button', { name: 'Cancel wait' })),
      Scene.Command.expectExact(cancel),
      expectWaits([['Canceling…']]),
      Scene.Command.resolve(cancel, Message.EndedWait({ key: landKey })),
      garden({
        ...land,
        wait: openWait({ ended: { at: now, cause: 'canceled', detail: 'cleared by the user', woke: null } }),
      }),
      expectWaits([['Land the release', 'Canceled: cleared by the user', 'Woke nobody']]),
    )
  })

  it("shows the home's reason when it refuses, and offers Wake now again", () => {
    const reason = 's-land no longer waits'
    Scene.scene(
      { update, view },
      Scene.given(online(paired(personal))),
      garden(land),
      Scene.click(Scene.role('button', { name: 'Wake now' })),
      Scene.Command.resolve(wake, Message.RefusedWaitEnd({ key: landKey, message: reason })),
      expectWaits([['Land the release', reason]]),
      Scene.click(Scene.role('button', { name: 'Wake now' })),
      Scene.Command.expectExact(wake),
      Scene.Command.resolve(wake, Message.EndedWait({ key: landKey })),
    )
  })

  it('names each wait as the desktop does, and offers only Cancel when the resume is blocked', () => {
    Scene.scene(
      { update, view },
      Scene.given(online(paired(personal))),
      garden(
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
      ),
      expectWaits([
        ['Publish the docsDocs writer · ', 'Resume blocked: its harness is gone'],
        ['Move the seeds-moved · ', 'Woke nobody'],
        ['Review the planPlanner · ', 'Woke Planner'],
      ]),
      Scene.tap<Model, Message>((simulation) => {
        const shown = Scene.getAllByTestId('wait-entry')(simulation.html).map(Scene.textContent).join('\n')
        expect(shown).not.toMatch(/ag-|New tender/)
      }),
      Scene.expect(Scene.role('button', { name: 'Wake now' })).not.toExist(),
      Scene.expect(Scene.role('button', { name: 'Cancel' })).toExist(),
    )
  })

  it('offers neither Wake now nor Cancel while the home is offline', () => {
    Scene.scene(
      { update, view },
      Scene.given(online(paired(personal))),
      garden(land),
      Scene.Subscription.emit(Message.WentOffline({ pairingId: personal.id })),
      expectWaits([['Land the release', 'offline']]),
      Scene.expect(Scene.role('button', { name: 'Wake now' })).not.toExist(),
      Scene.expect(Scene.role('button', { name: 'Cancel' })).not.toExist(),
    )
  })
})
