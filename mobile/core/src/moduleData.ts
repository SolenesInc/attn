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

export const ModuleSource = Schema.Struct({
  name: Schema.String,
  version: Schema.Finite,
  screens: Schema.Array(ModuleScreen),
  files: Schema.Record(Schema.String, Schema.String),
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

export type ShownScreen = { readonly module: ModuleSource; readonly screen: ModuleScreen }

/** The screen the profile's sidebar shows on the desktop (its `sidebar.screen` setting), or else its first sidebar screen. */
export const sidebarScreen = (modules: ReadonlyArray<ModuleSource>, data: AttnData): ShownScreen | null => {
  const named = data[keyOf(['attn', 'settings', 'sidebar.screen'])]?.value
  const shown = modules.flatMap((module) =>
    module.screens.filter((screen) => screen.place === 'sidebar').map((screen) => ({ module, screen })),
  )
  return shown.find(({ module, screen }) => `${module.name}/${screen.name}` === named) ?? shown[0] ?? null
}
