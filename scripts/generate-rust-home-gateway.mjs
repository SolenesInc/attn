import { readFileSync, writeFileSync } from 'node:fs';
import { readHomeGatewayDeprecations } from './lib/home-gateway-deprecations.mjs';

const schemaFile = 'internal/protocol/homegateway/schema.json';
const versionFile = 'internal/protocol/homegateway/version.go';
const tspFile = 'internal/protocol/schema/home_gateway.tsp';
const outputFile = 'rust/attn-links/src/homegateway/generated.rs';
const deprecations = readHomeGatewayDeprecations(tspFile);
const deprecatedAttr = (entry, indent) => {
  if (!entry) return '';
  const note = JSON.stringify(`${entry.note}; do not replicate`);
  const single = `${indent}#[deprecated(note = ${note})]`;
  if (single.length <= 100) return `${single}\n`;
  return `${indent}#[deprecated(\n${indent}    note = ${note}\n${indent})]\n`;
};

const compare = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
const modelName = reference => reference.replace(/\.json$/, '');
const models = new Map(Object.entries(JSON.parse(readFileSync(schemaFile, 'utf8'))));

const constant = (...words) => words.join('_').replace(/([a-z0-9])([A-Z])/g, '$1_$2').replace(/[^A-Za-z0-9]/g, '_').toUpperCase();
const keywords = new Set(['as', 'box', 'break', 'const', 'dyn', 'enum', 'fn', 'for', 'if', 'impl', 'in', 'let', 'loop', 'match', 'mod', 'move', 'ref', 'return', 'static', 'struct', 'trait', 'type', 'use', 'where', 'while', 'yield']);
const fieldName = name => {
  if (!/^[a-z][a-z0-9_]*$/.test(name)) throw new Error(`Field ${JSON.stringify(name)} cannot be a Rust identifier`);
  return keywords.has(name) ? `r#${name}` : name;
};

function rustType(schema, model, field) {
  if (Object.keys(schema).length === 0) return 'Value';
  if (schema.$ref?.startsWith('#/$defs/')) return 'BTreeMap<String, Value>';
  if (schema.$ref) return modelName(schema.$ref);
  switch (schema.type) {
    case 'string': return schema.format === 'date-time' ? 'Time' : 'String';
    case 'boolean': return 'bool';
    case 'integer': return 'i64';
    case 'number': return 'f64';
    case 'array': return `Vec<${rustType(schema.items, model, field)}>`;
    default: throw new Error(`${model}.${field}: unsupported schema ${JSON.stringify(schema)}`);
  }
}

const emptyOf = type => {
  if (type === 'Value') return 'Value::is_null';
  if (type.startsWith('Vec<')) return 'Vec::is_empty';
  if (type.startsWith('BTreeMap<')) return 'BTreeMap::is_empty';
  return null;
};

function renderStruct(name, schema) {
  const required = new Set(schema.required ?? []);
  const fields = Object.keys(schema.properties ?? {}).sort(compare);
  const fieldDeprecations = deprecations.fields.get(name);
  const lines = fields.map(field => {
    const dep = deprecatedAttr(fieldDeprecations?.get(field), '        ');
    const type = rustType(schema.properties[field], name, field);
    if (required.has(field)) return `${dep}        pub ${fieldName(field)}: ${type},`;
    const empty = schema.properties[field]['x-keeps-empty'] ? null : emptyOf(type);
    return `${dep}        #[serde(skip_serializing_if = "${empty ?? 'Option::is_none'}")]\n        pub ${fieldName(field)}: ${empty ? type : `Option<${type}>`},`;
  });
  const structDep = deprecatedAttr(deprecations.models.get(name), '    ');
  return [`${structDep}    #[derive(Clone, PartialEq, Serialize)]`, `    pub struct ${name} {`, ...lines, '    }'].join('\n');
}

function renderNames(name, schema) {
  const required = new Set(schema.required ?? []);
  const fixed = Object.keys(schema.properties ?? {}).sort(compare).filter(field => required.has(field) && schema.properties[field].const !== undefined);
  if (fixed.length === 0) return [];
  const names = fixed.map(field => `    pub const ${constant(field)}: &'static str = ${JSON.stringify(schema.properties[field].const)};`);
  const set = fixed.map(field => `            ${fieldName(field)}: ${name}::${constant(field)}.into(),`);
  const rest = Object.keys(schema.properties).length > fixed.length ? [`            ..${name}::default()`] : [];
  return [[`impl ${name} {`, ...names, '', `    pub fn new() -> ${name} {`, `        ${name} {`, ...set, ...rest, '        }', '    }', '}'].join('\n')];
}

const version = /^const APIVersion = (\d+)$/m.exec(readFileSync(versionFile, 'utf8'));
const oldest = /^const OldestAPIVersion = (\d+)$/m.exec(readFileSync(versionFile, 'utf8'));
if (!version || !oldest) throw new Error(`${versionFile} names no versions; run scripts/generate-home-gateway.mjs first.`);

const structs = [...models].filter(([, schema]) => schema.type === 'object');
const enums = [...models].filter(([, schema]) => schema.type !== 'object');
const texts = enums.map(([name, schema]) => {
  if (schema.type !== 'string' || !schema.enum) throw new Error(`${name}: unsupported top-level schema`);
  const dep = deprecatedAttr(deprecations.enums.get(name), '');
  return [`${dep}pub type ${name} = String;`, ...schema.enum.map(member => `${dep}pub const ${constant(name, member)}: &str = ${JSON.stringify(member)};`)].join('\n');
});

writeFileSync(outputFile, `// Code generated by make generate-types. DO NOT EDIT.

#![expect(deprecated, reason = "generated home gateway schema types")]

use std::collections::BTreeMap;

use attn_documents::livedoc::Time;
use attn_rt::gojson;
use serde::Serialize;
use serde_json::Value;

pub const API_VERSION: i64 = ${version[1]};
pub const OLDEST_API_VERSION: i64 = ${oldest[1]};

${texts.join('\n\n')}

gojson::from_json! {
${structs.map(([name, schema]) => renderStruct(name, schema)).join('\n\n')}
}

${structs.map(([name]) => `gojson::to_json!(${name});`).join('\n')}

${structs.flatMap(([name, schema]) => renderNames(name, schema)).join('\n\n')}
`);
