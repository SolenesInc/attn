import { sha256 } from '@noble/hashes/sha2.js'
import { bytesToHex } from '@noble/hashes/utils.js'
import { Effect, Schema } from 'effect'
import { fromBase64 } from '../bytes'
import type { HomeGatewayEvent } from '../homeGateway/decode'
import type {
  HomeGatewaySeed,
  HomeGatewaySeedBodyChunk,
  HomeGatewaySeedBodyMismatch,
  HomeGatewaySeedDetail,
} from '../homeGateway/generated'
import { SeedWait, fromHomeGatewayWait } from './wait'

export const SeedStatus = Schema.Literals([
  'planted',
  'growing',
  'parked',
  'harvested',
  'withered',
  'unknown',
])
export type SeedStatus = typeof SeedStatus.Type

export const PlotProgress = Schema.Struct({
  total: Schema.Finite,
  done: Schema.Finite,
  withered: Schema.Finite,
  growing: Schema.Finite,
  parked: Schema.Finite,
  ready: Schema.Finite,
  blocked: Schema.Finite,
})
export type PlotProgress = typeof PlotProgress.Type

export const GardenSeed = Schema.Struct({
  id: Schema.String,
  slug: Schema.String,
  title: Schema.String,
  status: SeedStatus,
  tender: Schema.NullOr(Schema.String),
  claimed: Schema.Boolean,
  ready: Schema.Boolean,
  plotId: Schema.NullOr(Schema.String),
  waitsFor: Schema.Array(Schema.String),
  progress: Schema.NullOr(PlotProgress),
  checks: Schema.NullOr(Schema.Struct({ confirmed: Schema.Finite, total: Schema.Finite })),
  stateChangedAt: Schema.Finite,
  reason: Schema.NullOr(Schema.String),
  wait: Schema.NullOr(SeedWait),
})
export type GardenSeed = typeof GardenSeed.Type

export const SeedDetail = Schema.Struct({
  seed: GardenSeed,
  body: Schema.String,
  bodyTooLarge: Schema.NullOr(Schema.Struct({ bytes: Schema.Finite, limit: Schema.Finite })),
  bodyDocJson: Schema.NullOr(Schema.String),
  bodyDocSha256: Schema.NullOr(Schema.String),
  bodyDocTooLarge: Schema.NullOr(Schema.Struct({ bytes: Schema.Finite, limit: Schema.Finite })),
  checks: Schema.Array(
    Schema.Struct({
      id: Schema.String,
      text: Schema.String,
      state: Schema.Literals(['open', 'reported', 'confirmed', 'rejected', 'unknown']),
      from: Schema.NullOr(Schema.String),
    }),
  ),
  children: Schema.Array(GardenSeed),
  log: Schema.Array(
    Schema.Struct({
      id: Schema.String,
      kind: Schema.String,
      body: Schema.String,
      author: Schema.String,
      createdAt: Schema.Finite,
    }),
  ),
  logTotal: Schema.Finite,
})
export type SeedDetail = typeof SeedDetail.Type

export const fromHomeGatewaySeed = (seed: HomeGatewaySeed): GardenSeed => ({
  id: seed.id,
  slug: seed.slug,
  title: seed.title,
  status: seed.status,
  tender: seed.tender ?? null,
  claimed: seed.claimed,
  ready: seed.ready,
  plotId: seed.plot_id ?? null,
  waitsFor: seed.waits_for,
  progress: seed.progress ?? null,
  checks: seed.checks ?? null,
  stateChangedAt: seed.state_changed_at.getTime(),
  reason: seed.reason ?? null,
  wait: seed.wait ? fromHomeGatewayWait(seed.wait) : null,
})

export const fromHomeGatewayDetail = (detail: HomeGatewaySeedDetail): SeedDetail => ({
  seed: fromHomeGatewaySeed(detail.seed),
  body: detail.body,
  bodyTooLarge:
    detail.body_too_large_bytes !== undefined
      ? { bytes: detail.body_too_large_bytes, limit: detail.max_frame_bytes ?? 0 }
      : null,
  bodyDocJson: detail.body_doc_json ?? null,
  bodyDocSha256:
    detail.body_doc_sha256 ??
    (detail.body_doc_json !== undefined
      ? bytesToHex(sha256(new TextEncoder().encode(detail.body_doc_json)))
      : null),
  bodyDocTooLarge:
    detail.body_doc_too_large_bytes !== undefined
      ? { bytes: detail.body_doc_too_large_bytes, limit: detail.max_frame_bytes ?? 0 }
      : null,
  checks: detail.checks.map((check) => ({
    id: check.id,
    text: check.text,
    state: check.state,
    from: check.from ?? null,
  })),
  children: detail.children.map(fromHomeGatewaySeed),
  log: detail.log.map((entry) => ({
    id: entry.id,
    kind: entry.kind,
    body: entry.body,
    author: entry.author,
    createdAt: entry.created_at.getTime(),
  })),
  logTotal: detail.log_total,
})

export const Verb = Schema.Literals(['park', 'harvest', 'wither', 'replant'])
export type Verb = typeof Verb.Type

export const verbSpecs: Record<Verb, { readonly label: string; readonly prompt: string }> = {
  park: { label: 'Park', prompt: 'What are you leaving it at?' },
  harvest: { label: 'Harvest', prompt: 'What got done?' },
  wither: { label: 'Wither', prompt: 'Why should nobody pick this up?' },
  replant: { label: 'Replant', prompt: 'Why is it open again?' },
}

export type GardenSections = {
  readonly plots: ReadonlyArray<GardenSeed>
  readonly growing: ReadonlyArray<GardenSeed>
  readonly ready: ReadonlyArray<GardenSeed>
  readonly blocked: ReadonlyArray<GardenSeed>
  readonly parked: ReadonlyArray<GardenSeed>
  readonly closed: ReadonlyArray<GardenSeed>
}

const isClosed = (seed: GardenSeed) => seed.status === 'harvested' || seed.status === 'withered'

export const gardenSections = (seeds: ReadonlyArray<GardenSeed>): GardenSections => {
  const openIds = new Set(seeds.filter((seed) => !isClosed(seed)).map((seed) => seed.id))
  const leaves = seeds.filter((seed) => seed.progress === null)
  const recent = (a: GardenSeed, b: GardenSeed) => b.stateChangedAt - a.stateChangedAt
  return {
    plots: seeds.filter(
      (seed) => seed.progress !== null && !isClosed(seed) && !(seed.plotId && openIds.has(seed.plotId)),
    ),
    growing: leaves.filter((seed) => seed.status === 'growing').toSorted(recent),
    ready: leaves.filter((seed) => seed.status === 'planted' && seed.ready),
    blocked: leaves.filter((seed) => seed.status === 'planted' && !seed.ready),
    parked: leaves.filter((seed) => seed.status === 'parked').toSorted(recent),
    closed: seeds.filter(isClosed).toSorted(recent),
  }
}

// 16 chunks in flight was the fastest setting F4 measured through the Cloud Relay (plot s-177022).
export const seedBodyChunkWindow = 16

// 4 MiB is ~36x the largest production seed body measured across 8,992 seeds (113 KiB, plot s-vyq4pd).
export const maxSeedBodyBytes = 4 << 20

// Tripwire bounding mid-transfer restarts if a seed mutates continuously while streaming.
export const maxSeedBodyRestarts = 3

export type SeedBodyFormat = 'markdown' | 'attndoc'

export type SeedBodyChunkRequest = {
  readonly cmd: 'seed_body_get'
  readonly seed_id: string
  readonly offset: number
  readonly body_sha256: string
  readonly format?: SeedBodyFormat
}

export type LoadedSeedBody = {
  readonly body: string
  readonly bodySha256: string
}

export type SeedBodyChunkReply = HomeGatewayEvent

const mib = (bytes: number) => (bytes / (1 << 20)).toFixed(1)

const seedBodyTooLarge = (size: number) =>
  `This seed's body holds ${mib(size)} MiB, and the phone shows at most ${mib(maxSeedBodyBytes)} MiB. Read it on your computer.`

const seedBodyDamaged = 'The seed body arrived damaged: its bytes do not match what the home sent.'

const seedBodyChangedTooOften = 'The seed kept changing while loading. Try again.'

const isBodyReply = (
  reply: SeedBodyChunkReply,
): reply is HomeGatewaySeedBodyChunk | HomeGatewaySeedBodyMismatch =>
  reply.event === 'seed_body_chunk' || reply.event === 'seed_body_mismatch'

export const loadChunkedSeedBody = (options: {
  readonly seedId: string
  readonly bodySha256: string
  readonly size: number
  readonly format?: SeedBodyFormat
  readonly request: (command: SeedBodyChunkRequest) => Effect.Effect<SeedBodyChunkReply, string>
  readonly unexpectedReply?: (event: string) => string
}): Effect.Effect<LoadedSeedBody, string> =>
  Effect.gen(function* () {
    const requestChunk = (offset: number, bodySha256: string) =>
      options
        .request({
          cmd: 'seed_body_get',
          seed_id: options.seedId,
          offset,
          body_sha256: bodySha256,
          ...(options.format === undefined ? {} : { format: options.format }),
        })
        .pipe(
          Effect.filterOrFail(isBodyReply, (reply) =>
            reply.event === 'seed_error'
              ? reply.message
              : (options.unexpectedReply?.(reply.event) ?? `unexpected reply ${reply.event}`),
          ),
        )

    let sha256Hex = options.bodySha256
    let size = options.size
    for (let attempt = 0; attempt <= maxSeedBodyRestarts; attempt++) {
      if (size === 0) return { body: '', bodySha256: sha256Hex }
      if (size > maxSeedBodyBytes) return yield* Effect.fail(seedBodyTooLarge(size))

      const first = yield* requestChunk(0, sha256Hex)
      if (first.event === 'seed_body_mismatch') {
        sha256Hex = first.body_sha256
        size = first.size
        continue
      }
      if (first.size === 0) return { body: '', bodySha256: first.body_sha256 }
      if (first.size > maxSeedBodyBytes) return yield* Effect.fail(seedBodyTooLarge(first.size))

      const head = fromBase64(first.data_base64)
      if (head.length === 0)
        return yield* Effect.fail('The home sent an empty first chunk for the seed body.')
      if (head.length > first.size) return yield* Effect.fail(seedBodyDamaged)

      const bytes = new Uint8Array(first.size)
      bytes.set(head, 0)
      const offsets: Array<number> = []
      for (let offset = head.length; offset < first.size; offset += head.length) offsets.push(offset)

      const state: { mismatch: { readonly body_sha256: string; readonly size: number } | null } = {
        mismatch: null,
      }
      yield* Effect.forEach(
        offsets,
        (offset) =>
          Effect.gen(function* () {
            if (state.mismatch !== null) return
            const reply = yield* requestChunk(offset, first.body_sha256)
            if (reply.event === 'seed_body_mismatch') {
              state.mismatch = { body_sha256: reply.body_sha256, size: reply.size }
              return
            }
            const part = fromBase64(reply.data_base64)
            if (offset + part.length > bytes.length) return yield* Effect.fail(seedBodyDamaged)
            bytes.set(part, offset)
          }),
        { concurrency: seedBodyChunkWindow, discard: true },
      )
      if (state.mismatch !== null) {
        sha256Hex = state.mismatch.body_sha256
        size = state.mismatch.size
        continue
      }
      const digest = bytesToHex(sha256(bytes))
      if (digest !== first.body_sha256) return yield* Effect.fail(seedBodyDamaged)
      return { body: new TextDecoder().decode(bytes), bodySha256: digest }
    }
    return yield* Effect.fail(seedBodyChangedTooOften)
  })
