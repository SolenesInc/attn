import type { ConfigContext, ExpoConfig } from 'expo/config'

/** A copy of the app to try beside the released one, without push or extensions: `<bundle id>:<team>:<name>`. */
const [trialId, trialTeam, trialName] = process.env['ATTN_IOS_TRIAL']?.split(':') ?? []

const androidVersionCode = process.env['ATTN_ANDROID_VERSION_CODE']

export default ({ config }: ConfigContext): ExpoConfig => ({
  ...(config as ExpoConfig),
  ...(trialId
    ? { name: trialName ?? 'attn trial', scheme: 'attn-trial', plugins: ['./plugins/withKeychainGroup.cjs'] }
    : {}),
  ios: {
    ...config.ios,
    ...(trialId ? { bundleIdentifier: trialId, appleTeamId: trialTeam } : {}),
    buildNumber: process.env['ATTN_IOS_BUILD_NUMBER'] ?? config.ios?.buildNumber,
  },
  android: {
    ...config.android,
    versionCode: androidVersionCode ? Number(androidVersionCode) : config.android?.versionCode,
  },
})
