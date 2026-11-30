declare namespace WebAssembly {
  type ExportValue = Function | Global | Memory | Table
  type Exports = Record<string, ExportValue>
  type ImportValue = ExportValue | number
  type ModuleImports = Record<string, ImportValue>
  type Imports = Record<string, ModuleImports>
  type BufferSource = ArrayBufferView | ArrayBuffer

  interface Global {
    value: unknown
  }

  interface Memory {
    readonly buffer: ArrayBuffer
  }

  interface Table {
    grow(delta: number, value?: unknown): number
    set(index: number, value?: unknown): void
  }

  interface Module {}

  interface Instance {
    readonly exports: Exports
  }

  const Module: {
    new (bytes: BufferSource): Module
  }

  const Instance: {
    new (module: Module, importObject?: Imports): Instance
  }

  function compile(bytes: BufferSource): Promise<Module>
  function instantiate(moduleObject: Module, importObject?: Imports): Promise<Instance>
}
