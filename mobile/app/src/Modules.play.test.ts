import { TestHost } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import type { HomeGatewayModuleDataIn } from 'attn-phone-core/homeGateway/generated'
import { Effect } from 'effect'
import type { PhoneModuleData } from './Phone'
import { minutesAgo, personal, phone, role, session, testId, work, type World } from './world'

const sessionsModule = {
  name: 'sessions',
  version: 0,
  screens: [{ name: 'sessions', script: 'sessions.luau', place: 'sidebar' }],
  files: { 'sessions.luau': 'return {}' },
  local_data: [
    { name: 'filter', in: 'window' as HomeGatewayModuleDataIn },
    { name: 'view', in: 'machine' as HomeGatewayModuleDataIn },
  ],
}

const fix = { ...session('s-1', 'Land the fix', 'waiting', minutesAgo(2)), terminalId: 't-1' }

const sessionData = (id: string, title: string) => ({
  path: ['attn', 'sessions', id],
  value: { id, label: title },
})

const moduleEntry = testId('module-entry')
const moduleScreen = testId('module-screen')

const withModules = <E>(
  platform: 'ios' | 'android',
  body: (w: World) => Effect.Effect<void, E, TestHost.TestHost>,
) =>
  phone({ pairings: [personal], platform }, (w) =>
    Effect.gen(function* () {
      yield* w.home(personal).welcome(33)
      yield* w.home(personal).sessions([fix])
      yield* w.home(personal).garden([])
      yield* w.home(personal).modules([sessionsModule])
      yield* w.home(personal).attnData([sessionData('s-1', 'Land the fix')])
      yield* body(w)
    }),
  )

describe('module screen', () => {
  it.effect('opens the profile sidebar screen and hands it attn data, the whole set when it is ready', () =>
    withModules('ios', (w) =>
      Effect.gen(function* () {
        yield* w.press(moduleEntry)
        assert.strictEqual(yield* w.prop(moduleScreen, 'moduleName'), 'sessions')
        assert.strictEqual(yield* w.prop(moduleScreen, 'moduleEntry'), 'sessions.luau')
        assert.strictEqual(yield* w.prop(moduleScreen, 'moduleFiles'), JSON.stringify(sessionsModule.files))

        yield* w.fire(moduleScreen, 'ready', {})
        assert.deepStrictEqual(w.fedModules().at(-1), {
          instance: `module:${personal.id}`,
          fed: { reset: true, changes: [sessionData('s-1', 'Land the fix')] },
        })

        yield* w.home(personal).attnData([{ path: ['attn', 'sessions', 's-1'] }])
        assert.deepStrictEqual(w.fedModules().at(-1), {
          instance: `module:${personal.id}`,
          fed: { reset: false, changes: [{ path: ['attn', 'sessions', 's-1'] }] },
        })

        yield* w.fire(moduleScreen, 'ready', {})
        assert.deepStrictEqual(w.fedModules().at(-1)?.fed, { reset: true, changes: [] })
      }),
    ),
  )

  it.effect('keeps what a screen saves on this phone for its pairing, after the app restarts too', () => {
    const openModule = (w: World, pairing: typeof personal) =>
      Effect.gen(function* () {
        yield* w.home(pairing).welcome(33)
        yield* w.home(pairing).sessions([])
        yield* w.home(pairing).garden([])
        yield* w.home(pairing).modules([sessionsModule])
        yield* w.press(moduleEntry)
        return JSON.parse(String(yield* w.prop(moduleScreen, 'moduleKept')))
      })
    const kept = (saved: object) => ({
      module: 'sessions',
      names: { filter: 'window', view: 'machine' },
      saved,
    })
    let stored: PhoneModuleData = {}
    return Effect.gen(function* () {
      yield* phone({ pairings: [personal, work], platform: 'ios' }, (w) =>
        Effect.gen(function* () {
          assert.deepStrictEqual(yield* openModule(w, personal), kept({}))
          yield* w.moduleSaves(`module:${personal.id}`, [
            { module: 'sessions', name: 'view', value: { roles: 'all' } },
            { module: 'sessions', name: 'old', value: 1 },
          ])
          yield* w.moduleSaves(`module:${personal.id}`, [{ module: 'sessions', name: 'old' }])
          stored = w.savedModuleData()
        }),
      )
      yield* phone({ pairings: [personal, work], platform: 'ios', moduleData: stored }, (w) =>
        Effect.gen(function* () {
          assert.deepStrictEqual(yield* openModule(w, personal), kept({ view: { roles: 'all' } }))
        }),
      )
      yield* phone({ pairings: [personal, work], platform: 'ios', moduleData: stored }, (w) =>
        Effect.gen(function* () {
          assert.deepStrictEqual(yield* openModule(w, work), kept({}))
        }),
      )
    })
  })

  it.effect('runs the sidebar screen the profile chose on the desktop', () =>
    withModules('ios', (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).modules([
          sessionsModule,
          {
            name: 'mine',
            version: 2,
            screens: [
              { name: 'board', script: 'board.luau', place: 'tile' },
              { name: 'list', script: 'list.luau', place: 'sidebar' },
            ],
            files: { 'list.luau': 'return {}' },
          },
        ])
        yield* w
          .home(personal)
          .attnData([{ path: ['attn', 'settings', 'sidebar.screen'], value: 'mine/list' }])
        yield* w.press(moduleEntry)
        assert.strictEqual(yield* w.prop(moduleScreen, 'moduleName'), 'mine')
        assert.strictEqual(yield* w.prop(moduleScreen, 'moduleEntry'), 'list.luau')
      }),
    ),
  )

  it.effect('opens the agent a row asks to open', () =>
    withModules('ios', (w) =>
      Effect.gen(function* () {
        yield* w.press(moduleEntry)
        yield* w.fire(moduleScreen, 'ask', {
          asks: JSON.stringify([{ kind: 'run', command: 'open', args: { id: 's-1' } }]),
        })
        yield* w.page(personal, 't-1', { t: 'open', cols: 80, rows: 24 })
        assert.deepStrictEqual(
          w
            .terminals()
            .filter((open) => !open.closed)
            .map((open) => [open.pairingId, open.terminalId]),
          [[personal.id, 't-1']],
        )
      }),
    ),
  )

  it.effect('says why the timing could not be shared', () =>
    withModules('ios', (w) =>
      Effect.gen(function* () {
        yield* w.press(moduleEntry)
        yield* w.press(role('button', 'Share timing'))
        yield* w.refuse(
          w.take('moduleTiming', (call) => call.instance === `module:${personal.id}`),
          'gone',
        )
        assert.deepStrictEqual(yield* w.texts(testId('share-module-timing')), ['gone'])
      }),
    ),
  )

  it.effect('starts over from what the home sends after a reconnect', () =>
    withModules('ios', (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).welcome(33)
        assert.deepStrictEqual(w.fedModules().at(-1), {
          instance: `module:${personal.id}`,
          fed: { reset: true, changes: [] },
        })
        yield* w.press(moduleEntry)
        yield* w.fire(moduleScreen, 'ready', {})
        assert.deepStrictEqual(w.fedModules().at(-1)?.fed, { reset: true, changes: [] })
      }),
    ),
  )

  it.effect('offers no module screen on Android', () =>
    withModules('android', (w) =>
      Effect.gen(function* () {
        assert.deepStrictEqual((yield* w.all(moduleEntry)).length, 0)
      }),
    ),
  )
})
