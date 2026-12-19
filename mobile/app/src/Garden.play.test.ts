import { Locator, TestHost } from '@effect/ui/testing'
import { assert, describe, it } from '@effect/vitest'
import { sha256 } from '@noble/hashes/sha2.js'
import { bytesToHex } from '@noble/hashes/utils.js'
import type { PhoneAsk } from 'attn-phone-core/asks/ask'
import { toBase64 } from 'attn-phone-core/bytes'
import type { GardenSeed, SeedDetail } from 'attn-phone-core/garden/seed'
import { endedWaitShownMs, type SeedWait } from 'attn-phone-core/garden/wait'
import type { Pairing } from 'attn-phone-core/pairing'
import type { QueueSession } from 'attn-phone-core/queue'
import { Effect } from 'effect'
import { TestClock } from 'effect/testing'
import { minutesAgo, now, nth, personal, phone, role, session, testId, textbox, type World } from './world'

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
const personalGarden = [finished, shelved, loose, moving, reading, plot]

const plotDetail: SeedDetail = {
  seed: plot,
  body: '# Plan\n\nThe phone reads the **Garden**.',
  bodyTooLarge: null,
  bodyDocJson: null,
  bodyDocSha256: null,
  bodyDocTooLarge: null,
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
  bodyDocJson: null,
  bodyDocSha256: null,
  bodyDocTooLarge: null,
  checks: [{ id: 'C2', text: 'Reads a plot', state: 'open', from: 's-plot' }],
  children: [],
  log: [],
  logTotal: 0,
}

const online = (w: World, pairing: Pairing, api: number, seeds: ReadonlyArray<GardenSeed> = []) =>
  Effect.gen(function* () {
    yield* w.home(pairing).welcome(api)
    yield* w.home(pairing).sessions([])
    yield* w.home(pairing).garden(seeds)
  })

const inGarden = <E>(
  seeds: ReadonlyArray<GardenSeed>,
  body: (w: World) => Effect.Effect<void, E, TestHost.TestHost>,
) =>
  phone({ pairings: [personal] }, (w) =>
    Effect.gen(function* () {
      yield* online(w, personal, 6, seeds)
      yield* w.press(role('tab', 'Garden'))
      yield* body(w)
    }),
  )

const seedGets = (w: World, seedId: string) =>
  w.sent('seed_get').filter(({ command }) => command['seed_id'] === seedId).length

const loadSeed = (w: World, detail: SeedDetail) =>
  w.seedDetail(
    w.home(personal).request('seed_get', (command) => command['seed_id'] === detail.seed.id),
    detail,
  )

const seedResult = (w: World, cmd: string, seedId: string, error?: string) =>
  w.replyTo(
    w.home(personal).request(cmd, (command) => command['seed_id'] === seedId),
    { event: 'seed_result', seed_id: seedId, ...(error === undefined ? {} : { error }) },
  )

const seedRows = (w: World) => w.texts(testId('seed-entry'))

const sentCommands = (w: World, cmd: string) => w.sent(cmd).map(({ command }) => command)

describe('the Garden on the phone', () => {
  it.effect('lists plots with their progress, then what grows, is ready, waits and is parked', () =>
    inGarden(personalGarden, (w) =>
      Effect.gen(function* () {
        for (const heading of [
          'Plots · 1',
          'Growing · 1',
          'Ready · 1',
          'Blocked · 1',
          'Parked · 1',
          'Closed today · 1',
        ])
          yield* w.expect(role('header', heading.toUpperCase())).toExist()
        const rows = yield* seedRows(w)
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
    ),
  )

  it.effect('opens a garden of hundreds of seeds with a screenful of rows', () =>
    inGarden(
      Array.from({ length: 600 }, (_, i) => seed(`s-ready-${i}`, `Ready ${i}`)),
      (w) =>
        Effect.gen(function* () {
          const shown = (yield* seedRows(w)).length
          assert.isAbove(shown, 0)
          assert.isAtMost(shown, 40)
          yield* w.expect(role('header', 'READY · 600')).toExist()
          yield* w.expect(Locator.text('Ready 0')).toExist()
        }),
    ),
  )

  it.effect('reads a plot, opens its child, adds a note, and parks the child with a reason', () =>
    inGarden(personalGarden, (w) =>
      Effect.gen(function* () {
        yield* w.press(nth(testId('seed-entry'), 0))
        yield* loadSeed(w, plotDetail)
        yield* w.expect(role('header', 'Plan')).toExist()
        yield* w.expect(role('button', '‹ Garden')).toExist()
        yield* w.expect(role('header', 'SEEDS · 3')).toExist()
        yield* w.expect(Locator.text('Proved it')).toExist()
        yield* w.expect(Locator.text('Start with reading.')).toExist()
        yield* w.press(role('button', 'Read seeds'))
        yield* loadSeed(w, readingDetail)
        yield* w.expect(role('button', '‹ Ship the phone')).toExist()
        yield* w
          .expect(Locator.text('growing · tended by phone-builder · Mac · personal', { exact: true }))
          .toExist()

        yield* w.type(textbox('Note'), 'Checked from the phone.')
        yield* w.press(testId('note-send'))
        assert.deepStrictEqual(sentCommands(w, 'seed_note'), [
          { cmd: 'seed_note', seed_id: 's-read', body: 'Checked from the phone.' },
        ])
        yield* seedResult(w, 'seed_note', 's-read')
        yield* loadSeed(w, {
          ...readingDetail,
          log: [
            { id: 'n2', kind: 'note', body: 'Checked from the phone.', author: 'the user', createdAt: now },
          ],
          logTotal: 1,
        })
        assert.strictEqual(yield* w.prop(textbox('Note'), 'value'), '')
        yield* w.expect(testId('log-entry')).toHaveCount(1)

        yield* w.press(role('button', 'Park'))
        yield* w.expect(Locator.text('phone-builder tends this seed; park moves it anyway.')).toExist()
        assert.deepStrictEqual((yield* w.all(testId('move-confirm')))[0]?.props?.['accessibilityState'], {
          disabled: true,
        })
        yield* w.type(textbox('What are you leaving it at?'), 'Waiting on the build.')
        yield* w.press(testId('move-confirm'))
        assert.deepStrictEqual(sentCommands(w, 'seed_move'), [
          { cmd: 'seed_move', seed_id: 's-read', verb: 'park', text: 'Waiting on the build.' },
        ])
        yield* seedResult(w, 'seed_move', 's-read')
        yield* loadSeed(w, {
          ...readingDetail,
          seed: { ...reading, status: 'parked', claimed: false, tender: null },
        })
        yield* w.expect(Locator.text('parked · Mac · personal', { exact: true })).toExist()
        yield* w.expect(role('button', 'Replant')).toExist()

        yield* w.press(role('button', '‹ Ship the phone'))
        yield* w.press(role('button', '‹ Garden'))
        yield* w.expect(role('header', 'PLOTS · 1')).toExist()
      }),
    ),
  )

  it.effect('keeps a move’s reason and shows why the home refused it', () =>
    inGarden(personalGarden, (w) =>
      Effect.gen(function* () {
        yield* w.press(role('button', 'Tidy the docs'))
        yield* loadSeed(w, { ...readingDetail, seed: loose })
        yield* w.press(role('button', 'Harvest'))
        yield* w.type(textbox('What got done?'), 'Docs are tidy.')
        yield* w.press(testId('move-confirm'))
        assert.deepStrictEqual(sentCommands(w, 'seed_move'), [
          { cmd: 'seed_move', seed_id: 's-loose', verb: 'harvest', text: 'Docs are tidy.' },
        ])
        yield* seedResult(w, 'seed_move', 's-loose', 's-loose is part of an open plot')
        yield* w.expect(Locator.text('Not moved: s-loose is part of an open plot')).toExist()
        assert.strictEqual(yield* w.prop(textbox('What got done?'), 'value'), 'Docs are tidy.')
      }),
    ),
  )

  it.effect('renders the diagram in an open seed, and stops wanting it once the seed is left', () =>
    inGarden([reading], (w) =>
      Effect.gen(function* () {
        const drawn = { ...readingDetail, body: 'The flow:\n\n```mermaid\ngraph TD\n  A-->B\n```' }
        yield* w.press(role('button', 'Read seeds'))
        yield* loadSeed(w, drawn)
        assert.strictEqual((yield* w.all(testId('diagram-renderer'))).length, 1)
        yield* w.fire(testId('diagram-renderer'), 'message', {
          data: JSON.stringify({ svg: '<svg viewBox="0 0 120 60" data-diagram="1"></svg>' }),
        })
        yield* w.expect(testId('ask-diagram')).toExist()
        yield* w.expect(testId('diagram-renderer')).toBeAbsent()
        yield* w.press(role('button', '‹ Garden'))

        const other = { ...drawn, body: 'Another:\n\n```mermaid\ngraph LR\n  C-->D\n```' }
        yield* w.press(role('button', 'Read seeds'))
        yield* loadSeed(w, other)
        yield* w.expect(testId('diagram-renderer')).toExist()
        yield* w.press(role('button', '‹ Garden'))
        yield* w.expect(testId('diagram-renderer')).toBeAbsent()
      }),
    ),
  )

  it.effect('rereads the open seed when the home says it changed', () =>
    inGarden([reading], (w) =>
      Effect.gen(function* () {
        yield* w.press(role('button', 'Read seeds'))
        yield* loadSeed(w, readingDetail)
        yield* w.home(personal).garden([reading])
        assert.strictEqual(seedGets(w, 's-read'), 1)
        yield* w.home(personal).garden([{ ...reading, status: 'parked' }])
        yield* loadSeed(w, readingDetail)
        yield* w.home(personal).garden([])
        yield* loadSeed(w, readingDetail)
        assert.strictEqual(seedGets(w, 's-read'), 3)
      }),
    ),
  )

  it.effect('does not call a Garden it has not received empty', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* w.press(role('tab', 'Garden'))
        yield* w.expect(Locator.text('Connecting to Mac · personal…')).toExist()
        yield* w.expect(Locator.text('Nothing is planted.')).toBeAbsent()
        yield* w.home(personal).offline()
        yield* w.expect(Locator.text('Mac · personal is offline.')).toExist()
        yield* w.expect(Locator.text('Nothing is planted.')).toBeAbsent()
        yield* w.home(personal).welcome(6)
        yield* w.expect(Locator.text('Loading the Garden from Mac · personal…')).toExist()
        yield* w.home(personal).garden([])
        yield* w.expect(Locator.text('Loading the Garden from Mac · personal…')).toBeAbsent()
        yield* w.expect(Locator.text('Nothing is planted.')).toExist()
      }),
    ),
  )

  it.effect('marks the seeds of a home that went away until it sends its Garden again', () => {
    const box: Pairing = {
      ...personal,
      id: 'box/p-work',
      homeId: 'box',
      homeName: 'Box',
      profileId: 'p-work',
      profileName: 'work',
    }
    return phone({ pairings: [personal, box] }, (w) =>
      Effect.gen(function* () {
        const away = 'Mac · personal is offline. Its seeds are as of the last connection.'
        yield* online(w, personal, 6, personalGarden)
        yield* online(w, box, 6, [seed('s-box', 'Review box')])
        yield* w.press(role('tab', 'Garden'))
        yield* w.home(personal).offline()
        yield* w.expect(Locator.text(away)).toExist()
        const rows = yield* seedRows(w)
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
        yield* w.home(personal).welcome(6)
        yield* w.home(personal).garden([{ ...reading, status: 'parked' }])
        yield* w.expect(Locator.text(away)).toBeAbsent()
        const back = yield* seedRows(w)
        assert.strictEqual(back.length, 2)
        assert.notInclude(back.join('\n'), 'offline')
        assert.include(
          back.find((row) => row.includes('Read seeds')),
          'parked',
        )
      }),
    )
  })

  it.effect('shows an agent’s new handoff and edited plan on an open seed, live and after a reconnect', () =>
    inGarden(personalGarden, (w) =>
      Effect.gen(function* () {
        const handoff = {
          id: 'n3',
          kind: 'handoff',
          body: 'Handing off: read the new plan.',
          author: 'phone-builder',
          createdAt: now,
        }
        yield* w.press(role('button', 'Read seeds'))
        yield* loadSeed(w, readingDetail)
        yield* w.expect(Locator.text('List and read.')).toExist()
        yield* w.home(personal).seedChanged('s-read')
        yield* loadSeed(w, { ...readingDetail, log: [handoff], logTotal: 1 })
        yield* w.expect(Locator.text('Handing off: read the new plan.')).toExist()
        w.device.setAppState('background')
        w.device.setAppState('active')
        yield* w.home(personal).welcome(7)
        yield* loadSeed(w, { ...readingDetail, body: 'Read seeds, then plots.', log: [handoff], logTotal: 1 })
        yield* w.expect(Locator.text('Read seeds, then plots.')).toExist()
        yield* w.expect(Locator.text('List and read.')).toBeAbsent()
      }),
    ),
  )

  it.effect('leaves a seed the phone does not show alone when it changes', () =>
    inGarden([reading, loose], (w) =>
      Effect.gen(function* () {
        yield* w.press(role('button', 'Read seeds'))
        yield* loadSeed(w, readingDetail)
        yield* w.home(personal).seedChanged('s-loose')
        assert.strictEqual(seedGets(w, 's-loose'), 0)
        assert.strictEqual(seedGets(w, 's-read'), 1)
        yield* w.press(role('tab', 'Garden'))
        yield* w.home(personal).seedChanged('s-read')
        assert.strictEqual(seedGets(w, 's-read'), 1)
        assert.deepStrictEqual(w.pending(), [])
      }),
    ),
  )

  it.effect('says which home is too old to show the Garden', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* online(w, personal, 5)
        yield* w.press(role('tab', 'Garden'))
        yield* w
          .expect(
            Locator.text(
              'attn on Mac · personal is too old to show the Garden. Update it to the latest attn.',
            ),
          )
          .toExist()
      }),
    ),
  )

  it.effect('streams an oversized seed body in sha256-pinned chunks and renders it', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* online(w, personal, 25, [reading])
        yield* w.press(role('tab', 'Garden'))
        yield* w.press(role('button', 'Read seeds'))

        const chunkBytes = 40 << 10
        const header = '# Huge plan\n\n'
        const filler = 'a'.repeat(chunkBytes - header.length - 1)
        const boundaryLine = '日本語🚀 boundary intact'
        const body = `${header}${filler}${boundaryLine}\n\n${'tail '.repeat(6000)}\nFinal line on screen.`
        const bytes = new TextEncoder().encode(body)
        assert.isAbove(bytes.length, 65_514)
        assert.strictEqual(bytes[chunkBytes]! & 0xc0, 0x80)
        const sha = bytesToHex(sha256(bytes))

        yield* w.seedDetail(
          w.home(personal).request('seed_get', (command) => command['seed_id'] === reading.id),
          { ...readingDetail, body: '', bodyTooLarge: { bytes: bytes.length, limit: 65_514 } },
          { bodySha256: sha },
        )

        for (let offset = 0; offset < bytes.length; offset += chunkBytes) {
          const req = w
            .home(personal)
            .request(
              'seed_body_get',
              (command) =>
                command['seed_id'] === reading.id &&
                command['offset'] === offset &&
                command['body_sha256'] === sha,
            )
          yield* w.replyTo(req, {
            event: 'seed_body_chunk',
            seed_id: reading.id,
            offset,
            size: bytes.length,
            body_sha256: sha,
            data_base64: toBase64(bytes.subarray(offset, Math.min(bytes.length, offset + chunkBytes))),
          })
        }

        yield* w.expect(role('header', 'Huge plan')).toExist()
        yield* w.expect(Locator.text('Final line on screen.')).toExist()
        const rendered = (yield* w.texts(Locator.text('boundary intact'))).join('\n')
        assert.include(rendered, boundaryLine)
        assert.notInclude(rendered, '\uFFFD')
      }),
    ),
  )

  it.effect('restarts a chunked seed body cleanly when the home reports a sha256 mismatch', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* online(w, personal, 25, [reading, loose])
        yield* w.press(role('tab', 'Garden'))
        yield* w.press(role('button', 'Read seeds'))

        const firstBytes = new TextEncoder().encode(`# Draft\n\n${'old '.repeat(20_000)}`)
        const firstSha = bytesToHex(sha256(firstBytes))
        const updatedBody = '# Updated plan\n\nReplaced mid-transfer.'
        const updatedBytes = new TextEncoder().encode(updatedBody)
        const updatedSha = bytesToHex(sha256(updatedBytes))
        const chunkBytes = 40 << 10

        yield* w.seedDetail(
          w.home(personal).request('seed_get', (command) => command['seed_id'] === reading.id),
          { ...readingDetail, body: '', bodyTooLarge: { bytes: firstBytes.length, limit: 65_514 } },
          { bodySha256: firstSha },
        )

        yield* w.replyTo(
          w
            .home(personal)
            .request(
              'seed_body_get',
              (command) => command['offset'] === 0 && command['body_sha256'] === firstSha,
            ),
          {
            event: 'seed_body_chunk',
            seed_id: reading.id,
            offset: 0,
            size: firstBytes.length,
            body_sha256: firstSha,
            data_base64: toBase64(firstBytes.subarray(0, chunkBytes)),
          },
        )

        for (let offset = chunkBytes; offset < firstBytes.length; offset += chunkBytes) {
          yield* w.replyTo(
            w
              .home(personal)
              .request(
                'seed_body_get',
                (command) => command['offset'] === offset && command['body_sha256'] === firstSha,
              ),
            {
              event: 'seed_body_mismatch',
              seed_id: reading.id,
              body_sha256: updatedSha,
              size: updatedBytes.length,
            },
          )
        }

        yield* w.replyTo(
          w
            .home(personal)
            .request(
              'seed_body_get',
              (command) => command['offset'] === 0 && command['body_sha256'] === updatedSha,
            ),
          {
            event: 'seed_body_chunk',
            seed_id: reading.id,
            offset: 0,
            size: updatedBytes.length,
            body_sha256: updatedSha,
            data_base64: toBase64(updatedBytes),
          },
        )

        yield* w.expect(role('header', 'Updated plan')).toExist()
        yield* w.expect(Locator.text('Replaced mid-transfer.')).toExist()

        yield* w.press(role('button', '‹ Garden'))
        yield* w.press(role('button', 'Tidy the docs'))
        const emptySha = bytesToHex(sha256(new Uint8Array()))
        yield* w.seedDetail(
          w.home(personal).request('seed_get', (command) => command['seed_id'] === loose.id),
          { ...readingDetail, seed: loose, body: '', bodyTooLarge: { bytes: 80_000, limit: 65_514 } },
          { bodySha256: firstSha },
        )
        yield* w.replyTo(
          w
            .home(personal)
            .request(
              'seed_body_get',
              (command) => command['seed_id'] === loose.id && command['offset'] === 0,
            ),
          {
            event: 'seed_body_mismatch',
            seed_id: loose.id,
            body_sha256: emptySha,
            size: 0,
          },
        )
        yield* w.expect(Locator.text('Read it on your computer.')).toBeAbsent()
        assert.strictEqual(
          sentCommands(w, 'seed_body_get').filter((command) => command['seed_id'] === loose.id).length,
          1,
        )
      }),
    ),
  )

  it.effect('shows an error when a chunked seed body is too large, damaged, refused, or keeps changing', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* online(w, personal, 25, [reading])
        yield* w.press(role('tab', 'Garden'))
        yield* w.press(role('button', 'Read seeds'))

        const expectedBytes = new TextEncoder().encode('expected content')
        const expectedSha = bytesToHex(sha256(expectedBytes))

        yield* w.seedDetail(
          w.home(personal).request('seed_get', (command) => command['seed_id'] === reading.id),
          { ...readingDetail, body: '', bodyTooLarge: { bytes: (4 << 20) + 1, limit: 65_514 } },
          { bodySha256: expectedSha },
        )
        yield* w
          .expect(
            Locator.text(
              "This seed's body holds 4.0 MiB, and the phone shows at most 4.0 MiB. Read it on your computer.",
            ),
          )
          .toExist()
        yield* w.expect(role('button', 'Try again')).toExist()
        assert.deepStrictEqual(sentCommands(w, 'seed_body_get'), [])

        yield* w.press(role('button', 'Try again'))
        yield* w.seedDetail(
          w.home(personal).request('seed_get', (command) => command['seed_id'] === reading.id),
          { ...readingDetail, body: '', bodyTooLarge: { bytes: expectedBytes.length, limit: 65_514 } },
          { bodySha256: expectedSha },
        )
        yield* w.replyTo(w.home(personal).request('seed_body_get'), {
          event: 'seed_body_chunk',
          seed_id: reading.id,
          offset: 0,
          size: expectedBytes.length,
          body_sha256: expectedSha,
          data_base64: toBase64(new TextEncoder().encode('corrupted bytes!')),
        })
        yield* w
          .expect(Locator.text('The seed body arrived damaged: its bytes do not match what the home sent.'))
          .toExist()

        yield* w.press(role('button', 'Try again'))
        yield* w.seedDetail(
          w.home(personal).request('seed_get', (command) => command['seed_id'] === reading.id),
          { ...readingDetail, body: '', bodyTooLarge: { bytes: 80_000, limit: 65_514 } },
          { bodySha256: expectedSha },
        )
        yield* w.replyTo(w.home(personal).request('seed_body_get'), {
          event: 'seed_error',
          message: 'no seed s-read is planted here',
        })
        yield* w.expect(Locator.text('no seed s-read is planted here')).toExist()

        yield* w.press(role('button', 'Try again'))
        yield* w.seedDetail(
          w.home(personal).request('seed_get', (command) => command['seed_id'] === reading.id),
          { ...readingDetail, body: '', bodyTooLarge: { bytes: 80_000, limit: 65_514 } },
          { bodySha256: expectedSha },
        )
        for (let version = 1; version <= 4; version++) {
          yield* w.replyTo(w.home(personal).request('seed_body_get'), {
            event: 'seed_body_mismatch',
            seed_id: reading.id,
            body_sha256: bytesToHex(sha256(new TextEncoder().encode(`v${version}`))),
            size: 80_000,
          })
        }
        yield* w.expect(Locator.text('The seed kept changing while loading. Try again.')).toExist()
        yield* w.expect(role('button', 'Try again')).toExist()
        assert.deepStrictEqual(w.pending(), [])
      }),
    ),
  )

  it.effect('interrupts an in-flight chunked seed load when seed_changed arrives mid-transfer', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* online(w, personal, 25, [reading])
        yield* w.press(role('tab', 'Garden'))
        yield* w.press(role('button', 'Read seeds'))

        const firstBytes = new TextEncoder().encode(`# Draft\n\n${'old '.repeat(20_000)}`)
        const firstSha = bytesToHex(sha256(firstBytes))
        const chunkBytes = 40 << 10

        yield* w.seedDetail(
          w.home(personal).request('seed_get', (command) => command['seed_id'] === reading.id),
          { ...readingDetail, body: '', bodyTooLarge: { bytes: firstBytes.length, limit: 65_514 } },
          { bodySha256: firstSha },
        )
        yield* w.replyTo(
          w
            .home(personal)
            .request(
              'seed_body_get',
              (command) => command['offset'] === 0 && command['body_sha256'] === firstSha,
            ),
          {
            event: 'seed_body_chunk',
            seed_id: reading.id,
            offset: 0,
            size: firstBytes.length,
            body_sha256: firstSha,
            data_base64: toBase64(firstBytes.subarray(0, chunkBytes)),
          },
        )

        yield* w.home(personal).seedChanged(reading.id)
        yield* w.seedDetail(
          w.home(personal).request('seed_get', (command) => command['seed_id'] === reading.id),
          {
            ...readingDetail,
            body: '# Short updated plan\n\nEdited below frame limit.',
            log: [
              {
                id: 'n-edit',
                kind: 'body_edited',
                body: 'body v2',
                author: 'agent',
                createdAt: now,
              },
            ],
            logTotal: 1,
          },
        )

        yield* w.expect(role('header', 'Short updated plan')).toExist()
        yield* w.expect(Locator.text('body v2')).toExist()
        assert.deepStrictEqual(w.pending(), [])
      }),
    ),
  )

  it.effect('keeps the oversized fallback notice when an older home omits body_sha256', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* online(w, personal, 24, [reading])
        yield* w.press(role('tab', 'Garden'))
        yield* w.press(role('button', 'Read seeds'))

        yield* w.seedDetail(
          w.home(personal).request('seed_get', (command) => command['seed_id'] === reading.id),
          { ...readingDetail, body: '', bodyTooLarge: { bytes: 100_000, limit: 65_514 } },
        )

        yield* w
          .expect(
            Locator.text(
              "This seed's body holds 98 KiB, more than the 63 KiB one phone message carries. Read it on your computer.",
            ),
          )
          .toExist()
        assert.deepStrictEqual(sentCommands(w, 'seed_body_get'), [])
      }),
    ),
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

const queueHeadings = (w: World) =>
  Effect.map(w.texts(role('header')), (headings) => headings.filter((heading) => heading !== 'Queue'))

describe('the queue shows asks and waits beside the agents', () => {
  it.effect('keeps the Crew above Asks', () =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        const ask: PhoneAsk = {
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
          commandBlocks: null,
        }
        yield* w.home(personal).sessions([member('s-keel', 'keel', 'Keel', 'idle')])
        yield* w.home(personal).asks([ask])
        assert.deepStrictEqual(yield* queueHeadings(w), ['CREW · 1', 'ASKS · 1'])
      }),
    ),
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
  const expectWaits = (w: World, expected: ReadonlyArray<ReadonlyArray<string>>) =>
    Effect.gen(function* () {
      const shown = yield* w.texts(testId('wait-entry'))
      assert.strictEqual(shown.length, expected.length, `waits shown: ${JSON.stringify(shown)}`)
      expected.forEach((parts, index) => {
        for (const part of parts) assert.include(shown[index], part)
      })
    })
  const withWaits = <E>(
    seeds: ReadonlyArray<GardenSeed>,
    body: (w: World) => Effect.Effect<void, E, TestHost.TestHost>,
  ) =>
    phone({ pairings: [personal] }, (w) =>
      Effect.gen(function* () {
        yield* online(w, personal, 12, seeds)
        yield* body(w)
      }),
    )
  const land = waiting('s-land', 'Land the release', 'Release builder', openWait())
  const endWaits = (w: World) => sentCommands(w, 'seed_wait_end')
  const wake = { cmd: 'seed_wait_end', seed_id: 's-land', action: 'wake_now' }
  const cancel = { cmd: 'seed_wait_end', seed_id: 's-land', action: 'cancel' }

  it.effect(
    'lists who waits, for what, until when and who wakes, soonest first, with the waits that ended today below',
    () =>
      withWaits(
        [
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
        ],
        (w) =>
          Effect.gen(function* () {
            assert.deepStrictEqual(yield* queueHeadings(w), ['WAITING · 2', 'ENDED TODAY · 1'])
            yield* expectWaits(w, [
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
      ),
  )

  it.effect('wakes the tender through the home, and shows the wait ended once the home says so', () =>
    withWaits([land], (w) =>
      Effect.gen(function* () {
        yield* w.press(role('button', 'Wake now'))
        assert.deepStrictEqual(endWaits(w), [wake])
        yield* expectWaits(w, [['Land the release', 'Waking…']])
        yield* seedResult(w, 'seed_wait_end', 's-land')
        yield* w.home(personal).garden([
          {
            ...land,
            wait: openWait({ ended: { at: now, cause: 'wake_now', detail: null, woke: 'Release builder' } }),
          },
        ])
        assert.deepStrictEqual(yield* queueHeadings(w), ['ENDED TODAY · 1'])
        yield* expectWaits(w, [['Land the release', 'Woken now', 'Woke Release builder', 'just now']])
      }),
    ),
  )

  it.effect('asks before canceling, keeps the wait on Keep waiting, and cancels on Cancel wait', () =>
    withWaits([land], (w) =>
      Effect.gen(function* () {
        yield* w.press(role('button', 'Cancel'))
        assert.deepStrictEqual(endWaits(w), [])
        yield* expectWaits(w, [['End the wait without waking anyone?']])
        yield* w.press(role('button', 'Keep waiting'))
        yield* w.expect(role('button', 'Wake now')).toExist()
        yield* w.press(role('button', 'Cancel'))
        yield* w.press(role('button', 'Cancel wait'))
        assert.deepStrictEqual(endWaits(w), [cancel])
        yield* expectWaits(w, [['Canceling…']])
        yield* seedResult(w, 'seed_wait_end', 's-land')
        yield* w.home(personal).garden([
          {
            ...land,
            wait: openWait({
              ended: { at: now, cause: 'canceled', detail: 'cleared by the user', woke: null },
            }),
          },
        ])
        yield* expectWaits(w, [['Land the release', 'Canceled: cleared by the user', 'Woke nobody']])
      }),
    ),
  )

  it.effect("shows the home's reason when it refuses, and offers Wake now again", () =>
    withWaits([land], (w) =>
      Effect.gen(function* () {
        const reason = 's-land no longer waits'
        yield* w.press(role('button', 'Wake now'))
        yield* seedResult(w, 'seed_wait_end', 's-land', reason)
        yield* expectWaits(w, [['Land the release', reason]])
        yield* w.press(role('button', 'Wake now'))
        assert.deepStrictEqual(endWaits(w), [wake, wake])
        yield* seedResult(w, 'seed_wait_end', 's-land')
      }),
    ),
  )

  it.effect('names each wait as the desktop does, and offers only Cancel when the resume is blocked', () =>
    withWaits(
      [
        waiting(
          's-docs',
          'Publish the docs',
          'ag-3xk9pq',
          openWait({
            wakes: 'closed_session',
            tenderSession: 'Docs writer',
            resumeBlocked: 'its harness is gone',
            atRisk: 'the worktree is gone',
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
      ],
      (w) =>
        Effect.gen(function* () {
          yield* expectWaits(w, [
            [
              'Publish the docsDocs writer · ',
              'Resume blocked: its harness is gone',
              'Resume or hand over on your computer.',
              'resume blocked',
            ],
            ['Move the seeds-moved · ', 'Woke nobody'],
            ['Review the planPlanner · ', 'Woke Planner'],
          ])
          assert.notMatch((yield* w.texts(testId('wait-entry'))).join('\n'), /ag-|New tender|Wake at risk/)
          yield* w.expect(role('button', 'Wake now')).toBeAbsent()
          yield* w.expect(role('button', 'Cancel')).toExist()
        }),
    ),
  )

  it.effect(
    'opens an open or ended wait row into its seed screen with wait details and controls, then returns to the queue',
    () => {
      const endedSeed = waiting(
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
      )
      const detailOf = (target: GardenSeed): SeedDetail => ({
        seed: target,
        body: 'Wait body.',
        bodyTooLarge: null,
        bodyDocJson: null,
        bodyDocSha256: null,
        bodyDocTooLarge: null,
        checks: [],
        children: [],
        log: [],
        logTotal: 0,
      })
      return withWaits([land, endedSeed], (w) =>
        Effect.gen(function* () {
          yield* w.press(Locator.text('Land the release'))
          yield* loadSeed(w, detailOf(land))
          yield* w.expect(testId('seed-screen')).toExist()
          yield* w.expect(role('button', '‹ Queue')).toExist()
          yield* w.expect(testId('seed-wait')).toExist()
          yield* w.expect(Locator.text('When #958 is green, land it.')).toExist()

          yield* w.press(role('button', 'Wake now'))
          assert.deepStrictEqual(endWaits(w), [wake])
          yield* seedResult(w, 'seed_wait_end', 's-land')
          const woken = {
            ...land,
            wait: openWait({
              ended: { at: now, cause: 'wake_now', detail: null, woke: 'Release builder' },
            }),
          }
          yield* w.home(personal).garden([woken, endedSeed])
          yield* loadSeed(w, detailOf(woken))
          yield* w.expect(Locator.text('Woken now')).toExist()
          yield* w.expect(Locator.text('Woke Release builder')).toExist()

          yield* w.press(role('button', '‹ Queue'))
          assert.deepStrictEqual(yield* queueHeadings(w), ['ENDED TODAY · 2'])

          yield* w.press(Locator.text('Review the plan'))
          yield* loadSeed(w, detailOf(endedSeed))
          yield* w.expect(testId('seed-screen')).toExist()
          yield* w.expect(Locator.text('Condition met: s-3jq0n8 harvested')).toExist()
          yield* w.expect(Locator.text('Woke Planner')).toExist()
        }),
      )
    },
  )

  it.effect('drops ended waits once 24 hours have passed, and forgets a request when its wait ends', () => {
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
    return withWaits([land, recentEnd, expiredEnd], (w) =>
      Effect.gen(function* () {
        assert.deepStrictEqual(yield* queueHeadings(w), ['WAITING · 1', 'ENDED TODAY · 1'])
        yield* expectWaits(w, [
          ['Land the release', 'waiting'],
          ['Recent review', 'ended'],
        ])
        yield* w.press(role('button', 'Cancel'))
        yield* expectWaits(w, [
          ['Land the release', 'End the wait without waking anyone?'],
          ['Recent review', 'ended'],
        ])
        yield* w
          .home(personal)
          .garden([
            { ...land, wait: openWait({ ended: { at: now, cause: 'canceled', detail: null, woke: null } }) },
            recentEnd,
            expiredEnd,
          ])
        yield* w.home(personal).garden([land, recentEnd])
        yield* expectWaits(w, [
          ['Land the release', 'Wake now', 'Cancel'],
          ['Recent review', 'ended'],
        ])
        yield* TestClock.adjust('1 minute')
        yield* w.settle
        assert.deepStrictEqual(yield* queueHeadings(w), ['WAITING · 1'])
        yield* expectWaits(w, [['Land the release', 'waiting']])
      }),
    )
  })

  it.effect('offers neither Wake now nor Cancel while the home is offline', () =>
    withWaits([land], (w) =>
      Effect.gen(function* () {
        yield* w.home(personal).offline()
        yield* expectWaits(w, [['Land the release', 'offline']])
        yield* w.expect(role('button', 'Wake now')).toBeAbsent()
        yield* w.expect(role('button', 'Cancel')).toBeAbsent()
      }),
    ),
  )
})
