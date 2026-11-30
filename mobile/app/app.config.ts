import type { ConfigContext, ExpoConfig } from 'expo/config'

const androidVersionCode = process.env['ATTN_ANDROID_VERSION_CODE']

export default ({ config }: ConfigContext): ExpoConfig => ({
  ...(config as ExpoConfig),
  ios: { ...config.ios, buildNumber: process.env['ATTN_IOS_BUILD_NUMBER'] ?? config.ios?.buildNumber },
  android: {
    ...config.android,
    versionCode: androidVersionCode ? Number(androidVersionCode) : config.android?.versionCode,
  },
})
