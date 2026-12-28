const fs = require('node:fs')
const path = require('node:path')
const { withDangerousMod, withXcodeProject } = require('expo/config-plugins')

const keychainGroup = (config) => `$(AppIdentifierPrefix)${config.ios.bundleIdentifier}`

const plist = (entries) => `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
${entries}
</plist>
`

const infoPlist = (config, { displayName, extension }) =>
  plist(`<dict>
  <key>AttnKeychainGroup</key><string>${keychainGroup(config)}</string>
  <key>CFBundleDisplayName</key><string>${displayName}</string>
  <key>CFBundleExecutable</key><string>$(EXECUTABLE_NAME)</string>
  <key>CFBundleIdentifier</key><string>$(PRODUCT_BUNDLE_IDENTIFIER)</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>$(PRODUCT_NAME)</string>
  <key>CFBundlePackageType</key><string>XPC!</string>
  <key>CFBundleShortVersionString</key><string>${config.version}</string>
  <key>CFBundleVersion</key><string>${config.ios.buildNumber ?? '1'}</string>
  <key>NSExtension</key>
${extension}
</dict>`)

const entitlements = (config) =>
  plist(`<dict>
  <key>keychain-access-groups</key><array><string>${keychainGroup(config)}</string></array>
</dict>`)

const withExtensionFiles = (config, extension) =>
  withDangerousMod(config, [
    'ios',
    (config) => {
      const { name, sources, writeResources } = extension
      const dir = path.join(config.modRequest.platformProjectRoot, name)
      fs.mkdirSync(dir, { recursive: true })
      for (const source of sources) fs.copyFileSync(source, path.join(dir, path.basename(source)))
      writeResources?.(dir)
      fs.writeFileSync(path.join(dir, 'Info.plist'), infoPlist(config, extension))
      fs.writeFileSync(path.join(dir, `${name}.entitlements`), entitlements(config))
      return config
    },
  ])

const addExtensionTarget = (project, { name, sources, resources = [] }) => {
  const compiled = sources.map((source) => path.basename(source))
  const group = project.addPbxGroup([...compiled, ...resources], name, name)
  project.addToPbxGroup(group.uuid, project.getFirstProject().firstProject.mainGroup)
  const target = project.addTarget(name, 'app_extension', name)
  project.addBuildPhase(compiled, 'PBXSourcesBuildPhase', 'Sources', target.uuid)
  project.addBuildPhase(resources, 'PBXResourcesBuildPhase', 'Resources', target.uuid)
  project.addBuildPhase([], 'PBXFrameworksBuildPhase', 'Frameworks', target.uuid)
  return target.pbxNativeTarget
}

const withExtensionTarget = (config, extension) =>
  withXcodeProject(config, (config) => {
    const { name } = extension
    const project = config.modResults
    const target = project.pbxTargetByName(name) ?? addExtensionTarget(project, extension)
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

const withAppExtension = (config, extension) =>
  withExtensionTarget(withExtensionFiles(config, extension), extension)

module.exports = { keychainGroup, withAppExtension }
