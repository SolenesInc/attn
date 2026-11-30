import ghosttyWasmUrl from '../../../../core/vendor/ghostty-vt/ghostty-vt.wasm?url'
import { compileGhostty, instantiateGhostty, type Ghostty } from 'attn-phone-core/terminal/ghostty/index'
import { TERMINAL_INPUT_KEY_NAMES } from './input'

export { ghosttyWasmUrl }

let compiledGhosttyModule: Promise<WebAssembly.Module> | null = null

async function fetchGhosttyModule(): Promise<WebAssembly.Module> {
  const response = await fetch(ghosttyWasmUrl)
  if (!response.ok) {
    throw new Error(`Failed to fetch Ghostty WASM: ${response.status} ${response.statusText}`)
  }
  const bytes = await response.arrayBuffer()
  if (bytes.byteLength === 0) {
    throw new Error(`Ghostty WASM file is empty: ${ghosttyWasmUrl}`)
  }
  return compileGhostty(bytes)
}

async function getCompiledGhosttyModule(): Promise<WebAssembly.Module> {
  if (!compiledGhosttyModule) {
    compiledGhosttyModule = fetchGhosttyModule().catch((error) => {
      compiledGhosttyModule = null
      throw error
    })
  }
  return compiledGhosttyModule
}

// A fresh instance per terminal keeps pane-level crash isolation; only the
// immutable WebAssembly.Module is shared.
export async function loadGhostty(): Promise<Ghostty> {
  const module = await getCompiledGhosttyModule()
  return instantiateGhostty(module, TERMINAL_INPUT_KEY_NAMES)
}
