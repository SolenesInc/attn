import type { ConfigContext, ExpoConfig } from 'expo/config'

export default ({ config }: ConfigContext): ExpoConfig => ({
  ...(config as ExpoConfig),
  ios: { ...config.ios, buildNumber: process.env['ATTN_IOS_BUILD_NUMBER'] ?? config.ios?.buildNumber },
})
