const fs = require('node:fs')
const path = require('node:path')
const {
  withDangerousMod,
  withEntitlementsPlist,
  withInfoPlist,
  withXcodeProject,
} = require('expo/config-plugins')

const name = 'NotificationService'
const source = path.join(__dirname, '..', 'modules', 'attn-push', 'notification-service', `${name}.swift`)

const appIdsWithPushProvisioning = new Set(['codes.attn.mobile'])

const keychainGroup = (config) => `$(AppIdentifierPrefix)${config.ios.bundleIdentifier}.push`

const plist = (entries) => `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
${entries}
</plist>
`

const infoPlist = (config) =>
  plist(`<dict>
  <key>AttnKeychainGroup</key><string>${keychainGroup(config)}</string>
  <key>CFBundleDisplayName</key><string>attn notifications</string>
  <key>CFBundleExecutable</key><string>$(EXECUTABLE_NAME)</string>
  <key>CFBundleIdentifier</key><string>$(PRODUCT_BUNDLE_IDENTIFIER)</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>$(PRODUCT_NAME)</string>
  <key>CFBundlePackageType</key><string>XPC!</string>
  <key>CFBundleShortVersionString</key><string>${config.version}</string>
  <key>CFBundleVersion</key><string>${config.ios.buildNumber ?? '1'}</string>
  <key>NSExtension</key>
  <dict>
    <key>NSExtensionPointIdentifier</key><string>com.apple.usernotifications.service</string>
    <key>NSExtensionPrincipalClass</key><string>$(PRODUCT_MODULE_NAME).${name}</string>
  </dict>
</dict>`)

const entitlements = (config) =>
  plist(`<dict>
  <key>keychain-access-groups</key><array><string>${keychainGroup(config)}</string></array>
</dict>`)

const withAppSide = (config) =>
  withEntitlementsPlist(
    withInfoPlist(config, (config) => {
      config.modResults.AttnKeychainGroup = keychainGroup(config)
      return config
    }),
    (config) => {
      config.modResults['keychain-access-groups'] = [keychainGroup(config)]
      if (appIdsWithPushProvisioning.has(config.ios.bundleIdentifier)) {
        config.modResults['aps-environment'] = 'development'
      }
      return config
    },
  )

const withExtensionFiles = (config) =>
  withDangerousMod(config, [
    'ios',
    (config) => {
      const dir = path.join(config.modRequest.platformProjectRoot, name)
      fs.mkdirSync(dir, { recursive: true })
      fs.copyFileSync(source, path.join(dir, `${name}.swift`))
      fs.writeFileSync(path.join(dir, 'Info.plist'), infoPlist(config))
      fs.writeFileSync(path.join(dir, `${name}.entitlements`), entitlements(config))
      return config
    },
  ])

const addExtensionTarget = (project) => {
  const group = project.addPbxGroup([`${name}.swift`, 'Info.plist', `${name}.entitlements`], name, name)
  project.addToPbxGroup(group.uuid, project.getFirstProject().firstProject.mainGroup)
  const target = project.addTarget(name, 'app_extension', name)
  project.addBuildPhase([`${name}.swift`], 'PBXSourcesBuildPhase', 'Sources', target.uuid)
  project.addBuildPhase([], 'PBXResourcesBuildPhase', 'Resources', target.uuid)
  project.addBuildPhase([], 'PBXFrameworksBuildPhase', 'Frameworks', target.uuid)
  return target.pbxNativeTarget
}

const withExtensionTarget = (config) =>
  withXcodeProject(config, (config) => {
    const project = config.modResults
    const target = project.pbxTargetByName(name) ?? addExtensionTarget(project)
    const list = project.pbxXCConfigurationList()[target.buildConfigurationList]
    for (const { value } of list.buildConfigurations) {
      Object.assign(project.pbxXCBuildConfigurationSection()[value].buildSettings, {
        CODE_SIGN_ENTITLEMENTS: `${name}/${name}.entitlements`,
        DEVELOPMENT_TEAM: config.ios.appleTeamId,
        INFOPLIST_FILE: `${name}/Info.plist`,
        IPHONEOS_DEPLOYMENT_TARGET: '17.0',
        PRODUCT_BUNDLE_IDENTIFIER: `${config.ios.bundleIdentifier}.${name}`,
        SWIFT_VERSION: '5.0',
        TARGETED_DEVICE_FAMILY: config.ios.supportsTablet ? '"1,2"' : '1',
      })
    }
    return config
  })

module.exports = (config) => withExtensionTarget(withExtensionFiles(withAppSide(config)))
