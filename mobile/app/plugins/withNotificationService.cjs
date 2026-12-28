const path = require('node:path')
const { withEntitlementsPlist, withInfoPlist } = require('expo/config-plugins')
const { keychainGroup, withAppExtension } = require('./appExtension.cjs')

const name = 'NotificationService'

const withAppSide = (config) =>
  withEntitlementsPlist(
    withInfoPlist(config, (config) => {
      config.modResults.AttnKeychainGroup = keychainGroup(config)
      return config
    }),
    (config) => {
      config.modResults['keychain-access-groups'] = [keychainGroup(config)]
      config.modResults['aps-environment'] = 'development'
      return config
    },
  )

module.exports = (config) =>
  withAppExtension(withAppSide(config), {
    name,
    displayName: 'attn notifications',
    sources: [path.join(__dirname, '..', 'modules', 'attn-push', 'notification-service', `${name}.swift`)],
    extension: `  <dict>
    <key>NSExtensionPointIdentifier</key><string>com.apple.usernotifications.service</string>
    <key>NSExtensionPrincipalClass</key><string>$(PRODUCT_MODULE_NAME).${name}</string>
  </dict>`,
  })
