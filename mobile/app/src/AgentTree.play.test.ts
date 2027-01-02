import { readFileSync } from 'node:fs'
import { Locator } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import type { ChatView } from 'attn-phone-core/chat/chat'
import { homeQueueFoldApi, type DelegationRole, type QueueSession } from 'attn-phone-core/queue'
import { Effect } from 'effect'
import { linux, minutesAgo, personal, phone, role, session, testId, work, type World } from './world'

const platforms = ['android', 'ios'] as const

const roles = {
  builder: { name: 'Builder', builtin: 'builder', icon: null },
  lead: { name: 'Orchestrator', builtin: 'orchestrator', icon: null },
  tester: { name: 'iOS QA', builtin: null, icon: null },
} satisfies Record<string, DelegationRole>

const agent = (id: string, title: string, fields: Partial<QueueSession> = {}): QueueSession => ({
  ...session(id, title, 'working'),
  kind: 'chat',
  ...fields,
})

const waits = (of: QueueSession, minutes: number, priority = false): QueueSession => ({
  ...of,
  state: 'waiting',
  waitingSince: minutesAgo(minutes),
  turnOwed: true,
  needsYou: { since: minutesAgo(minutes), asks: [], settles: true, priority },
})

/** The order of a home where each place leads to the one below it, and the last to the first. */
const orderOf = (revision: number, ...ids: ReadonlyArray<string>) => ({
  revision,
  places: ids.map((session_id, index) => ({
    session_id,
    ...(ids.length > 1 ? { next: (index + 1) % ids.length } : {}),
  })),
})

const quiet: ChatView = {
  status: { _tag: 'Live' },
  state: { status: 'idle' },
  rows: [],
  older: { more: false, reading: false },
  unfolded: new Map(),
  waiting: { calls: [], known: true },
}

const connected = (w: World, ...pairings: ReadonlyArray<typeof personal>) =>
  Effect.andThen(
    w.online(...pairings),
    Effect.forEach(pairings, (pairing) => w.home(pairing).welcome(homeQueueFoldApi)),
  )

const queueRow: Locator.Locator = {
  description: 'a row of the queue',
  all: (root) => {
    const rows = new Set<unknown>([...testId('queue-place').all(root), ...testId('tree-agent').all(root)])
    return Locator.elements(root).filter((node) => rows.has(node))
  },
}

const inChat = (title: string) => Locator.inside(testId('chat-header'), Locator.text(title))

const expectRows = (w: World, locator: Locator.Locator, ...rows: ReadonlyArray<string>) =>
  Effect.map(w.texts(locator), (shown) => {
    assert.strictEqual(shown.length, rows.length, JSON.stringify(shown))
    rows.forEach((row, index) => assert.include(shown[index], row))
  })

const levels = (w: World, locator: Locator.Locator) =>
  Effect.map(w.all(locator), (rows) => {
    const starts = rows.map((row) => Number(row.props?.['paddingLeft']))
    const columns = [...new Set(starts)].toSorted((a, b) => a - b)
    return starts.map((start) => columns.indexOf(start))
  })

type Step = {
  readonly say: string
  readonly waiting: Readonly<Record<string, ReadonlyArray<string>>>
  readonly priority?: ReadonlyArray<string>
  readonly offline?: ReadonlyArray<string>
  readonly order: ReadonlyArray<string>
  readonly next: ReadonlyArray<string | null>
  /** Each row of the tree: its level, and the agent that waits or the agents of a run. */
  readonly rows: ReadonlyArray<readonly [number, string | ReadonlyArray<string>]>
}
type Case = {
  readonly case: string
  readonly agents: Readonly<Record<string, { readonly title: string; readonly started_by?: string }>>
  readonly pinned?: ReadonlyArray<string>
  readonly steps: ReadonlyArray<Step>
}

const { cases } = JSON.parse(
  readFileSync(
    new URL('../../../rust/attn-session-monitor/testdata/queue_order.json', import.meta.url),
    'utf8',
  ),
) as { readonly cases: ReadonlyArray<Case> }

const atHome = ({ agents, pinned }: Case, step: Step, revision: number, settled: string | null = null) => {
  const order = step.order.filter((id) => id !== settled)
  return {
    sessions: Object.entries(agents).map(([id, { title, started_by: startedBy = null }]) => {
      const since = id === settled ? undefined : step.waiting[id]?.toSorted()[0]
      const listed = agent(id, title, {
        startedBy,
        offline: step.offline?.includes(id) ?? false,
        chief: pinned?.includes(id) ?? false,
      })
      if (since === undefined) return listed
      const waiting = waits(listed, 0, step.priority?.includes(id))
      return {
        ...waiting,
        needsYou: { ...waiting.needsYou!, since: Date.parse(`2026-11-02T${since}:00Z`) },
      }
    }),
    order: {
      revision,
      places: order.map((id) => {
        const next = step.next[step.order.indexOf(id)]
        const at = order.indexOf(next ?? '')
        return { session_id: id, ...(at < 0 ? {} : { next: at }) }
      }),
    },
  }
}

describe.each(platforms)('the order of a home, on %s', (platform) => {
  it.effect.each(cases)('$case', (told) =>
    phone({ pairings: [personal], platform }, (w) =>
      Effect.gen(function* () {
        yield* connected(w, personal)
        const title = (id: string) => told.agents[id]!.title
        for (const [index, step] of told.steps.entries()) {
          const { sessions, order } = atHome(told, step, 2 * index + 1)
          yield* w.home(personal).ordered(sessions, order, true)
          const reached = step.order.filter((id) => !step.offline?.includes(id))
          yield* expectRows(w, testId('queue-place'), ...reached.map(title))

          const [first] = step.order
          if (first === undefined) continue
          yield* w.press(Locator.text(title(first)))
          yield* w.press(role('button', 'Settle'))
          const then = atHome(told, step, 2 * index + 2, first)
          yield* w.home(personal).ordered(then.sessions, then.order, true)
          yield* w.replyTo(w.home(personal).request('session_settle'), { event: 'session_settle_result' })
          const next = step.next[0] ?? null
          if (next !== null && !step.offline?.includes(next)) {
            yield* w.expect(inChat(title(next))).toExist()
            yield* w.press(role('button', 'Back'))
          }
          yield* w.expect(role('header', 'Queue')).toExist()
        }
      }),
    ),
  )
})

describe.each(platforms)('the runs of a home, on %s', (platform) => {
  it.effect.each(cases)('$case', (told) =>
    phone({ pairings: [personal], platform }, (w) =>
      Effect.gen(function* () {
        yield* connected(w, personal)
        const title = (id: string) => told.agents[id]!.title
        for (const [index, step] of told.steps.entries()) {
          const { sessions, order } = atHome(told, step, index + 1)
          yield* w.home(personal).ordered(sessions, order)
          const rows = step.rows.filter(([, who]) => typeof who !== 'string' || !step.offline?.includes(who))
          assert.deepStrictEqual(
            (yield* w.all(queueRow)).map((row) => row.props?.['testID'] === 'tree-agent'),
            rows.map(([, who]) => typeof who !== 'string'),
          )
          const shown = yield* w.texts(queueRow)
          assert.deepStrictEqual(
            shown.map((text) => text.includes('+')),
            rows.map(([, who]) => typeof who !== 'string' && who.length > 1),
          )
          rows.forEach(([, who], at) => {
            assert.include(shown[at], title(typeof who === 'string' ? who : who.at(-1)!))
            if (typeof who !== 'string' && who.length > 1) assert.include(shown[at], `+${who.length - 1}`)
          })
          assert.deepStrictEqual(
            yield* levels(w, queueRow),
            rows.map(([level]) => level - 1),
          )
        }
      }),
    ),
  )
})

describe.each(platforms)('settling an agent that is not the first, on %s', (platform) => {
  it.effect('opens the one that the home names next, before the one below', () =>
    phone({ pairings: [personal], platform }, (w) =>
      Effect.gen(function* () {
        yield* connected(w, personal)
        const all = [
          waits(agent('a', 'Write the menu'), 3),
          waits(agent('b', 'Order the flour', { startedBy: 'a' }), 2),
          waits(agent('c', 'Fix the oven'), 1),
        ]
        const order = {
          revision: 1,
          places: [
            { session_id: 'a', next: 1 },
            { session_id: 'b', next: 0 },
            { session_id: 'c', next: 0 },
          ],
        }
        yield* w.home(personal).ordered(all, order)
        yield* w.press(Locator.text('Order the flour'))
        yield* w.press(role('button', 'Settle'))
        yield* w.home(personal).ordered(
          all.map((each) => (each.id === 'b' ? agent('b', 'Order the flour', { startedBy: 'a' }) : each)),
          orderOf(2, 'a', 'c'),
        )
        yield* w.replyTo(w.home(personal).request('session_settle'), { event: 'session_settle_result' })
        yield* w.expect(inChat('Write the menu')).toExist()
      }),
    ),
  )
})

const lead = agent('lead', 'Plan the spring release', { delegationRole: roles.lead })
const checkout = agent('checkout', 'Test the checkout', {
  delegationRole: roles.builder,
  startedBy: 'lead',
})
const prices = agent('prices', 'Import the price list', {
  delegationRole: roles.tester,
  startedBy: 'gone',
  closedAbove: [{ id: 'gone', title: 'Plan the prices', delegationRole: null, startedBy: 'lead' }],
})
const index = agent('index', 'Index the search page')
const ada: QueueSession = {
  ...agent('ada', 'ada', { crewMember: 'ada', crewMemberName: 'Ada' }),
  chief: true,
}
const errand = agent('errand', 'Order the labels', { startedBy: 'ada' })

const shop = [lead, waits(checkout, 5), waits(prices, 2), waits(index, 4), ada, waits(errand, 1)]
const shopOrder = orderOf(1, 'checkout', 'prices', 'index', 'errand')

describe.each(platforms)('the queue as a tree, on %s', (platform) => {
  it.effect('shows the agents above each one that waits, and folds and expands with the home', () =>
    phone({ pairings: [personal], platform }, (w) =>
      Effect.gen(function* () {
        yield* connected(w, personal)
        yield* w.home(personal).ordered(shop, shopOrder)
        yield* expectRows(
          w,
          queueRow,
          'Plan the spring release',
          'Test the checkout',
          'Plan the prices',
          'Import the price list',
          'Index the search page',
          'Order the labels',
        )
        assert.deepStrictEqual(yield* levels(w, queueRow), [0, 1, 1, 2, 0, 0])
        assert.include((yield* w.texts(queueRow))[5], 'from Ada')
        assert.deepStrictEqual(yield* w.texts(role('header')), ['Queue', 'QUEUE · 4', 'CREW · 1'])
        yield* w.expect(Locator.text('4 waiting')).toExist()

        yield* w.press(role('button', 'Fold'))
        const fold = w.home(personal).request('queue_fold_set')
        assert.strictEqual(fold.command['fold'], true)
        yield* expectRows(w, testId('tree-agent'), 'Plan the spring release', 'Plan the prices')
        yield* w.replyTo(fold, { event: 'queue_fold_set_result' })
        yield* w.home(personal).ordered(shop, shopOrder, true)
        yield* expectRows(
          w,
          queueRow,
          'Test the checkout',
          'Import the price list',
          'Index the search page',
          'Order the labels',
        )
        assert.deepStrictEqual(yield* w.texts(role('header')), [
          'Queue',
          'QUEUE · 4',
          'CREW · 1',
          'WORKING · 1',
        ])

        yield* w.press(role('button', 'Expand'))
        yield* w.refuse(w.home(personal).request('queue_fold_set'), 'Mac is not connected')
        yield* w.expect(Locator.text('Could not expand: Mac is not connected')).toExist()
        yield* w.home(personal).ordered(shop, shopOrder, false)
        yield* expectRows(w, testId('tree-agent'), 'Plan the spring release', 'Plan the prices')
      }),
    ),
  )

  it.effect('opens a run in place, keeps it open while the queue changes, and closes it from any line', () =>
    phone({ pairings: [personal], platform }, (w) =>
      Effect.gen(function* () {
        yield* connected(w, personal)
        const plan = agent('plan', 'Plan the prices', { startedBy: 'lead', state: 'working' })
        const list = agent('list', 'Import the price list', {
          startedBy: 'gone',
          closedAbove: [
            { id: 'gone', title: 'Read the price list', delegationRole: null, startedBy: 'plan' },
          ],
        })
        const all = [lead, plan, waits(list, 5), waits(index, 4)]
        yield* w.home(personal).ordered(all, orderOf(1, 'list', 'index'))
        yield* expectRows(
          w,
          queueRow,
          'Read the price list',
          'Import the price list',
          'Index the search page',
        )
        const run = role('button', /Read the price list/)
        assert.deepStrictEqual(yield* w.prop(run, 'accessibilityState'), { expanded: false, selected: false })

        yield* w.press(run)
        const opened = ['Plan the spring release', 'Plan the prices', 'Read the price list']
        yield* expectRows(w, queueRow, ...opened, 'Import the price list', 'Index the search page')
        assert.deepStrictEqual(yield* levels(w, queueRow), [0, 0, 0, 1, 0])
        assert.match((yield* w.texts(queueRow))[1]!, /working$/)
        assert.match((yield* w.texts(queueRow))[2]!, /closed$/)
        assert.deepStrictEqual(yield* w.prop(run, 'accessibilityState'), { expanded: true, selected: false })
        assert.deepStrictEqual(yield* w.texts(role('header')), ['Queue', 'QUEUE · 2'])

        yield* w.home(personal).ordered(all, orderOf(2, 'index', 'list'))
        yield* expectRows(w, queueRow, 'Index the search page', ...opened, 'Import the price list')
        const round = waits(agent('round', 'Round the currencies', { startedBy: 'list' }), 3)
        yield* w
          .home(personal)
          .ordered([lead, plan, list, round, waits(index, 4)], orderOf(3, 'index', 'round'))
        yield* expectRows(
          w,
          queueRow,
          'Index the search page',
          ...opened,
          'Import the price list',
          'Round the currencies',
        )
        yield* w.press(role('button', /Plan the prices/))
        yield* expectRows(
          w,
          queueRow,
          'Index the search page',
          'Import the price list',
          'Round the currencies',
        )
        assert.deepStrictEqual(w.chats(), [])
      }),
    ),
  )

  it.effect('says on a row what the agent needs, and opens the chain of an agent without a role', () =>
    phone({ pairings: [personal], platform }, (w) =>
      Effect.gen(function* () {
        yield* connected(w, personal)
        const plan = waits(agent('plan', 'Plan the prices'), 5)
        const asks = {
          ...waits(checkout, 3),
          startedBy: 'plan',
          state: 'needs_approval' as const,
          host: 'build-box',
        }
        yield* w
          .home(personal)
          .ordered([plan, asks, waits(index, 1)], orderOf(1, 'plan', 'checkout', 'index'))
        const [first, second, third] = yield* w.texts(testId('queue-place'))
        assert.notInclude(first, 'needs approval')
        assert.include(second, 'needs approval')
        assert.include(second, 'build-box')
        assert.notInclude(second, 'Builder')
        assert.notInclude(third, 'needs approval')
        yield* w.expect(role('button', 'Show agent chain for Index the search page')).toBeAbsent()
        yield* w.press(role('button', 'Show agent chain for Plan the prices'))
        yield* expectRows(w, chainRow, 'Plan the prices', 'Test the checkout')
      }),
    ),
  )

  it.effect('opens the agent of a run of one', () =>
    phone({ pairings: [personal], platform }, (w) =>
      Effect.gen(function* () {
        yield* connected(w, personal)
        yield* w.home(personal).ordered(shop, shopOrder)
        yield* w.press(role('button', /Plan the spring release/))
        yield* w.expect(inChat('Plan the spring release')).toExist()
      }),
    ),
  )

  it.effect('keeps the profiles of two homes apart, also where their agents have one id', () =>
    phone({ pairings: [personal, work, linux], platform }, (w) =>
      Effect.gen(function* () {
        yield* connected(w, personal, work)
        yield* w.online(linux)
        yield* w
          .home(personal)
          .ordered([lead, waits(checkout, 5), waits(index, 2)], orderOf(1, 'index', 'checkout'))
        const other = [agent('lead', 'Plan the payroll'), waits({ ...checkout, title: 'Check the sums' }, 4)]
        yield* w.home(work).ordered(other, orderOf(1, 'checkout'))
        yield* w.home(linux).queue([waits(agent('checkout', 'Clean the disk'), 3)])
        const rows = [
          'Plan the payroll',
          'Check the sums',
          'Clean the disk',
          'Index the search page',
          'Plan the spring release',
          'Test the checkout',
        ]
        yield* expectRows(w, queueRow, ...rows)

        yield* w.press(role('button', 'Fold'))
        yield* expectRows(w, testId('fold-choice'), 'personal', 'work')
        yield* w.press(role('button', /^Fold the queue for .*work/))
        const fold = w.home(work).request('queue_fold_set')
        yield* w.replyTo(fold, { event: 'queue_fold_set_result' })
        yield* w.home(work).ordered(other, orderOf(1, 'checkout'), true)
        yield* expectRows(w, queueRow, ...rows.slice(1))

        yield* w.press(Locator.text('Check the sums'))
        assert.strictEqual(w.chats().at(-1)?.pairingId, work.id)
        yield* w.press(role('button', 'Settle'))
        assert.deepStrictEqual(
          w.sent('session_settle').map(({ pairingId }) => pairingId),
          [work.id],
        )
      }),
    ),
  )

  it.effect('takes a notification and a draft to the right one of two agents with one id', () =>
    phone({ pairings: [personal, work], platform }, (w) =>
      Effect.gen(function* () {
        yield* connected(w, personal, work)
        yield* w.home(personal).ordered([waits(checkout, 5)], orderOf(1, 'checkout'))
        yield* w
          .home(work)
          .ordered([waits({ ...checkout, title: 'Check the sums' }, 4)], orderOf(1, 'checkout'))
        const words = Locator.tag('input')
        const notified = (from: typeof personal) =>
          Effect.andThen(
            w.tap({
              homeId: from.homeId,
              profileId: from.profileId,
              sessionId: 'checkout',
              askId: '',
              call: '',
            }),
            w.showChat(quiet),
          )

        yield* notified(work)
        yield* w.expect(inChat('Check the sums')).toExist()
        yield* w.type(words, 'Add the taxes')
        yield* notified(personal)
        yield* w.expect(inChat('Test the checkout')).toExist()
        assert.strictEqual(yield* w.prop(words, 'value'), '')
        yield* notified(work)
        assert.strictEqual(yield* w.prop(words, 'value'), 'Add the taxes')
      }),
    ),
  )

  it.effect('shows a long queue whole and in the order of the home', () =>
    phone({ pairings: [personal], platform }, (w) =>
      Effect.gen(function* () {
        yield* connected(w, personal)
        const helpers = Array.from({ length: 120 }, (_, at) =>
          waits(agent(`h${at}`, `Helper ${at}.`, { startedBy: at % 2 === 0 ? 'lead' : null }), at),
        )
        const ids = [...helpers.keys()].map((at) => `h${(at * 7) % helpers.length}`)
        yield* w.home(personal).ordered([lead, ...helpers], orderOf(1, ...ids), true)
        yield* expectRows(w, queueRow, ...ids.map((id) => `Helper ${id.slice(1)}.`))
      }),
    ),
  )

  it.effect('keeps the newest order when an older one arrives late', () =>
    phone({ pairings: [personal], platform }, (w) =>
      Effect.gen(function* () {
        yield* connected(w, personal)
        const sessions = [waits(index, 4), waits(errand, 1)]
        yield* w.home(personal).ordered(sessions, orderOf(8, 'errand', 'index'))
        yield* w.home(personal).ordered(sessions, orderOf(7, 'index', 'errand'))
        yield* expectRows(w, queueRow, 'Order the labels', 'Index the search page')
        yield* w.home(personal).queue(sessions)
        yield* expectRows(w, queueRow, 'Index the search page', 'Order the labels')
        yield* w.expect(role('button', 'Fold')).toBeAbsent()
        yield* w.expect(testId('agent-chain')).toBeAbsent()
      }),
    ),
  )
})

const chainRow = Locator.inside(testId('agent-sheet'), testId('tree-agent'))
const nth = (locator: Locator.Locator, index: number): Locator.Locator => ({
  description: `${locator.description}, number ${index + 1}`,
  all: (root) => locator.all(root).slice(index, index + 1),
})
const chainOf = (title: string) => role('button', new RegExp(`Show agent chain for ${title}$`))

describe.each(platforms)('the chain of an agent, on %s', (platform) => {
  it.effect('opens from its role, leads to another agent, and comes back to the same place', () =>
    phone({ pairings: [personal], platform }, (w) =>
      Effect.gen(function* () {
        yield* connected(w, personal)
        yield* w.home(personal).ordered(shop, shopOrder, true)
        const covered = () => w.prop(testId('under-sheet'), 'importantForAccessibility')
        assert.strictEqual(yield* covered(), 'auto')
        yield* w.press(chainOf('Import the price list'))
        assert.strictEqual(yield* covered(), 'no-hide-descendants')
        yield* expectRows(
          w,
          chainRow,
          'Plan the spring release',
          'Plan the prices',
          'Import the price list',
          'Test the checkout',
        )
        assert.deepStrictEqual(yield* levels(w, chainRow), [0, 1, 2, 1])
        yield* w.press(Locator.inside(testId('agent-sheet'), Locator.text('Plan the spring release')))
        yield* w.expect(testId('agent-sheet')).toBeAbsent()
        assert.strictEqual(yield* covered(), 'auto')
        yield* w.expect(inChat('Plan the spring release')).toExist()
        yield* w.press(role('button', 'Back'))
        yield* w.expect(role('header', 'Queue')).toExist()
      }),
    ),
  )

  it.effect('opens from a row with a screen reader', () =>
    phone({ pairings: [personal], platform }, (w) =>
      Effect.gen(function* () {
        yield* connected(w, personal)
        yield* w.home(personal).ordered(shop, shopOrder)
        const row = role('button', /^(?!.*Show agent chain).*Test the checkout/)
        assert.deepStrictEqual(yield* w.prop(row, 'accessibilityActions'), [
          { name: 'chain', label: 'Show agent chain' },
        ])
        yield* w.fire(row, 'accessibilityAction', { actionName: 'chain' })
        yield* w.expect(chainRow).toExist()
      }),
    ),
  )

  it.effect(
    'gives a screen reader each agent as one button, and a way to copy the id of an unnamed one',
    () =>
      phone({ pairings: [personal], platform }, (w) =>
        Effect.gen(function* () {
          yield* connected(w, personal)
          const plan = waits(agent('3f2a91c4-0b7e-4d1a-9c55-2e8f6a7d1b30', ''), 5)
          const check = { ...waits(agent('check', 'Check the prices'), 3), startedBy: plan.id }
          yield* w.home(personal).ordered([plan, check], orderOf(1, plan.id, 'check'))
          const unnamed = nth(testId('queue-place'), 0)
          assert.isTrue(yield* w.prop(unnamed, 'accessible'))
          assert.deepStrictEqual(yield* w.prop(unnamed, 'accessibilityActions'), [
            { name: 'chain', label: 'Show agent chain' },
            { name: 'copy', label: 'Copy ag-7wn93h' },
          ])
          yield* w.fire(unnamed, 'accessibilityAction', { actionName: 'copy' })
          yield* w.expect(testId('agent-sheet')).toBeAbsent()
          yield* w.fire(unnamed, 'accessibilityAction', { actionName: 'chain' })
          const other = Locator.inside(chainRow, Locator.text('Check the prices'))
          yield* w.expect(other).toExist()
          assert.isTrue(yield* w.prop(nth(chainRow, 1), 'accessible'))
        }),
      ),
  )

  it.effect('closes one agent after a question, and resumes it', () =>
    phone({ pairings: [personal], platform }, (w) =>
      Effect.gen(function* () {
        yield* connected(w, personal)
        const home = w.home(personal)
        yield* home.ordered(shop, shopOrder)
        yield* w.press(Locator.text('Test the checkout'))
        yield* w.press(chainOf('Test the checkout'))
        yield* w.press(role('button', 'Close agent'))
        assert.deepStrictEqual(w.sent('session_close'), [])
        const words = testId('agent-sheet-words')
        yield* w.expect(Locator.inside(words, role('header', 'Close Test the checkout?'))).toExist()
        yield* w.expect(Locator.inside(words, role('button', 'Close'))).toBeAbsent()
        yield* w.expect(Locator.inside(words, role('button', 'Keep open'))).toBeAbsent()
        yield* w.press(role('button', 'Close'))
        const close = home.request('session_close')
        assert.strictEqual(close.command['session_id'], 'checkout')
        yield* w.replyTo(close, {
          event: 'session_close_result',
          error: 'This agent is already closed.',
        })
        yield* w.expect(Locator.text('Could not close: This agent is already closed.')).toExist()

        yield* w.press(role('button', 'Close'))
        const left = shop.filter(({ id }) => id !== 'checkout')
        yield* home.ordered(left, orderOf(2, 'prices', 'index', 'errand'))
        yield* w.replyTo(home.request('session_close'), { event: 'session_close_result' })
        yield* w.expect(testId('agent-sheet')).toBeAbsent()
        yield* w.replyTo(home.request('sessions_closed'), {
          event: 'sessions_closed_result',
          closed: ['checkout'],
        })
        yield* w.press(role('button', 'Resume'))
        yield* w.refuse(home.request('session_reopen'), 'The worktree is gone')
        yield* w.expect(Locator.text('Could not resume: The worktree is gone')).toExist()
        yield* w.press(role('button', 'Resume'))
        yield* w.replyTo(home.request('session_reopen'), { event: 'session_reopen_result' })
        yield* home.ordered([...left, checkout], orderOf(3, 'prices', 'index', 'errand'))
        yield* w.expect(inChat('Test the checkout')).toExist()
      }),
    ),
  )

  it.effect('asks the home once about an agent it lacks, and again after a reconnect', () =>
    phone({ pairings: [personal], platform }, (w) =>
      Effect.gen(function* () {
        yield* connected(w, personal)
        yield* w.home(personal).ordered(shop, shopOrder)
        yield* w.tap({
          homeId: personal.homeId,
          profileId: personal.profileId,
          sessionId: 'long-gone',
          askId: '',
          call: '',
        })
        const asked = () => w.sent('sessions_closed').length
        yield* w.refuse(w.home(personal).request('sessions_closed'), 'The disk is full')
        assert.strictEqual(asked(), 1)
        yield* w.online(personal)
        yield* w.home(personal).welcome(homeQueueFoldApi)
        yield* w.home(personal).ordered(shop, shopOrder)
        assert.strictEqual(asked(), 2)
        yield* w.replyTo(w.home(personal).request('sessions_closed'), {
          event: 'sessions_closed_result',
          closed: [],
        })
        yield* w.expect(Locator.text('This session is gone.')).toExist()
        yield* w.expect(role('button', 'Resume')).toBeAbsent()
      }),
    ),
  )
})
