const { withEntitlementsPlist } = require('expo/config-plugins')

module.exports = (config) =>
  withEntitlementsPlist(config, (config) => {
    config.modResults['keychain-access-groups'] = [`$(AppIdentifierPrefix)${config.ios.bundleIdentifier}`]
    delete config.modResults['aps-environment']
    return config
  })
