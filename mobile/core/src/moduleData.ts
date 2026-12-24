import { Schema } from 'effect'

/** One item of a module's data, or of attn's, or with no value one that is gone. */
export type DataChange = { readonly path: ReadonlyArray<string>; readonly value?: unknown }

/** A data name to save, or with no value to drop. */
export const ModuleSave = Schema.Struct({
  module: Schema.String,
  name: Schema.String,
  value: Schema.optionalKey(Schema.Unknown),
})
export type ModuleSave = typeof ModuleSave.Type

/** What the module cards of one pairing keep on this phone, by module and data name. */
export const MachineData = Schema.Record(Schema.String, Schema.Record(Schema.String, Schema.Unknown))
export type MachineData = typeof MachineData.Type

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
