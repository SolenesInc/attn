import type { GhosttyExports } from './abi'
import { assertGhosttyKeyNames, readGhosttyKeyAbi, type GhosttyKeyAbi } from './keyEncoder'
import { GhosttyTerminal, type GhosttyTerminalConfig } from './terminal'

export { CellFlags, GhosttyTerminal } from './terminal'
export type {
  GhosttyCell,
  GhosttyTerminalConfig,
  RGB,
  RenderStateColors,
  RenderStateCursor,
  SnapshotHistoryDecoder,
} from './terminal'
export { assertGhosttyKeyNames } from './keyEncoder'
export type { GhosttyKeyAbi, TerminalKeyAction, TerminalKeyEvent } from './keyEncoder'
export { DIRTY_FALSE, DIRTY_FULL, DIRTY_PARTIAL } from './abi'

export type GhosttyWasmBytes = ArrayBufferView<ArrayBuffer> | ArrayBuffer

export class Ghostty {
  readonly exports: GhosttyExports
  private readonly keyAbi: GhosttyKeyAbi

  constructor(instance: WebAssembly.Instance, requiredKeyNames?: readonly string[]) {
    this.exports = instance.exports as GhosttyExports
    this.keyAbi = readGhosttyKeyAbi(this.exports)
    if (requiredKeyNames) {
      assertGhosttyKeyNames(this.keyAbi, requiredKeyNames)
    }
  }

  createTerminal(cols = 80, rows = 24, config: GhosttyTerminalConfig = {}): GhosttyTerminal {
    return new GhosttyTerminal(this.exports, this.keyAbi, cols, rows, config)
  }
}

export function compileGhostty(bytes: GhosttyWasmBytes): Promise<WebAssembly.Module> {
  return WebAssembly.compile(bytes)
}

export async function instantiateGhostty(
  module: WebAssembly.Module,
  requiredKeyNames?: readonly string[],
): Promise<Ghostty> {
  let instance: WebAssembly.Instance | null = null
  const instantiated = await WebAssembly.instantiate(module, {
    env: {
      log: (ptr: number, len: number) => {
        if (!instance) return
        const memory = instance.exports.memory as WebAssembly.Memory
        const bytes = new Uint8Array(memory.buffer, ptr, len)
        console.log('[ghostty-vt]', new TextDecoder().decode(bytes))
      },
    },
  })
  instance = instantiated
  return new Ghostty(instance, requiredKeyNames)
}

export async function loadGhosttyFromBytes(
  bytes: GhosttyWasmBytes,
  requiredKeyNames?: readonly string[],
): Promise<Ghostty> {
  return instantiateGhostty(await compileGhostty(bytes), requiredKeyNames)
}
