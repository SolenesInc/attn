import { Schema } from 'effect'

export const DataChange = Schema.Struct({
  path: Schema.Array(Schema.String),
  value: Schema.optionalKey(Schema.Unknown),
})
export type DataChange = typeof DataChange.Type

export const ModuleScreen = Schema.Struct({
  name: Schema.String,
  script: Schema.String,
  place: Schema.String,
})
export type ModuleScreen = typeof ModuleScreen.Type

/** A data name the phone keeps itself: while the module's view lives, or saved for the pairing too. */
export const ModuleLocalData = Schema.Struct({
  name: Schema.String,
  in: Schema.Literals(['window', 'machine']),
})

export const ModuleSource = Schema.Struct({
  name: Schema.String,
  version: Schema.Finite,
  screens: Schema.Array(ModuleScreen),
  files: Schema.Record(Schema.String, Schema.String),
  local_data: Schema.optionalKey(Schema.Array(ModuleLocalData)),
})
export type ModuleSource = typeof ModuleSource.Type

/** attn's own data as a pairing's home sends it, each item keyed by its path. */
export const AttnData = Schema.Record(Schema.String, DataChange)
export type AttnData = typeof AttnData.Type

const keyOf = (path: ReadonlyArray<string>) => JSON.stringify(path)

export const applyChanges = (data: AttnData, changes: ReadonlyArray<DataChange>): AttnData => {
  const next: Record<string, DataChange> = { ...data }
  for (const change of changes) {
    if (change.value === undefined) delete next[keyOf(change.path)]
    else next[keyOf(change.path)] = change
  }
  return next
}

/** What a module view takes: changes, or with reset every item, so it removes what it held and the data lacks. */
export type Fed = { readonly reset: boolean; readonly changes: ReadonlyArray<DataChange> }

export const everything = (data: AttnData): Fed => ({ reset: true, changes: Object.values(data) })

/** What a pairing's module screens keep on this phone, by module and data name. */
export const MachineData = Schema.Record(Schema.String, Schema.Record(Schema.String, Schema.Unknown))
export type MachineData = typeof MachineData.Type

/** A data name to save, or with no value to drop. */
export const ModuleSave = Schema.Struct({
  module: Schema.String,
  name: Schema.String,
  value: Schema.optionalKey(Schema.Unknown),
})
export type ModuleSave = typeof ModuleSave.Type

export const savedIn = (data: MachineData, saves: ReadonlyArray<ModuleSave>): MachineData => {
  const saved: Record<string, Record<string, unknown>> = { ...data }
  for (const { module, name, value } of saves) {
    const names = { ...saved[module] }
    if (value === undefined) delete names[name]
    else names[name] = value
    saved[module] = names
  }
  return saved
}

/** What a module view takes to keep the module's window and machine data. */
export const keptBy = (module: ModuleSource, data: MachineData) => ({
  module: module.name,
  names: Object.fromEntries((module.local_data ?? []).map((kept) => [kept.name, kept.in])),
  saved: data[module.name] ?? {},
})

export type ShownScreen = { readonly module: ModuleSource; readonly screen: ModuleScreen }

/** The screen the profile's sidebar shows on the desktop (its `sidebar.screen` setting), or else its first sidebar screen. */
export const sidebarScreen = (modules: ReadonlyArray<ModuleSource>, data: AttnData): ShownScreen | null => {
  const named = data[keyOf(['attn', 'settings', 'sidebar.screen'])]?.value
  const shown = modules.flatMap((module) =>
    module.screens.filter((screen) => screen.place === 'sidebar').map((screen) => ({ module, screen })),
  )
  return shown.find(({ module, screen }) => `${module.name}/${screen.name}` === named) ?? shown[0] ?? null
}
