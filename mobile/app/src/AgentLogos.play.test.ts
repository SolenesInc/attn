import { Locator } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import type { ChatRow } from 'attn-phone-core/chat/rows'
import type { Pairing } from 'attn-phone-core/pairing'
import type { QueueSession } from 'attn-phone-core/queue'
import { Effect } from 'effect'
import { chatIcons } from './chatIcons.generated'
import { linux, minutesAgo, now, personal, phone, role, session, testId, type World } from './world'

const claudeHash = 'a1b2c3d4e5f60001'
const codexHash = 'a1b2c3d4e5f60002'
const antigravityHash = 'a1b2c3d4e5f60003'
const botOnlyHash = 'a1b2c3d4e5f60099'
const tinyPngBase64 =
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII='
const tinyPngDataUri = `data:image/png;base64,${tinyPngBase64}`

const chatSession = (
  id: string,
  title: string,
  state: QueueSession['state'],
  extra: Partial<QueueSession> = {},
): QueueSession => ({
  ...session(id, title, state, state === 'waiting' || state === 'needs_approval' ? minutesAgo(5) : null),
  kind: 'chat',
  agent: 'claude',
  agentName: 'Claude Code',
  agentLogo: claudeHash,
  ...extra,
})

const markInRow = (title: string, label: string): Locator.Locator => ({
  description: `${title} mark ${label}`,
  all: (root) =>
    testId('queue-entry')
      .all(root)
      .filter((row) => Locator.text(title).all(row).length > 0)
      .flatMap((row) => Locator.elements(row).filter((el) => el.props?.['accessibilityLabel'] === label)),
})

const imageIn = (locator: Locator.Locator): Locator.Locator => ({
  description: `image inside ${locator.description}`,
  all: (root) =>
    locator.all(root).flatMap((node) =>
      Locator.elements(node).filter((el) => {
        const source = el.props?.['source'] as { readonly uri?: string } | undefined
        return typeof source?.uri === 'string'
      }),
    ),
})

const imageUri = (w: World, locator: Locator.Locator) =>
  Effect.map(w.prop(imageIn(locator), 'source'), (source) => (source as { readonly uri?: string })?.uri)

const answerLogo = (
  w: World,
  pairing: Pairing,
  hash: string,
  reply: { readonly png_base64?: string; readonly error?: string },
) =>
  Effect.gen(function* () {
    const req = w.home(pairing).request('harness_logo')
    assert.strictEqual(req.command['hash'], hash)
    yield* w.replyTo(req, { event: 'harness_logo_result', hash, ...reply })
  })

describe('agent logos on the phone', () => {
  it.effect(
    'deduplicates 50 chats into one request per hash, keeps mark size stable, and holds data URIs in memory',
    () =>
      phone({ pairings: [personal] }, (w) =>
        Effect.gen(function* () {
          yield* w.home(personal).welcome(59)
          const fifty: ReadonlyArray<QueueSession> = Array.from({ length: 50 }, (_, index) =>
            chatSession(
              `c-${index}`,
              `Chat ${String(index).padStart(2, '0')}`,
              index % 2 === 0 ? 'waiting' : 'working',
              index % 2 === 0
                ? { agent: 'claude', agentName: 'Claude Code', agentLogo: claudeHash }
                : { agent: 'codex', agentName: 'Codex', agentLogo: codexHash },
            ),
          )
          yield* w
            .home(personal)
            .sessions([
              ...fifty,
              chatSession('c-bad-hash', 'Bad hash chat', 'idle', { agentLogo: '../evil' }),
            ])
          yield* w.home(personal).sessions(fifty)

          assert.deepStrictEqual(
            w.sent('harness_logo').map(({ command }) => command['hash']),
            [claudeHash, codexHash],
          )

          const chat0Mark = markInRow('Chat 00', 'Waiting')
          assert.strictEqual(yield* imageUri(w, chat0Mark), chatIcons.agent.uri)
          const beforeWidth = yield* w.prop(chat0Mark, 'width')
          const beforeHeight = yield* w.prop(chat0Mark, 'height')
          assert.strictEqual(beforeWidth, 24)
          assert.strictEqual(beforeHeight, 24)

          yield* answerLogo(w, personal, claudeHash, { png_base64: tinyPngBase64 })
          yield* answerLogo(w, personal, codexHash, { png_base64: tinyPngBase64 })

          assert.strictEqual(yield* imageUri(w, chat0Mark), tinyPngDataUri)
          assert.strictEqual(yield* w.prop(chat0Mark, 'width'), beforeWidth)
          assert.strictEqual(yield* w.prop(chat0Mark, 'height'), beforeHeight)
          assert.strictEqual(yield* imageUri(w, markInRow('Chat 01', 'Working')), tinyPngDataUri)
          assert.strictEqual(w.sent('harness_logo').length, 2)
        }),
      ),
  )

  it.effect(
    'isolates failures and reconnects per pairing, hands off mid-fetch drops, and ignores stale failures',
    () =>
      phone({ pairings: [personal, linux] }, (w) =>
        Effect.gen(function* () {
          yield* w.home(personal).welcome(58)
          yield* w
            .home(personal)
            .sessions([chatSession('c-old', 'Old home', 'idle', { agentLogo: null, failure: 'no_credit' })])
          assert.strictEqual(w.sent('harness_logo').length, 0)
          assert.strictEqual(yield* imageUri(w, markInRow('Old home', 'Failed')), chatIcons.agent.uri)

          yield* w.home(personal).welcome(59)
          yield* w.home(linux).welcome(59)
          yield* w.home(personal).sessions([chatSession('p-1', 'Mac Claude', 'waiting')])
          yield* w.home(linux).sessions([chatSession('l-1', 'Linux Claude', 'idle')])
          assert.strictEqual(w.sent('harness_logo').length, 2)

          const staleOnPersonal = w.home(personal).request('harness_logo')
          yield* w.home(personal).offline()
          yield* w.refuse(staleOnPersonal, 'dropped')
          yield* answerLogo(w, linux, claudeHash, { png_base64: tinyPngBase64 })
          assert.strictEqual(yield* imageUri(w, markInRow('Linux Claude', 'Idle')), tinyPngDataUri)

          yield* w.home(personal).welcome(59)
          const refusedChat = chatSession('p-bad', 'Refused chat', 'idle', { agentLogo: codexHash })
          yield* w.home(personal).sessions([refusedChat])
          yield* answerLogo(w, personal, codexHash, { error: 'no harness has logo' })
          yield* w.home(linux).welcome(59)
          yield* w.home(personal).sessions([refusedChat])
          assert.strictEqual(w.sent('harness_logo').length, 3)

          const retryChat = chatSession('p-retry', 'Retry chat', 'idle', { agentLogo: antigravityHash })
          yield* w.home(personal).sessions([retryChat])
          const firstTry = w.home(personal).request('harness_logo')
          yield* w.home(personal).welcome(59)
          yield* w.home(personal).sessions([retryChat])
          const secondTry = w.home(personal).request('harness_logo')
          yield* w.refuse(firstTry, 'stale connection')
          yield* w.replyTo(secondTry, {
            event: 'harness_logo_result',
            hash: antigravityHash,
            png_base64: tinyPngBase64,
          })
          assert.strictEqual(yield* imageUri(w, markInRow('Retry chat', 'Idle')), tinyPngDataUri)
        }),
      ),
  )

  it.effect(
    'marks every chat state, header, and live/closed mention with logos while keeping bots as dots',
    () =>
      phone(
        {
          pairings: [personal],
          cachedLogos: {
            [claudeHash]: `data:image/png;base64,Y2xhdWRl`,
            [codexHash]: `data:image/png;base64,Y29kZXg=`,
          },
        },
        (w) =>
          Effect.gen(function* () {
            yield* w.home(personal).welcome(59)
            const failedId = '11111111-1111-4111-8111-111111111111'
            const closedWithLogoId = '22222222-2222-4222-8222-222222222222'
            const closedGoneHarnessId = '33333333-3333-4333-8333-333333333333'
            const initialSessions: ReadonlyArray<QueueSession> = [
              chatSession(failedId, 'Failed chat', 'idle', { failure: 'rate_limited' }),
              chatSession('c-wait', 'Waiting chat', 'waiting'),
              chatSession('c-approve', 'Approval chat', 'needs_approval'),
              chatSession('c-work', 'Working chat', 'working', {
                agent: 'codex',
                agentName: 'Codex',
                agentLogo: codexHash,
              }),
              chatSession('c-idle', 'Idle chat', 'idle'),
              chatSession('c-off', 'Offline chat', 'idle', { offline: true }),
              chatSession('b-chat', 'Ledger', 'waiting', {
                bot: 'b-ledger',
                agentLogo: botOnlyHash,
                failure: 'no_credit',
              }),
            ]
            yield* w.home(personal).sessions(initialSessions)

            assert.strictEqual(w.sent('harness_logo').length, 0)

            const claudeUri = 'data:image/png;base64,Y2xhdWRl'
            const codexUri = 'data:image/png;base64,Y29kZXg='
            for (const [title, label, uri] of [
              ['Failed chat', 'Failed', claudeUri],
              ['Waiting chat', 'Waiting', claudeUri],
              ['Approval chat', 'Needs approval', claudeUri],
              ['Working chat', 'Working', codexUri],
              ['Idle chat', 'Idle', claudeUri],
              ['Offline chat', 'Offline', claudeUri],
            ] as const) {
              assert.strictEqual(yield* imageUri(w, markInRow(title, label)), uri, `${title} (${label})`)
            }

            const botFailedDot = Locator.inside(testId('bot-entry'), testId('state-mark-failed'))
            yield* w.expect(botFailedDot).toExist()
            yield* w.expect(imageIn(botFailedDot)).toBeAbsent()

            yield* w.press(Locator.text('Failed chat'))
            const headerMark = Locator.inside(testId('chat-header'), testId('state-mark-failed'))
            assert.strictEqual(yield* imageUri(w, headerMark), claudeUri)

            const rows: ReadonlyArray<ChatRow> = [
              { _tag: 'user', id: 'u1', entry: 1, at: now, text: 'Check mentions' },
              {
                _tag: 'assistant',
                id: 'a1',
                text: `See [Failed](attn://session/${failedId}), [Closed](attn://session/${closedWithLogoId}), [Gone](attn://session/${closedGoneHarnessId}), and [Ledger](attn://bot/b-ledger).`,
              },
              { _tag: 'turn', id: 't1', entry: 1, at: now, ms: 1_000 },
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
            yield* w.replyTo(w.home(personal).request('sessions_closed'), {
              event: 'sessions_closed_result',
              closed: [closedWithLogoId, closedGoneHarnessId],
              logos: [{ id: closedWithLogoId, agent_logo: antigravityHash }],
            })
            const droppedClosedLogo = w.home(personal).request('harness_logo')
            yield* w.home(personal).offline()
            yield* w.refuse(droppedClosedLogo, 'dropped')
            yield* w.home(personal).welcome(59)
            yield* w.home(personal).sessions(initialSessions)
            yield* w.replyTo(w.home(personal).request('sessions_closed'), {
              event: 'sessions_closed_result',
              closed: [closedWithLogoId],
              logos: [{ id: closedWithLogoId, agent_logo: antigravityHash }],
            })
            yield* answerLogo(w, personal, antigravityHash, { png_base64: tinyPngBase64 })

            assert.strictEqual(yield* imageUri(w, role('link', 'Failed')), claudeUri)
            assert.strictEqual(yield* imageUri(w, role('link', 'Closed')), tinyPngDataUri)
            assert.strictEqual(yield* imageUri(w, role('link', 'Gone')), chatIcons.agent.uri)
            yield* w.expect(role('link', 'Ledger')).toExist()
            yield* w.expect(imageIn(role('link', 'Ledger'))).toBeAbsent()
          }),
      ),
  )
})
