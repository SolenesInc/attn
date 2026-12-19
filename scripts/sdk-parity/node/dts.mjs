// The declaration reader: prints the manifest rows that an SDK package's type entry points declare.
// Usage: node dts.mjs <sdk dir> <typescript dir>
import { createHash } from 'node:crypto';
import { existsSync, readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';

const [sdkDir, tsDir] = process.argv.slice(2);
const ts = createRequire(import.meta.url)(join(tsDir, 'lib', 'typescript.js'));
const pkg = JSON.parse(readFileSync(join(sdkDir, 'package.json'), 'utf8'));

const entries = Object.entries(pkg.exports)
  .filter(([, conditions]) => typeof conditions === 'object' && conditions.types)
  .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));

const options = { noEmit: true, types: [], target: ts.ScriptTarget.ESNext, module: ts.ModuleKind.ESNext };
const host = ts.createCompilerHost(options, true);
host.resolveModuleNameLiterals = (literals, containingFile) =>
  literals.map((literal) => {
    const name = literal.text;
    const file = join(dirname(containingFile), name.replace(/\.m?js$/, '.d.ts'));
    if (!name.startsWith('./') || !existsSync(file)) return { resolvedModule: undefined };
    return { resolvedModule: { resolvedFileName: file, extension: ts.Extension.Dts, isExternalLibraryImport: false } };
  });
const program = ts.createProgram(entries.map(([, c]) => join(sdkDir, c.types)), options, host);
const checker = program.getTypeChecker();

const rows = new Map();
const hash = (text) => createHash('sha256').update(text).digest('hex').slice(0, 16);

function add(rawId, kind, node) {
  const id = rawId.replace(/[\s%]/g, encodeURIComponent);
  let row = rows.get(id);
  if (!row) rows.set(id, (row = { kind, texts: [], docs: [] }));
  row.texts.push(node ? canonical(node) : rawId);
  const d = node ? docText(node) : '';
  if (d) row.docs.push(d);
}

function canonical(node) {
  const scanner = ts.createScanner(ts.ScriptTarget.Latest, true, ts.LanguageVariant.Standard, node.getText());
  const tokens = [];
  for (let k = scanner.scan(); k !== ts.SyntaxKind.EndOfFileToken; k = scanner.scan()) tokens.push(scanner.getTokenText());
  return tokens.join(' ');
}

function docText(node) {
  return ts
    .getJSDocCommentsAndTags(node)
    .filter((d) => ts.isJSDoc(d))
    .map((d) => d.getText().replace(/\s+/g, ' ').trim())
    .join('\n');
}

function declarationKind(decl) {
  if (ts.isTypeAliasDeclaration(decl)) return 'type';
  if (ts.isInterfaceDeclaration(decl)) return 'interface';
  if (ts.isClassDeclaration(decl)) return 'class';
  if (ts.isFunctionDeclaration(decl)) return 'function';
  if (ts.isVariableDeclaration(decl)) return 'const';
  if (ts.isEnumDeclaration(decl)) return 'enum';
  if (ts.isModuleDeclaration(decl)) return 'namespace';
  return ts.SyntaxKind[decl.kind];
}

function declarationsOf(sf) {
  const out = [];
  for (const statement of sf.statements) {
    if (ts.isVariableStatement(statement)) out.push(...statement.declarationList.declarations);
    else if (statement.name && !ts.isModuleDeclaration(statement)) out.push(statement);
  }
  return out;
}

function memberName(m) {
  if (ts.isIndexSignatureDeclaration(m)) return '[index]';
  if (ts.isConstructorDeclaration(m) || ts.isConstructSignatureDeclaration(m)) return 'constructor';
  if (!m.name) return undefined;
  if (ts.isIdentifier(m.name) || ts.isStringLiteral(m.name) || ts.isNumericLiteral(m.name)) return m.name.text;
  if (ts.isPrivateIdentifier(m.name)) return undefined;
  return m.name.getText();
}

function memberKind(m) {
  if (ts.isMethodSignature(m) || ts.isMethodDeclaration(m)) return 'method';
  if (ts.isIndexSignatureDeclaration(m)) return 'index';
  if (ts.isConstructorDeclaration(m) || ts.isConstructSignatureDeclaration(m)) return 'constructor';
  if (ts.isGetAccessor(m) || ts.isSetAccessor(m)) return 'accessor';
  return 'property';
}

function isPrivate(m) {
  return (ts.getCombinedModifierFlags(m) & (ts.ModifierFlags.Private | ts.ModifierFlags.Protected)) !== 0;
}

function addMembers(prefix, owner, list) {
  for (const m of list) {
    if (ts.isCallSignatureDeclaration(m) || isPrivate(m)) continue;
    const name = memberName(m);
    if (name === undefined) continue;
    const path = owner + '.' + name;
    add(prefix + 'member:' + path, memberKind(m), m);
    if (m.type && (ts.isPropertySignature(m) || ts.isPropertyDeclaration(m))) {
      addLiterals(prefix, path, m.type);
      walkType(prefix, path, m.type);
    }
  }
}

function walkType(prefix, owner, node) {
  if (ts.isTypeLiteralNode(node)) addMembers(prefix, owner, node.members);
  else if (ts.isUnionTypeNode(node) || ts.isIntersectionTypeNode(node)) node.types.forEach((t) => walkType(prefix, owner, t));
  else if (ts.isParenthesizedTypeNode(node)) walkType(prefix, owner, node.type);
  else if (ts.isArrayTypeNode(node)) walkType(prefix, owner, node.elementType);
  else if (ts.isTypeReferenceNode(node) && node.typeArguments) node.typeArguments.forEach((t) => walkType(prefix, owner, t));
}

function stringLiterals(node) {
  while (ts.isParenthesizedTypeNode(node)) node = node.type;
  if (!ts.isUnionTypeNode(node)) return [];
  return node.types.filter((t) => ts.isLiteralTypeNode(t) && ts.isStringLiteral(t.literal)).map((t) => t.literal.text);
}

function addLiterals(prefix, owner, node) {
  const literals = stringLiterals(node);
  if (literals.length < 2) return;
  for (const literal of literals) add(prefix + 'enum:' + owner + '=' + literal, 'literal');
}

function addDeclaration(prefix, decl) {
  const name = decl.name.text;
  if (ts.isInterfaceDeclaration(decl) || ts.isClassDeclaration(decl)) addMembers(prefix, name, decl.members);
  if (ts.isTypeAliasDeclaration(decl)) {
    addLiterals(prefix, name, decl.type);
    walkType(prefix, name, decl.type);
  }
}

function resolved(symbol) {
  return symbol.flags & ts.SymbolFlags.Alias ? checker.getAliasedSymbol(symbol) : symbol;
}

function readEntry(prefix, sf) {
  const exported = new Set();
  const moduleSymbol = checker.getSymbolAtLocation(sf);
  for (const symbol of moduleSymbol ? checker.getExportsOfModule(moduleSymbol) : []) {
    const target = resolved(symbol);
    for (const decl of target.declarations ?? []) {
      if (ts.isModuleDeclaration(decl)) continue;
      add(prefix + 'export:' + symbol.name, declarationKind(decl), decl);
      exported.add(decl);
    }
  }
  for (const decl of declarationsOf(sf)) {
    if (!exported.has(decl)) add(prefix + 'decl:' + decl.name.text, declarationKind(decl), decl);
    addDeclaration(prefix, decl);
  }
}

function findAlias(sf, name) {
  return sf.statements.find((s) => ts.isTypeAliasDeclaration(s) && s.name.text === name);
}

function referenced(node) {
  const symbol = ts.isTypeReferenceNode(node) ? checker.getSymbolAtLocation(node.typeName) : undefined;
  return symbol ? resolved(symbol).declarations?.[0] : undefined;
}

function leaves(type) {
  return type.isUnion() ? type.types.flatMap(leaves) : [type];
}

function literalValues(type, property) {
  const symbol = type.getProperty(property);
  if (!symbol) return [];
  return leaves(checker.getTypeOfSymbol(symbol))
    .filter((t) => t.isStringLiteral())
    .map((t) => t.value);
}

function declarationOf(type) {
  return type.aliasSymbol?.declarations?.[0] ?? type.symbol?.declarations?.[0];
}

function readWire(sf) {
  const message = findAlias(sf, 'SDKMessage');
  for (const member of message ? message.type.types : []) {
    add('message:' + member.typeName.getText(), 'message', referenced(member) ?? member);
  }
  const requests = findAlias(sf, 'SDKControlRequestInner');
  for (const member of requests ? requests.type.types : []) {
    for (const subtype of literalValues(checker.getTypeFromTypeNode(member), 'subtype')) {
      add('wire.control_request:' + subtype, 'control_request', referenced(member) ?? member);
    }
  }
  const stdout = findAlias(sf, 'StdoutMessage');
  for (const leaf of stdout ? leaves(checker.getTypeFromTypeNode(stdout.type)) : []) {
    const subtypes = literalValues(leaf, 'subtype');
    for (const type of literalValues(leaf, 'type')) {
      for (const kind of subtypes.length ? subtypes.map((s) => type + '/' + s) : [type]) {
        add('wire.stdout:' + kind, 'stdout', declarationOf(leaf));
      }
    }
  }
}

const read = new Set();
for (const [entry, conditions] of entries) {
  const file = join(sdkDir, conditions.types);
  if (read.has(file)) continue;
  read.add(file);
  const sf = program.getSourceFile(file);
  if (!sf) throw new Error('no source file for ' + file);
  readEntry(entry === '.' ? '' : entry + ':', sf);
  if (entry === '.') readWire(sf);
}

const out = [...rows]
  .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
  .map(([id, row]) => ({ id, kind: row.kind, hash: hash(row.texts.join('\n')), ...(row.docs.length ? { doc: hash(row.docs.join('\n')) } : {}) }));
process.stdout.write(JSON.stringify(out) + '\n');
