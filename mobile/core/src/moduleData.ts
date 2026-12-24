import { Schema } from 'effect'

/** A data name to save, or with no value to drop. */
export const ModuleSave = Schema.Struct({
  module: Schema.String,
  name: Schema.String,
  value: Schema.optionalKey(Schema.Unknown),
})
export type ModuleSave = typeof ModuleSave.Type
