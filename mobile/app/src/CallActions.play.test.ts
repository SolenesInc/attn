import { Locator } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import type { ChatView } from 'attn-phone-core/chat/chat'
import type { ChatRow } from 'attn-phone-core/chat/rows'
import type { ChatBackgroundTask, ChatCallAct, ChatCallRow } from 'attn-phone-core/chat/rows.generated'
import { Effect, Exit } from 'effect'
import { minutesAgo, now, personal, phone, role, session, testId, type World } from './world'

const over = 'This call is no longer running.'

const program = (can: ReadonlyArray<ChatCallAct> | undefined, more: Partial<ChatCallRow> = {}): ChatRow => ({
  _tag: 'call',
  id: 'c/build',
  entry: 2,
  kind: 'execute',
  name: 'codemode',
  status: 'running',
  subject: "return await tools.bash({command: 'make'});",
  summary: 'Watch the build',
  ...(can === undefined ? {} : { can: [...can] }),
  ...more,
})

const answered = {
  status: 'done',
  ms: 57,
  calls: { execute: 1 },
  to: 3,
  output: { text: 'Program moved to the background as 17 (Watch the build).' },
} as const

const working: NonNullable<ChatView['state']> = {
  status: 'working',
  since: now,
  stopTarget: { conversation: 'one', entry: 1 },
}

const chatOf = (rows: ReadonlyArray<ChatRow>, state = working): ChatView => ({
  status: { _tag: 'Live' },
  state,
  rows: [{ _tag: 'user', id: 'u', entry: 1, at: minutesAgo(1), text: 'Watch the build' }, ...rows],
  older: { more: false, reading: false },
  unfolded: new Map(),
  waiting: { calls: [], known: true },
})

const both = ['stop', 'background'] as const

const move = role('button', 'Move to background: Watch the build')
const stop = role('button', 'Stop: Watch the build')
const stopTurn = role('button', 'Stop')
const actions = testId('chat-call-actions')
const acted = (w: World) => w.take('chat', ({ asked }) => asked === 'act')
const isDisabled = (w: World, button: typeof move) =>
  Effect.map(w.prop(button, 'accessibilityState'), (state) => (state as { disabled: boolean }).disabled)

describe.each(['android', 'ios'] as const)('a program in a chat, on %s', (platform) => {
  const opened = <E>(body: (w: World) => Effect.Effect<void, E, any>) =>
    phone({ pairings: [personal], platform }, (w) =>
      Effect.gen(function* () {
        const chat = { ...session('s-1', 'Ship it', 'working', minutesAgo(4)), kind: 'chat', agent: 'attnx' }
        yield* w.home(personal).welcome(69)
        yield* w.home(personal).sessions([chat as ReturnType<typeof session>])
        yield* w.press(Locator.text('Ship it'))
        yield* body(w)
      }),
    )

  it.effect('moves to the background once, and keeps its Stop after the call has answered', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* w.showChat(chatOf([program(both)]))
        yield* w.press(move)
        assert.isTrue(yield* isDisabled(w, move))
        const again = yield* Effect.exit(w.press(move))
        assert.isTrue(Exit.isFailure(again), 'a second press reaches nothing')
        const moved = acted(w)
        assert.strictEqual(moved.acted?.call, 'c/build')
        assert.strictEqual(moved.acted?.act, 'background')
        assert.lengthOf(
          w.pending().filter(({ kind }) => kind === 'chat'),
          0,
        )
        yield* w.answer(moved, undefined)
        yield* w.showChat(chatOf([program(['stop'], answered)]))
        yield* w.expect(move).toBeAbsent()
        yield* w.expect(stopTurn).toExist()

        yield* w.press(stop)
        const stopped = acted(w)
        assert.strictEqual(stopped.acted?.call, 'c/build')
        assert.strictEqual(stopped.acted?.act, 'stop')
        yield* w.answer(stopped, undefined)
        yield* w.showChat(chatOf([program(undefined, answered)]))
        yield* w.expect(actions).toBeAbsent()
      }),
    ),
  )

  it.effect('stops in front while the turn goes on', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* w.showChat(chatOf([program(both)]))
        yield* w.press(stop)
        const stopped = acted(w)
        assert.strictEqual(stopped.acted?.act, 'stop')
        yield* w.answer(stopped, undefined)
        yield* w.showChat(chatOf([program(undefined, { status: 'interrupted' })]))
        yield* w.expect(stop).toBeAbsent()
        yield* w.expect(stopTurn).toExist()
      }),
    ),
  )

  it.effect('says in the home’s words why it refused, when the desktop was first', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* w.showChat(chatOf([program(both)]))
        yield* w.press(stop)
        yield* w.showChat(chatOf([program(undefined, { status: 'interrupted' })]))
        yield* w.expect(stop).toBeAbsent()
        yield* w.refuseChat(acted(w), over)
        yield* w.expect(Locator.text(over)).toExist()
        yield* w.press(role('button', 'Dismiss'))
        yield* w.expect(Locator.text(over)).toBeAbsent()
      }),
    ),
  )

  it.effect('lets the user press again after the connection was lost', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* w.showChat(chatOf([program(both)]))
        yield* w.press(move)
        yield* w.refuse(acted(w), 'the connection closed')
        yield* w.expect(Locator.text('Could not move it to the background')).toExist()
        assert.isFalse(yield* isDisabled(w, move))
        yield* w.press(move)
        assert.strictEqual(acted(w).acted?.act, 'background')
      }),
    ),
  )

  it.effect('stops from the list of background work, where the row of the call is out of reach', () =>
    opened((w) =>
      Effect.gen(function* () {
        const build = { id: 'c/build', kind: 'command', description: 'Watch the build' } as const
        const tests = { id: 'c/tests', kind: 'command', description: 'Watch the tests' } as const
        const beside = { id: 'b1', kind: 'command', description: 'Serve the docs' } as const
        const behind = (...background: ReadonlyArray<ChatBackgroundTask>) =>
          chatOf([], { status: 'idle', background: [...background] })
        yield* w.showChat(behind({ ...build, can: ['stop'] }))
        yield* w.press(stop)
        const stopped = acted(w)
        assert.strictEqual(stopped.acted?.call, 'c/build')
        assert.strictEqual(stopped.acted?.act, 'stop')
        assert.isTrue(yield* isDisabled(w, stop))
        yield* w.answer(stopped, undefined)

        yield* w.showChat(behind({ ...tests, can: ['stop'] }, beside))
        yield* w.expect(actions).toBeAbsent()
        const header = role('button', /Running in the background/)
        assert.isTrue(yield* w.prop(header, 'accessible'))
        yield* w.press(header)
        yield* w.expect(Locator.inside(header, role('button', /^Stop: /))).toBeAbsent()
        yield* w.press(role('button', 'Stop: Watch the tests'))
        assert.strictEqual(acted(w).acted?.call, 'c/tests')
        assert.lengthOf(yield* w.all(actions), 1)
      }),
    ),
  )

  it.effect('offers neither action with an older home, though the program runs', () =>
    opened((w) =>
      Effect.gen(function* () {
        yield* w.showChat(chatOf([program(undefined, { calls: { execute: 1 } })]))
        yield* w.expect(Locator.text('Watch the build')).toExist()
        yield* w.expect(actions).toBeAbsent()
      }),
    ),
  )
})
