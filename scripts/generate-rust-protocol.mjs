import { readdirSync, readFileSync, writeFileSync } from 'node:fs';

function parseArgs(argv) {
  const options = {
    schemaDirectory: 'internal/protocol/schema/tsp-output/json-schema',
    versionFile: 'internal/protocol/protocol_version.go',
    legacyEnumsFile: 'scripts/rust-protocol-legacy-enums.txt',
    legacyScalarsFile: 'scripts/rust-protocol-legacy-scalars.txt',
    outputFile: 'cli/protocol/src/generated.rs',
  };
  for (let i = 0; i < argv.length; i += 2) {
    const flag = argv[i];
    const value = argv[i + 1];
    if (value === undefined) throw new Error(`Missing value for ${flag}`);
    switch (flag) {
      case '--schema-dir': options.schemaDirectory = value; break;
      case '--version-file': options.versionFile = value; break;
      case '--legacy-enums': options.legacyEnumsFile = value; break;
      case '--legacy-scalars': options.legacyScalarsFile = value; break;
      case '--output': options.outputFile = value; break;
      default: throw new Error(`Unknown argument ${flag}`);
    }
  }
  return options;
}

const { schemaDirectory, versionFile, legacyEnumsFile, legacyScalarsFile, outputFile } = parseArgs(process.argv.slice(2));

const reservedWords = new Set([
  'abstract', 'as', 'async', 'await', 'become', 'box', 'break', 'const', 'continue', 'do', 'dyn', 'else', 'enum',
  'extern', 'false', 'final', 'fn', 'for', 'gen', 'if', 'impl', 'in', 'let', 'loop', 'macro', 'match', 'mod', 'move',
  'mut', 'override', 'priv', 'pub', 'ref', 'return', 'static', 'struct', 'trait', 'true', 'try', 'type', 'typeof',
  'unsafe', 'unsized', 'use', 'virtual', 'where', 'while', 'yield',
]);
const unusableFieldNames = new Set(['crate', 'self', 'Self', 'super', '_']);

const compare = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
const modelName = reference => reference.replace(/\.json$/, '');
const isModelReference = schema => typeof schema.$ref === 'string' && !schema.$ref.startsWith('#');

const files = readdirSync(schemaDirectory).filter(file => file.endsWith('.json')).sort(compare);
if (files.length === 0) throw new Error(`No protocol schemas found in ${schemaDirectory}; compile TypeSpec first.`);
const models = new Map(files.map(file => [modelName(file), JSON.parse(readFileSync(`${schemaDirectory}/${file}`, 'utf8'))]));

function fieldsOf(name, schema) {
  const inherited = (schema.allOf ?? []).map(parent => {
    if (!isModelReference(parent)) throw new Error(`${name}: allOf supports only model references`);
    return fieldsOf(modelName(parent.$ref), models.get(modelName(parent.$ref)));
  });
  return {
    properties: Object.assign({}, ...inherited.map(fields => fields.properties), schema.properties),
    required: new Set([...inherited.flatMap(fields => [...fields.required]), ...(schema.required ?? [])]),
  };
}

const isStruct = schema => schema.type === 'object';
const structs = new Map([...models].filter(([, schema]) => isStruct(schema)).map(([name, schema]) => [name, fieldsOf(name, schema)]));

const directReferences = new Map([...structs].map(([name, { properties }]) => [
  name,
  Object.values(properties).filter(isModelReference).map(property => modelName(property.$ref)),
]));

function isInCycle(from, target, seen = new Set()) {
  if (from === target) return true;
  if (seen.has(from)) return false;
  seen.add(from);
  return (directReferences.get(from) ?? []).some(next => isInCycle(next, target, seen));
}

const isStringAlternatives = alternatives => alternatives.every(alternative => alternative.type === 'string');

function rustType(schema, model, field) {
  const where = `${model}.${field}`;
  if (Object.keys(schema).every(key => key === 'goJSONSchema')) return 'serde_json::Value';
  if (schema.$ref?.startsWith('#/$defs/')) return rustType(models.get(model).$defs[schema.$ref.slice('#/$defs/'.length)], model, field);
  if (isModelReference(schema)) return modelName(schema.$ref);
  if (schema.anyOf) {
    if (isStringAlternatives(schema.anyOf)) return 'String';
    throw new Error(`${where}: anyOf is supported only over strings; got ${JSON.stringify(schema.anyOf)}`);
  }
  switch (schema.type) {
    case 'string': return 'String';
    case 'boolean': return 'bool';
    case 'integer': return 'i64';
    case 'number': return 'f64';
    case 'array': return `Vec<${rustType(schema.items, model, field)}>`;
    case 'object': {
      const values = schema.additionalProperties ?? schema.unevaluatedProperties;
      if (values === undefined) throw new Error(`${where}: an object field needs a model or a value type`);
      const isUnknown = Object.keys(values).length === 0;
      return `BTreeMap<String, ${isUnknown ? 'serde_json::Value' : rustType(values, model, field)}>`;
    }
    default: throw new Error(`${where}: unsupported schema ${JSON.stringify(schema)}`);
  }
}

const fieldName = name => {
  if (unusableFieldNames.has(name) || !/^[A-Za-z_][A-Za-z0-9_]*$/.test(name)) throw new Error(`Field ${JSON.stringify(name)} cannot be a Rust identifier`);
  return reservedWords.has(name) ? `r#${name}` : name;
};

function fieldType(model, name, schema) {
  const type = rustType(schema, model, name);
  return isModelReference(schema) && isInCycle(modelName(schema.$ref), model) ? `Box<${type}>` : type;
}

const privateFields = new Map([
  ['CheckoutInspection', new Set(['exists', 'is_directory'])],
]);

function renderField(model, name, schema, required) {
  const type = fieldType(model, name, schema);
  const visibility = privateFields.get(model)?.has(name) ? 'pub(crate) ' : 'pub ';
  if (required) return `    ${visibility}${fieldName(name)}: ${type},`;
  return `    #[serde(skip_serializing_if = "Option::is_none")]\n    ${visibility}${fieldName(name)}: Option<${type}>,`;
}

function readerOf(type, required) {
  const holdsMany = type.startsWith('Vec<') || type.startsWith('BTreeMap<');
  const holdsAnyValues = type.endsWith('serde_json::Value>');
  if (!required) return holdsMany && !holdsAnyValues ? 'many_or_none' : 'plain';
  if (type === 'serde_json::Value') return 'plain';
  if (holdsMany) return holdsAnyValues ? 'null_as_default' : 'many';
  return 'required';
}

function renderObject(name, fieldNames, properties, required) {
  const reads = fieldNames.map((field, place) => {
    const reader = readerOf(fieldType(name, field, properties[field]), required.has(field));
    return `${place} ${JSON.stringify(field)} ${fieldName(field)} ${reader}`;
  });
  const requiredPlaces = fieldNames.flatMap((field, place) => (required.has(field) ? [place] : []));
  return `read_object!(${name} requires [${requiredPlaces.join(', ')}] reads [${reads.join(', ')}]);`;
}

function renderStruct(name, { properties, required }) {
  const fieldNames = Object.keys(properties).sort(compare);
  const fields = fieldNames.map(field => renderField(name, field, properties[field], required.has(field)));
  const constants = fieldNames.filter(field => required.has(field) && properties[field].const !== undefined);
  const object = renderObject(name, fieldNames, properties, required);
  if (constants.length === 0) {
    return ['#[derive(Debug, Clone, Default, Serialize)]', `pub struct ${name} {`, ...fields, '}', '', object].join('\n');
  }
  const defaults = fieldNames.map(field => {
    const value = required.has(field) && properties[field].const !== undefined
      ? `${JSON.stringify(properties[field].const)}.to_string()`
      : 'Default::default()';
    return `            ${fieldName(field)}: ${value},`;
  });
  return [
    '#[derive(Debug, Clone, Serialize)]',
    `pub struct ${name} {`,
    ...fields,
    '}',
    '',
    `impl Default for ${name} {`,
    '    fn default() -> Self {',
    '        Self {',
    ...defaults,
    '        }',
    '    }',
    '}',
    '',
    object,
    '',
    `impl ${name} {`,
    '    #[must_use]',
    '    pub fn new() -> Self {',
    '        Self::default()',
    '    }',
    '}',
    ...(properties.cmd?.const === undefined ? [] : ['', `impl Command for ${name} {`, `    const CMD: &'static str = ${JSON.stringify(properties.cmd.const)};`, '}']),
  ].join('\n');
}

function responseFields() {
  const counts = new Map();
  const results = Object.entries(models.get('Response').properties).filter(([field, schema]) => field.endsWith('_result') && isModelReference(schema));
  for (const [, schema] of results) counts.set(schema.$ref, (counts.get(schema.$ref) ?? 0) + 1);
  return results.filter(([, schema]) => counts.get(schema.$ref) === 1).sort(([a], [b]) => compare(a, b));
}

const versionText = readFileSync(versionFile, 'utf8');
const version = /ProtocolVersion = "([0-9a-f]+)"/.exec(versionText)?.[1];
const moduleApiOldest = /ModuleAPIOldest = (\d+)/.exec(versionText)?.[1];
const moduleApiNewest = /ModuleAPINewest = (\d+)/.exec(versionText)?.[1];
if (!version || !moduleApiOldest || !moduleApiNewest) {
  throw new Error(`Missing ProtocolVersion or ModuleAPI constants in ${versionFile}; run scripts/generate-protocol-version.mjs first.`);
}

const header = `// Code generated by make generate-types. DO NOT EDIT.

#![allow(non_camel_case_types, non_snake_case, clippy::all, clippy::pedantic)]

use crate::object::read_object;
use crate::wire_types::{wire_enum, wire_scalar};
use serde::Serialize;
use std::collections::BTreeMap;

pub const PROTOCOL_VERSION: &str = ${JSON.stringify(version)};
pub const MODULE_API_OLDEST: i64 = ${moduleApiOldest};
pub const MODULE_API_NEWEST: i64 = ${moduleApiNewest};

pub trait ResponseField {
    const FIELD: &'static str;
}

pub trait Command {
    const CMD: &'static str;
}
`;

const customTypes = new Set(['DisplayReason', 'SavedPath']);
const enumVariantOverrides = new Map([
  ['self', 'Itself'],
]);

const isEnum = schema => schema.type === 'string' && Array.isArray(schema.enum);
const isScalar = schema => schema.type === 'string' && !Array.isArray(schema.enum);

function readAllowlist(path, kind, validNames) {
  const raw = readFileSync(path, 'utf8').replace(/\r\n/g, '\n');
  const lines = raw === '' ? [] : (raw.endsWith('\n') ? raw.slice(0, -1) : raw).split('\n');
  const entries = new Set();
  let prev = null;
  for (const line of lines) {
    if (line.length === 0 || line.trim() !== line) {
      throw new Error(`${path}: invalid ${kind} allowlist entry ${JSON.stringify(line)}`);
    }
    if (prev !== null) {
      const order = compare(prev, line);
      if (order === 0) throw new Error(`${path}: duplicate ${kind} allowlist entry ${JSON.stringify(line)}`);
      if (order > 0) throw new Error(`${path}: unsorted ${kind} allowlist entry ${JSON.stringify(line)} after ${JSON.stringify(prev)}`);
    }
    if (!validNames.has(line)) {
      throw new Error(`${path}: stale ${kind} allowlist entry ${JSON.stringify(line)}`);
    }
    entries.add(line);
    prev = line;
  }
  return entries;
}

function enumVariantName(enumName, value) {
  if (typeof value !== 'string' || value.length === 0) {
    throw new Error(`${enumName}: enum member ${JSON.stringify(value)} must be a non-empty string`);
  }
  const ident = enumVariantOverrides.get(value) ?? value
    .split(/[^A-Za-z0-9]+/)
    .filter(Boolean)
    .map(part => part[0].toUpperCase() + part.slice(1))
    .join('');
  if (!/^[A-Z][A-Za-z0-9]*$/.test(ident) || ident === 'Self' || ident === 'Unrecognized') {
    throw new Error(`${enumName}: enum member ${JSON.stringify(value)} produces invalid Rust variant ${JSON.stringify(ident)}`);
  }
  return ident;
}

function renderEnum(name, schema) {
  const seen = new Map();
  const variants = schema.enum.map(value => {
    const ident = enumVariantName(name, value);
    if (seen.has(ident)) {
      throw new Error(`${name}: enum members ${JSON.stringify(seen.get(ident))} and ${JSON.stringify(value)} collide as ${ident}`);
    }
    seen.set(ident, value);
    return `    ${ident} => ${JSON.stringify(value)},`;
  });
  return [`wire_enum!(${name} {`, ...variants, '});'].join('\n');
}

const enumNames = new Set([...models].filter(([name, schema]) => !customTypes.has(name) && isEnum(schema)).map(([name]) => name));
const scalarNames = new Set([...models].filter(([name, schema]) => !customTypes.has(name) && isScalar(schema)).map(([name]) => name));
const legacyEnums = readAllowlist(legacyEnumsFile, 'enum', enumNames);
const legacyScalars = readAllowlist(legacyScalarsFile, 'scalar', scalarNames);

const items = [...models].map(([name, schema]) => {
  if (isStruct(schema)) return renderStruct(name, structs.get(name));
  if (customTypes.has(name)) return `pub use crate::${name};`;
  if (isEnum(schema)) return legacyEnums.has(name) ? `pub type ${name} = String;` : renderEnum(name, schema);
  if (isScalar(schema)) return legacyScalars.has(name) ? `pub type ${name} = String;` : `wire_scalar!(${name});`;
  throw new Error(`${name}: unsupported top-level schema`);
});
const commands = [...structs.values()].map(({ properties }) => properties.cmd?.const).filter(cmd => cmd !== undefined).sort(compare);
const commandList = `pub const COMMANDS: &[&str] = &[${commands.map(cmd => JSON.stringify(cmd)).join(', ')}];`;
const impls = responseFields().map(([field, schema]) => `impl ResponseField for ${modelName(schema.$ref)} {\n    const FIELD: &'static str = ${JSON.stringify(field)};\n}`);

writeFileSync(outputFile, [header, ...items, ...impls, commandList].join('\n') + '\n');
