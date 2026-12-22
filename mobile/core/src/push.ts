import { ed25519 } from '@noble/curves/ed25519.js'
import { Schema } from 'effect'
import { toBase64Url } from './bytes'
import type { PhoneKeys } from './phoneKeys'

export const PushToken = Schema.Union([
  Schema.Struct({ platform: Schema.Literal('fcm'), token: Schema.String }),
  Schema.Struct({
    platform: Schema.Literal('apns'),
    environment: Schema.Literals(['sandbox', 'production']),
    token: Schema.String,
  }),
])
export type PushToken = typeof PushToken.Type

export const PushTap = Schema.Struct({
  homeId: Schema.String,
  profileId: Schema.String,
  sessionId: Schema.String,
  askId: Schema.String,
  call: Schema.String,
})
export type PushTap = typeof PushTap.Type

export type PushHome = { readonly cloud: string; readonly homeId: string }

export const pushHomeKey = ({ cloud, homeId }: PushHome) => `${cloud} ${homeId}`

const pushService = (token: PushToken) => (token.platform === 'fcm' ? 'fcm' : token.environment)

export const pushTokenMessage = (homeId: string, phonePub: string, token: PushToken) =>
  new TextEncoder().encode(
    `attn-cloud/v1 push-token\n${homeId}\n${phonePub}\n${pushService(token)}\n${token.token}`,
  )

export const signPushToken = (keys: PhoneKeys, homeId: string, token: PushToken): Uint8Array =>
  ed25519.sign(pushTokenMessage(homeId, toBase64Url(keys.signPub), token), keys.signSecret)

export const pushTokenBody = (phonePub: string, token: PushToken, sig: string) =>
  token.platform === 'fcm'
    ? { device_sign_pub: phonePub, platform: 'fcm', token: token.token, sig }
    : {
        device_sign_pub: phonePub,
        platform: 'apns',
        environment: token.environment,
        token: token.token,
        sig,
      }
