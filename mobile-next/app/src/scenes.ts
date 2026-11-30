import { Locator, type Scene } from '@effect/ui/testing'
import { linkTarget, type Pairing } from 'attn-phone-core/pairing'
import type { Home, QueueSession } from 'attn-phone-core/queue'
import { AppMessage, AppNoDeps, initialModel, linkTo, type AppModel } from './App'

export const personal: Pairing = {
  id: 'mac/p-personal',
  cloud: 'https://cloud.attn.codes',
  homeId: 'mac',
  homeNoisePub: 'key',
  homeName: 'Mac',
  profileId: 'p-personal',
  profileName: 'personal',
  pairedAt: Date.parse('2026-11-01T09:00:00Z'),
}
export const work: Pairing = { ...personal, id: 'mac/p-work', profileId: 'p-work', profileName: 'work' }
export const linux: Pairing = {
  ...personal,
  id: 'box/p-default',
  homeId: 'box',
  homeName: 'Box',
  profileId: 'p-default',
  profileName: 'default',
}

export const now = Date.parse('2026-11-02T12:00:00Z')
export const minutesAgo = (minutes: number) => now - minutes * 60_000

export const session = (
  id: string,
  title: string,
  state: QueueSession['state'],
  waitingSince: number | null = null,
): QueueSession => ({
  id,
  title,
  agent: 'mock-agent',
  state,
  waitingSince,
  host: null,
  offline: false,
  terminalId: null,
  crewMember: null,
  crewMemberName: null,
  chief: false,
  launch: null,
  scrollToBottom: null,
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

export const paired = (...pairings: ReadonlyArray<Pairing>): AppModel => ({
  ...initialModel,
  loaded: true,
  homes: pairings.map(home),
  now,
})

export const online = (...pairings: ReadonlyArray<Pairing>): AppModel => ({
  ...paired(...pairings),
  homes: pairings.map((pairing) => ({
    ...home(pairing),
    link: 1,
    status: 'online',
    listed: true,
    garden: [],
  })),
})

export const link = (pairing: Pairing) => linkTo(linkTarget(pairing)).key

export const welcomed = (pairing: Pairing, api: number) =>
  AppMessage.WelcomedByHome({
    pairingId: pairing.id,
    api,
    homeName: pairing.homeName,
    profileName: pairing.profileName,
  })

export const sessions = (pairing: Pairing, list: ReadonlyArray<QueueSession>) =>
  AppMessage.ReceivedSessions({ pairingId: pairing.id, sessions: list })

export const testId = (id: string): Locator.Locator => ({
  description: `testID ${JSON.stringify(id)}`,
  all: (root) => Locator.elements(root).filter((node) => node.props?.['testID'] === id),
})

const matches = (shown: string, label: string | RegExp) =>
  typeof label === 'string' ? shown === label : label.test(shown)

export const role = (name: string, label?: string | RegExp): Locator.Locator => ({
  description: `role ${name}${label === undefined ? '' : ` ${String(label)}`}`,
  all: (root) =>
    Locator.elements(root).filter((node) => {
      if (node.props?.['accessibilityRole'] !== name) return false
      if (label === undefined) return true
      const named = node.props['accessibilityLabel']
      return typeof named === 'string' ? matches(named, label) : matches(Locator.textOf(node), label)
    }),
})

export const nth = (locator: Locator.Locator, index: number): Locator.Locator => ({
  description: `${locator.description} #${index}`,
  all: (root) => {
    const found = locator.all(root)
    const node = found.at(index)
    return node === undefined ? [] : [node]
  },
})

export const textbox = (label: string): Locator.Locator => ({
  description: `textbox ${JSON.stringify(label)}`,
  all: (root) =>
    Locator.elements(root).filter(
      (node) => node.tag === 'input' && node.props?.['accessibilityLabel'] === label,
    ),
})

export type S = Scene.Steps<typeof AppNoDeps>

export const press = (s: S, locator: Locator.Locator) => s.fire(locator, 'press', {})

export const type = (s: S, locator: Locator.Locator, value: string) => s.fire(locator, 'input', { value })

export const texts = (s: S, locator: Locator.Locator) => s.all(locator).map(Locator.textOf)
