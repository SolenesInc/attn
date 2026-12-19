// The example writer: prints, for each stdout kind and each control request subtype sdk.d.ts declares, the smallest
// value its declaration admits, keyed by manifest row. sdk-parity probes writes these into the rule probes.
// Usage: node examples.mjs <sdk dir> <typescript dir>
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { join } from 'node:path';

const [sdkDir, tsDir] = process.argv.slice(2);
const ts = createRequire(import.meta.url)(join(tsDir, 'lib', 'typescript.js'));
const pkg = JSON.parse(readFileSync(join(sdkDir, 'package.json'), 'utf8'));
const file = join(sdkDir, pkg.exports['.'].types);

const options = { noEmit: true, types: [], target: ts.ScriptTarget.ESNext, module: ts.ModuleKind.ESNext };
const program = ts.createProgram([file], options);
const checker = program.getTypeChecker();
const sf = program.getSourceFile(file);
const F = ts.TypeFlags;
const maxDepth = 8;

function alias(name) {
  const decl = sf.statements.find((s) => ts.isTypeAliasDeclaration(s) && s.name.text === name);
  if (!decl) throw new Error('sdk.d.ts declares no ' + name);
  return checker.getTypeFromTypeNode(decl.type);
}

function leaves(type) {
  return type.isUnion() ? type.types.flatMap(leaves) : [type];
}

function literals(type, property) {
  const symbol = type.getProperty(property);
  if (!symbol) return [];
  return leaves(checker.getTypeOfSymbol(symbol)).filter((t) => t.isStringLiteral()).map((t) => t.value);
}

function example(type, depth) {
  if (depth > maxDepth) return null;
  const f = type.flags;
  if (f & (F.Undefined | F.Void | F.Never)) return undefined;
  if (f & (F.Null | F.Any | F.Unknown)) return null;
  if (type.isStringLiteral() || type.isNumberLiteral()) return type.value;
  if (f & F.BooleanLiteral) return type.intrinsicName === 'true';
  if (f & (F.String | F.StringMapping)) return '';
  if (f & F.TemplateLiteral) return type.texts.join('0');
  if (f & (F.Number | F.BigInt)) return 0;
  if (f & F.Boolean) return false;
  if (f & F.ESSymbolLike) return null;
  if (type.isUnion()) {
    const members = type.types.filter((t) => !(t.flags & (F.Undefined | F.Void)));
    if (members.some((t) => t.flags & F.Null)) return null;
    if (members.some((t) => t.flags & F.BooleanLiteral)) return false;
    return members.length ? example(members[0], depth) : undefined;
  }
  if (checker.isArrayType(type) || checker.isTupleType(type)) return [];
  if (f & F.Object || type.isIntersection()) {
    if (type.getCallSignatures().length > 0) return undefined;
    const out = {};
    for (const prop of checker.getPropertiesOfType(type)) {
      if (prop.flags & ts.SymbolFlags.Optional) continue;
      const value = example(checker.getTypeOfSymbol(prop), depth + 1);
      if (value !== undefined) out[prop.name] = value;
    }
    return out;
  }
  return null;
}

const rows = {};
for (const member of leaves(alias('SDKControlRequestInner'))) {
  for (const subtype of literals(member, 'subtype')) {
    rows['wire.control_request:' + subtype] ??= { ...example(member, 0), subtype };
  }
}
for (const leaf of leaves(alias('StdoutMessage'))) {
  const subtypes = literals(leaf, 'subtype');
  for (const type of literals(leaf, 'type')) {
    for (const subtype of subtypes.length ? subtypes : [undefined]) {
      const kind = subtype === undefined ? type : type + '/' + subtype;
      rows['wire.stdout:' + kind] ??= { ...example(leaf, 0), type, ...(subtype === undefined ? {} : { subtype }) };
    }
  }
}
const sorted = Object.fromEntries(Object.keys(rows).sort().map((id) => [id, rows[id]]));
process.stdout.write(JSON.stringify(sorted) + '\n');
