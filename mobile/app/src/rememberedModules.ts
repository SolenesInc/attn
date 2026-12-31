import { keyOf, type ModuleMemory, type Remembered } from 'attn-phone-core/moduleCards'
import type * as native from './native'
import { rememberedPath } from './savedFiles'

type Files = Pick<
  ReturnType<typeof native.files>,
  'held' | 'append' | 'rename' | 'remove' | 'openedAt' | 'read'
>

const pathOf = (pairingId: string, module: string, part: ReadonlyArray<string> | null) =>
  rememberedPath(pairingId, keyOf([module, ...(part ?? [])]))

/** What this phone remembers of the modules of one home that `takes` names, as files that go with its other saved files. */
export const rememberedModules = (
  files: () => Files,
  pairingId: string,
  takes: (module: string) => boolean,
  now: () => number = Date.now,
): ModuleMemory => ({
  takes,
  read: async (module, part) => {
    const path = pathOf(pairingId, module, part)
    try {
      const size = files().held(path)
      if (size <= 0) return null
      const read = JSON.parse(new TextDecoder().decode(await files().read(path, size))) as Remembered
      files().openedAt(path, now())
      return read
    } catch (error) {
      console.error('attn could not read what it remembers of a module', error)
      return null
    }
  },
  keep: (module, part, remembered) => {
    const path = pathOf(pairingId, module, part)
    try {
      if (remembered === null) return files().remove(path)
      const arriving = `${path}.part`
      files().remove(arriving)
      files().append(arriving, new TextEncoder().encode(JSON.stringify(remembered)))
      files().remove(path)
      files().rename(arriving, path)
    } catch (error) {
      console.error('attn could not remember a module on this phone', error)
    }
  },
})

/** Whether this phone remembers a module of a home, so that it can show it without a connection. */
export const isRemembered = (files: Pick<Files, 'held'>, pairingId: string, module: string): boolean => {
  try {
    return files.held(pathOf(pairingId, module, null)) > 0
  } catch {
    return false
  }
}
