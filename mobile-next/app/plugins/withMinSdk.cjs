// attn-crypto's X25519 uses the platform's XDH KeyAgreement, which Android
// ships from API 33 (developer.android.com/reference/javax/crypto/KeyAgreement).
const { withGradleProperties } = require('expo/config-plugins')

const minSdk = '33'

module.exports = (config) =>
  withGradleProperties(config, (config) => {
    config.modResults = config.modResults.filter((item) => item.key !== 'android.minSdkVersion')
    config.modResults.push({ type: 'property', key: 'android.minSdkVersion', value: minSdk })
    return config
  })
