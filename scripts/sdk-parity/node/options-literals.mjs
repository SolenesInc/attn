// The literals reader: prints every string literal an Options value can carry, at each path to it that does not pass
// through a function type, as [{"path": [step...], "values": [literal...]}]. A step is a member name, "*" for every
// element of a list or value of a map, "{}" for the keys of a map, or "?<member>=<literal>" for the objects of a union
// whose member is that literal.
// Usage: node options-literals.mjs <sdk dir> <typescript dir>
import { existsSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';

const [sdkDir, tsDir] = process.argv.slice(2);
const ts = createRequire(import.meta.url)(join(tsDir, 'lib', 'typescript.js'));
const entry = join(sdkDir, 'sdk.d.ts');

const options = { noEmit: true, types: [], target: ts.ScriptTarget.ESNext, module: ts.ModuleKind.ESNext };
const host = ts.createCompilerHost(options, true);
host.resolveModuleNameLiterals = (literals, containingFile) =>
  literals.map((literal) => {
    const name = literal.text;
    const file = join(dirname(containingFile), name.replace(/\.m?js$/, '.d.ts'));
    if (!name.startsWith('./') || !existsSync(file)) return { resolvedModule: undefined };
    return { resolvedModule: { resolvedFileName: file, extension: ts.Extension.Dts, isExternalLibraryImport: false } };
  });
const program = ts.createProgram([entry], options, host);
const checker = program.getTypeChecker();
const sf = program.getSourceFile(entry);
if (!sf) throw new Error('no source file for ' + entry);

const found = new Map();
function record(path, value) {
  const key = JSON.stringify(path);
  if (!found.has(key)) found.set(key, { path, values: new Set() });
  found.get(key).values.add(value);
}

const isMapped = (t) => (ts.getObjectFlags(t) & ts.ObjectFlags.Mapped) !== 0;
const fromSDK = (t) => (t.aliasSymbol ?? t.symbol)?.declarations?.some((d) => d.getSourceFile().fileName.startsWith(sdkDir));

function literalOf(symbol) {
  const t = checker.getTypeOfSymbol(symbol);
  return t.isStringLiteral() ? t.value : undefined;
}

const isRecord = (t) => (t.isIntersection() || t.flags & ts.TypeFlags.Object) && !checker.isArrayType(t) && !checker.isTupleType(t);

function discriminant(members) {
  const objects = members.filter((m) => isRecord(m));
  if (objects.length < 2) return undefined;
  const names = checker.getPropertiesOfType(objects[0]).map((p) => p.name).sort();
  return names.find((name) =>
    objects.every((m) => {
      const p = checker.getPropertyOfType(m, name);
      return p && literalOf(p) !== undefined;
    }),
  );
}

function visit(t, path, stack) {
  if (t.isStringLiteral()) return record(path, t.value);
  if (stack.includes(t)) return;
  const inner = [...stack, t];
  if (t.isUnion() || t.isIntersection()) {
    const name = t.isUnion() ? discriminant(t.types) : undefined;
    for (const m of t.types) {
      const p = name && isRecord(m) && checker.getPropertyOfType(m, name);
      visit(m, p ? [...path, '?' + name + '=' + literalOf(p)] : path, inner);
    }
    return;
  }
  if (checker.isArrayType(t) || checker.isTupleType(t)) {
    for (const a of checker.getTypeArguments(t)) visit(a, [...path, '*'], inner);
    return;
  }
  if (!(t.flags & ts.TypeFlags.Object) || t.getCallSignatures().length || t.getConstructSignatures().length) return;
  if (isMapped(t)) {
    for (const p of checker.getPropertiesOfType(t)) {
      record([...path, '{}'], p.name);
      visit(checker.getTypeOfSymbol(p), [...path, '*'], inner);
    }
  } else if (fromSDK(t)) {
    for (const p of checker.getPropertiesOfType(t)) visit(checker.getTypeOfSymbol(p), [...path, p.name], inner);
  } else {
    return;
  }
  for (const info of checker.getIndexInfosOfType(t)) visit(info.type, [...path, '*'], inner);
}

const root = sf.statements.find((s) => (ts.isInterfaceDeclaration(s) || ts.isTypeAliasDeclaration(s)) && s.name.text === 'Options');
if (!root) throw new Error('no Options declaration in ' + entry);
visit(checker.getTypeAtLocation(root.name), [], []);
if (found.size === 0) throw new Error('found no string literal in Options');
const out = [...found.values()]
  .map(({ path, values }) => ({ path, values: [...values].sort() }))
  .sort((a, b) => (JSON.stringify(a.path) < JSON.stringify(b.path) ? -1 : 1));
process.stdout.write(JSON.stringify(out) + '\n');
