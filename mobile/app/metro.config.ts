import { NativeMetro } from '@effect/ui-native/node'
import ExpoMetro from 'expo/metro-config'
import { execFileSync } from 'node:child_process'
import * as Path from 'node:path'

const root = import.meta.dirname
const core = Path.resolve(root, '../core')
const entry = Path.join(root, 'src/main.ts')
const sharedWithCore = (name: string) => name === 'effect' || name.startsWith('@noble/')

execFileSync(process.execPath, [Path.join(root, 'web/diagram.ts')], { stdio: 'inherit' })
execFileSync(process.execPath, [Path.join(root, 'web/terminal-page.ts')], { stdio: 'inherit' })
execFileSync(process.execPath, [Path.join(root, 'web/gallery-page.ts')], { stdio: 'inherit' })
execFileSync(process.execPath, [Path.join(root, 'web/tile-proof.ts')], { stdio: 'inherit' })
execFileSync(process.execPath, [Path.join(root, 'web/chats.ts')], { stdio: 'inherit' })

const expo = ExpoMetro.getDefaultConfig(root)

export default NativeMetro.withEffectUi({
  ...expo,
  watchFolders: [...(expo.watchFolders ?? []), core],
  resolver: {
    ...expo.resolver,
    resolveRequest: (context, moduleName, platform) =>
      context.resolveRequest(
        sharedWithCore(moduleName) && context.originModulePath.startsWith(core + Path.sep)
          ? { ...context, originModulePath: entry }
          : context,
        moduleName,
        platform,
      ),
  },
})
