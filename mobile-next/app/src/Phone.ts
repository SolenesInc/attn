import * as Native from '@effect/ui-native/Native'
import { ed25519 } from '@noble/curves/ed25519.js'
import { fromBase64Url, toBase64Url } from 'attn-phone-core/bytes'
import { pairWithHome, runLink, type Link, type LinkEvent, type Reply } from 'attn-phone-core/link'
import { Pairing, pairingFromCode, readPairingCode, type LinkTarget } from 'attn-phone-core/pairing'
import { phoneKeysFromSecrets, type PhoneKeys } from 'attn-phone-core/phoneKeys'
import { Clock, Context, Data, Effect, Layer, Queue, Schema, Stream } from 'effect'
import * as native from './native'

export class PhoneError extends Data.TaggedError('PhoneError')<{ readonly message: string }> {}

const phoneError = (error: unknown) =>
  new PhoneError({ message: error instanceof Error ? error.message : String(error) })

export type HomeCommand = { readonly cmd: string; readonly [field: string]: unknown }

const StoredPairings = Schema.fromJsonString(Schema.Array(Pairing))
const pairingsKey = 'pairings'
const keysKey = 'device-keys'

export class Phone extends Context.Service<
  Phone,
  {
    readonly loadPairings: Effect.Effect<ReadonlyArray<Pairing>, PhoneError>
    readonly savePairings: (pairings: ReadonlyArray<Pairing>) => Effect.Effect<void, PhoneError>
    readonly scan: Effect.Effect<string | null, PhoneError>
    readonly pair: (code: string) => Effect.Effect<Pairing, PhoneError>
    readonly link: (target: LinkTarget) => Stream.Stream<LinkEvent>
    readonly request: (pairingId: string, command: HomeCommand) => Effect.Effect<Reply, PhoneError>
  }
>()('attn/Phone') {
  static readonly layer = Layer.effect(
    Phone,
    Effect.gen(function* () {
      const device = yield* Native.Device
      const keychain = native.keychain()
      const noise = native.noiseCrypto(native.crypto())
      const deviceName = device.os === 'ios' ? 'iPhone' : 'Android'
      const links = new Map<string, Link>()

      const loadOrCreateKeys = async (): Promise<PhoneKeys> => {
        const stored = await keychain.get(keysKey)
        if (stored !== null) {
          const { sign, noise } = JSON.parse(stored) as { sign: string; noise: string }
          return phoneKeysFromSecrets(fromBase64Url(sign), fromBase64Url(noise), deviceName)
        }
        const signSecret = ed25519.utils.randomSecretKey()
        const noiseSecret = globalThis.crypto.getRandomValues(new Uint8Array(32))
        await keychain.set(
          keysKey,
          JSON.stringify({ sign: toBase64Url(signSecret), noise: toBase64Url(noiseSecret) }),
        )
        return phoneKeysFromSecrets(signSecret, noiseSecret, deviceName)
      }
      let loadingKeys: Promise<PhoneKeys> | undefined
      const phoneKeys = () =>
        (loadingKeys ??= loadOrCreateKeys().catch((error: unknown) => {
          loadingKeys = undefined
          throw error
        }))

      return {
        loadPairings: Effect.tryPromise({ try: () => keychain.get(pairingsKey), catch: phoneError }).pipe(
          Effect.flatMap((stored) =>
            stored === null
              ? Effect.succeed([])
              : Schema.decodeEffect(StoredPairings)(stored).pipe(Effect.mapError(phoneError)),
          ),
        ),
        savePairings: (pairings) =>
          Effect.tryPromise({
            try: () => keychain.set(pairingsKey, JSON.stringify(pairings)),
            catch: phoneError,
          }),
        scan: Effect.tryPromise({
          try: async () => (await native.scanner().scan()) ?? null,
          catch: phoneError,
        }),
        pair: (code) =>
          Effect.gen(function* () {
            const pairingCode = yield* Effect.try({ try: () => readPairingCode(code), catch: phoneError })
            const keys = yield* Effect.tryPromise({ try: phoneKeys, catch: phoneError })
            const welcome = yield* Effect.tryPromise({
              try: () =>
                pairWithHome(
                  noise,
                  {
                    cloud: pairingCode.cloud,
                    homeId: pairingCode.home_id,
                    homeNoisePub: pairingCode.home_noise_pub,
                    homeName: pairingCode.home_name,
                    profileId: pairingCode.profile_id,
                  },
                  keys,
                  { pairingId: pairingCode.pairing_id, secret: fromBase64Url(pairingCode.secret) },
                ),
              catch: phoneError,
            })
            return pairingFromCode(
              pairingCode,
              welcome.homeName,
              welcome.profileName,
              yield* Clock.currentTimeMillis,
            )
          }),
        link: (target) =>
          Stream.callback<LinkEvent>((queue) =>
            Effect.acquireRelease(
              Effect.tryPromise(phoneKeys).pipe(
                Effect.map((keys) => {
                  const link = runLink(noise, target, keys, (event) => Queue.offerUnsafe(queue, event))
                  links.set(target.id, link)
                  return link
                }),
              ),
              (link) =>
                Effect.sync(() => {
                  if (links.get(target.id) === link) links.delete(target.id)
                  link.close()
                }),
            ).pipe(
              Effect.catch((error) =>
                Queue.offer(queue, {
                  _tag: 'Closed' as const,
                  reason: `attn could not read this phone’s keys: ${phoneError(error.cause).message}`,
                  revoked: false,
                }),
              ),
              Effect.andThen(Effect.never),
            ),
          ),
        request: (pairingId, command) =>
          Effect.suspend(() => {
            const link = links.get(pairingId)
            return link === undefined
              ? Effect.fail(new PhoneError({ message: 'this home is not connected' }))
              : Effect.tryPromise({ try: () => link.request(command), catch: phoneError })
          }),
      }
    }),
  )
}
