import { readFileSync } from 'node:fs';

const DEPRECATED_DIRECTIVE = /^\s*#deprecated\s+("(?:\\.|[^"\\])*")\s*$/;
const OLD_PHONE_NOTE = /^old phones only, until api (\d+)(?:; .+)?$/;
const MODEL_DECL = /^\s*model\s+([A-Za-z_][A-Za-z0-9_]*)\b/;
const ENUM_DECL = /^\s*enum\s+([A-Za-z_][A-Za-z0-9_]*)\b/;
const FIELD_DECL = /^\s*(?:`([^`]+)`|([A-Za-z_][A-Za-z0-9_]*))\s*\??\s*:/;

export function parseHomeGatewayDeprecations(text, path = 'internal/protocol/schema/home_gateway.tsp') {
  const models = new Map();
  const enums = new Map();
  const fields = new Map();
  const all = [];

  let currentModel = null;
  let braceDepth = 0;
  let pending = null;

  const lines = text.split(/\r?\n/);
  for (let i = 0; i < lines.length; i += 1) {
    const lineNo = i + 1;
    const raw = lines[i];
    const trimmed = raw.trim();

    if (trimmed === '' || trimmed.startsWith('//') || trimmed.startsWith('#suppress ')) {
      continue;
    }

    const depMatch = DEPRECATED_DIRECTIVE.exec(raw);
    if (depMatch) {
      if (pending !== null) {
        throw new Error(`${path}:${pending.line}: #deprecated directive was not followed by a model, enum, or field`);
      }
      const note = JSON.parse(depMatch[1]);
      const noteMatch = OLD_PHONE_NOTE.exec(note);
      if (!noteMatch) {
        throw new Error(
          `${path}:${lineNo}: #deprecated note ${JSON.stringify(note)} must match "old phones only, until api <N>[; <replacement>]"`,
        );
      }
      pending = { note, until: Number(noteMatch[1]), line: lineNo };
      continue;
    }

    if (braceDepth === 0) {
      const modelMatch = MODEL_DECL.exec(raw);
      const enumMatch = ENUM_DECL.exec(raw);
      if (modelMatch) {
        const name = modelMatch[1];
        if (pending !== null) {
          const entry = { kind: 'model', target: name, name, ...pending };
          models.set(name, entry);
          all.push(entry);
          pending = null;
        }
        if (raw.includes('{')) {
          currentModel = name;
        }
      } else if (enumMatch) {
        const name = enumMatch[1];
        if (pending !== null) {
          const entry = { kind: 'enum', target: name, name, ...pending };
          enums.set(name, entry);
          all.push(entry);
          pending = null;
        }
      } else if (pending !== null) {
        throw new Error(`${path}:${pending.line}: #deprecated must precede a model, enum, or field (found: ${trimmed})`);
      }
    } else if (currentModel !== null && braceDepth === 1 && pending !== null) {
      const fieldMatch = FIELD_DECL.exec(raw);
      if (!fieldMatch) {
        throw new Error(`${path}:${pending.line}: #deprecated inside ${currentModel} must precede a field (found: ${trimmed})`);
      }
      const field = fieldMatch[1] ?? fieldMatch[2];
      const entry = { kind: 'field', target: `${currentModel}.${field}`, model: currentModel, field, ...pending };
      let byField = fields.get(currentModel);
      if (!byField) {
        byField = new Map();
        fields.set(currentModel, byField);
      }
      byField.set(field, entry);
      all.push(entry);
      pending = null;
    }

    for (const ch of raw) {
      if (ch === '{') braceDepth += 1;
      else if (ch === '}') {
        braceDepth -= 1;
        if (braceDepth === 0) currentModel = null;
      }
    }
  }

  if (pending !== null) {
    throw new Error(`${path}:${pending.line}: #deprecated directive at end of file has no target`);
  }

  return { models, enums, fields, all };
}

export function readHomeGatewayDeprecations(path = 'internal/protocol/schema/home_gateway.tsp') {
  return parseHomeGatewayDeprecations(readFileSync(path, 'utf8'), path);
}
