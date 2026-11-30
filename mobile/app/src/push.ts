import { Schema } from 'effect'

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
})
export type PushTap = typeof PushTap.Type

export type PushHome = { readonly cloud: string; readonly homeId: string }

export const pushHomeKey = ({ cloud, homeId }: PushHome) => `${cloud} ${homeId}`

export const notificationsOff = (os: string) =>
  `Notifications are off for attn, so waiting agents cannot reach you. Turn them on in ${
    os === 'ios' ? 'Settings → Notifications → attn' : 'Settings → Apps → attn → Notifications'
  }.`

const pushService = (token: PushToken) => (token.platform === 'fcm' ? 'fcm' : token.environment)

export const pushTokenMessage = (homeId: string, phonePub: string, token: PushToken) =>
  new TextEncoder().encode(
    `attn-cloud/v1 push-token\n${homeId}\n${phonePub}\n${pushService(token)}\n${token.token}`,
  )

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
