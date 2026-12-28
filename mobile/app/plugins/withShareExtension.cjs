const { execFileSync } = require('node:child_process')
const fs = require('node:fs')
const path = require('node:path')
const { withAppExtension } = require('./appExtension.cjs')

const root = path.join(__dirname, '..')
const swift = path.join(root, 'share-extension')
const script = 'share.js'

module.exports = (config) =>
  withAppExtension(config, {
    name: 'Share',
    displayName: 'attn',
    sources: fs
      .readdirSync(swift)
      .filter((file) => file.endsWith('.swift'))
      .map((file) => path.join(swift, file)),
    resources: [script],
    writeResources: (dir) =>
      execFileSync(process.execPath, [path.join(root, 'web', 'share-extension.ts'), path.join(dir, script)], {
        stdio: 'inherit',
      }),
    extension: `  <dict>
    <key>NSExtensionAttributes</key>
    <dict>
      <key>NSExtensionActivationRule</key>
      <dict>
        <key>NSExtensionActivationSupportsFileWithMaxCount</key><integer>100</integer>
        <key>NSExtensionActivationSupportsImageWithMaxCount</key><integer>100</integer>
        <key>NSExtensionActivationSupportsMovieWithMaxCount</key><integer>100</integer>
        <key>NSExtensionActivationSupportsText</key><true/>
        <key>NSExtensionActivationSupportsWebURLWithMaxCount</key><integer>100</integer>
      </dict>
    </dict>
    <key>NSExtensionPointIdentifier</key><string>com.apple.share-services</string>
    <key>NSExtensionPrincipalClass</key><string>ShareViewController</string>
  </dict>`,
  })
