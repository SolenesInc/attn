package script

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"flag"
	"io/fs"
	"os"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/catalog"
)

var updateCorpus = flag.Bool("update", false, "write testdata/corpus.jsonl from what the engine answers")

const corpusPath = "testdata/corpus.jsonl"

// corpusCase is one script and everything that went in and out of its run. The Rust engine in rust/attn-script reads the same file.
type corpusCase struct {
	Name      string     `json:"name"`
	Source    string     `json:"source"`
	Functions []string   `json:"functions"`
	Limits    Limits     `json:"limits"`
	Search    bool       `json:"search,omitempty"`
	Exchanges []exchange `json:"exchanges,omitempty"`
	Want      Output     `json:"want"`
}

type exchange struct {
	Call      string `json:"call,omitempty"`
	Args      string `json:"args,omitempty"`
	ArgsBytes int    `json:"args_bytes,omitempty"`
	Answer    Answer `json:"answer"`
}

const recordedArgs = 10_000 // Longer arguments are recorded by their length: a case of the arguments limit sends 3 MB.

func exchanged(call string, args json.RawMessage, answer Answer) exchange {
	if len(args) > recordedArgs {
		return exchange{Call: call, ArgsBytes: len(args), Answer: answer}
	}
	return exchange{Call: call, Args: string(args), Answer: answer}
}

func corpusAnswer(name string, _ json.RawMessage) Answer {
	switch name {
	case "seed_harvest":
		return Answer{Refusal: &Refusal{Code: "open_ask", Message: "seed s-a2 has an open ask", Fix: "Close the ask."}}
	case "seed_wither":
		return Answer{Refusal: &Refusal{Code: "usage", Message: "say <why> & when", Command: "seed_wither_now"}}
	case "guide":
		return Answer{Text: "# Guide"}
	case "presence":
		return Answer{}
	case "tell":
		return Answer{JSON: "{broken"}
	}
	return Answer{JSON: `{"id":"s-n1","notes":[1,2]}`}
}

func runCorpusCase(c corpusCase) corpusCase {
	c.Exchanges = nil
	index := catalog.NewSearchIndex([]catalog.SearchDoc{
		{Name: "seed_wait", Family: "seed", Effect: catalog.EffectAct, Signature: "seed_wait({seed})", Summary: "wait on a seed"},
		{Name: "seed_check_add", Family: "seed", Effect: catalog.EffectRecord, Signature: "seed_check_add({seed})", Summary: "add a check"},
		{Name: "settings_get", Family: "settings", Effect: catalog.EffectRead, Signature: "settings_get()", Summary: "get a setting"},
		{Name: "settings_list", Family: "settings", Effect: catalog.EffectRead, Signature: "settings_list()", Summary: "list settings"},
	})
	job := Job{Source: c.Source, Functions: c.Functions, Limits: c.Limits}
	if c.Search {
		job.Search = func(args json.RawMessage) Answer {
			var options catalog.SearchOptions
			answer := Answer{}
			if err := json.Unmarshal(args, &options); err != nil {
				answer.Refusal = &Refusal{Code: "usage", Message: "search could not read its options", Command: "search"}
			} else {
				found, _ := json.Marshal(index.Search(options))
				answer.JSON = string(found)
			}
			c.Exchanges = append(c.Exchanges, exchanged("", args, answer))
			return answer
		}
	}
	c.Want = Run(context.Background(), job, func(name string, args json.RawMessage) Answer {
		answer := corpusAnswer(name, args)
		c.Exchanges = append(c.Exchanges, exchanged(name, args, answer))
		return answer
	})
	return c
}

func encodeCorpusCase(t *testing.T, c corpusCase) []byte {
	t.Helper()
	var line bytes.Buffer
	if err := newEncoder(&line).Encode(c); err != nil {
		t.Fatal(err)
	}
	return line.Bytes()
}

func TestTheSharedCorpusIsWhatTheEngineAnswers(t *testing.T) {
	t.Parallel()
	recorded := map[string][]byte{}
	file, err := os.ReadFile(corpusPath)
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		t.Fatal(err)
	}
	for line := range bytes.Lines(file) {
		var c corpusCase
		if err := json.Unmarshal(line, &c); err != nil {
			t.Fatal(err)
		}
		recorded[c.Name] = line
	}

	inputs := corpusInputs()
	answered := make([][]byte, len(inputs))
	t.Run("cases", func(t *testing.T) {
		for i, input := range inputs {
			answered[i] = recorded[input.Name]
			t.Run(input.Name, func(t *testing.T) {
				t.Parallel()
				answered[i] = encodeCorpusCase(t, runCorpusCase(input))
				if want := recorded[input.Name]; !*updateCorpus && !bytes.Equal(answered[i], want) {
					t.Errorf("the run was\n%swhere %s has\n%s\nrun this test with -update when the change is meant", answered[i], corpusPath, want)
				}
			})
		}
	})
	if *updateCorpus {
		if err := os.WriteFile(corpusPath, bytes.Join(answered, nil), 0o644); err != nil {
			t.Fatal(err)
		}
		return
	}
	if len(recorded) != len(inputs) {
		t.Errorf("%s has %d cases, want %d: run this test with -update", corpusPath, len(recorded), len(inputs))
	}
}

const stealHost = `const stolen = (run) => {
  let host;
  Error.prepareStackTrace = (e, sites) => { host = sites[0].getFunction(); return '' };
  try { run() } catch (e) { e.stack }
  Error.prepareStackTrace = undefined;
  return host;
};
const call = stolen(() => seed_show({toJSON() {}}));
const searchHost = stolen(() => search({toJSON() {}}));
`

const stealLog = `const map = Array.prototype.map;
Array.prototype.map = () => ({join: () => ({toJSON() {}})});
let log;
Error.prepareStackTrace = (e, sites) => { log = sites[0].getFunction(); return '' };
try { console.log('x') } catch (e) { e.stack }
Array.prototype.map = map;
Error.prepareStackTrace = undefined;
`

func corpusInputs() []corpusCase {
	functions := []string{"seed_show", "seed_note", "seed_harvest", "seed_wither", "guide", "presence", "tell"}
	var cases []corpusCase
	add := func(name, source string) *corpusCase {
		cases = append(cases, corpusCase{Name: name, Source: source, Functions: functions, Limits: DefaultLimits, Search: true})
		return &cases[len(cases)-1]
	}
	const short = 100 * time.Millisecond

	// The cases of cmd/attnd/run_script_stack_test.go, which runs them through the attnd binary.
	add("commands, a result, console.log and return", `const s = await seed_show({seed: 's-a1'});
console.log('notes', s.notes, 2n);
console.error(guide());
return s.id`)
	add("an object returned", "return {a: [1, 'x']}")
	add("nothing returned", "seed_note({text: 'x'})")
	add("an endless loop", `let i = 0;
while (true) i++`).Limits.Compute = short
	add("an endless loop inside a try, after an await", `await null;
try {
  for (;;) {}
} catch { return 'caught' }`).Limits.Compute = short
	add("a regular expression that backtracks", "return /^(a+)+$/.test('a'.repeat(40) + 'b')").Limits.Compute = short
	add("an endless allocation", `const a = [];
for (;;) a.push({x: [1, 2, 3]})`)
	add("an endless allocation the script catches", `try {
  const a = [];
  for (;;) a.push({x: [1, 2, 3]});
} catch (e) { return 'fallback' }`)
	add("an endless allocation whose promise the script catches", `return (async () => {
  const a = [];
  for (;;) a.push({x: [1, 2, 3]});
})().catch(() => 'fallback')`)
	add("a built-in past the memory limit that the script catches", "try { JSON.parse('[' + '[1],'.repeat(3e6) + '1]') } catch { return 'fallback' }")
	add("null thrown", "throw null")
	add("an endless recursion", `const f = () => f() + 1;
f()`)
	add("an endless recursion the script catches", `const f = () => f() + 1;
try { f() } catch (e) { return e.name }`)
	add("a script that looks for another world", `const found = ['require', 'fetch', 'SharedArrayBuffer', 'std', 'os', 'setTimeout', 'setInterval', 'process', 'WebAssembly', 'Worker'].filter((name) => name in globalThis);
for (const name of ['std', 'os', 'qjs:std', 'qjs:os', 'fs', './x.js']) {
  try { await import(name); found.push(name) } catch {}
}
return [found, typeof Date.now(), typeof Math.random()]`)
	add("a refused command caught with try", `try {
  seed_harvest({seed: 's-a2'});
} catch (e) {
  console.log(e.name, e.code, e.message, e.fix, e.command);
}
return seed_show({}).id`)
	add("a refused command left uncaught", `seed_note({text: 'x'});

seed_harvest({seed: undefined, reason: 'Shipped'});
seed_note({text: 'y'})`)
	add("a refused command in a promise nothing awaits", `['s-a2'].forEach(async (seed) => {
  seed_harvest({seed});
});
return 'all harvested'`)
	add("a name that is no command", `
seed_notes({text: 'x'})`)
	add("an error after console.log", `console.log('before');
null.x`)
	add("a script that does not parse", `const x = 1;
if (x) {`)
	add("an object thrown", "throw {a: 1}")
	add("an object rejected in a promise nothing awaits", `Promise.reject({a: 1});
return 'done'`)
	add("an endless allocation in a promise nothing awaits", `(async () => {
  await null;
  const a = [];
  for (;;) a.push({x: [1, 2, 3]});
})()`)
	add("the host function called with nothing", stealHost+"call()")
	add("the log function called with text that is not JSON", stealLog+"log('x')")
	add("a promise nothing resolves", "await new Promise(() => {})")

	// The cases of search_test.go.
	add("search with a string, with options and by family", `const byString = search("seed wait");
const byOptions = search({query: "check", family: "seed", limit: 3});
const browse = search({family: "settings"});
return {
  first: byString.items[0].name,
  options: byOptions.items.map((item) => item.name),
  browse: browse.items.map((item) => item.name),
  has: "search" in globalThis && typeof search === "function",
  enumerable: Object.keys(globalThis).includes("search"),
};`)
	add("search called wrongly", `const errors = [];
for (const call of [
  () => search(123),
  () => search(null),
  () => search(["seed"]),
  () => search("a", "b"),
  () => search({toJSON() {}}),
  () => search({toJSON() { return null }}),
  () => search(new Date(0)),
]) {
  try { call(); errors.push("ok") } catch (e) { errors.push(e.name + ": " + e.message) }
}
return errors;`)
	add("search where it is not offered", `search("seed")`).Search = false
	add("search past the limit of arguments", `search("x".repeat(20 << 20))`)
	add("the search host function called directly", stealHost+`const results = [];
try { searchHost() } catch (e) { results.push(e.name, e.message) }
try { searchHost("{") } catch (e) { results.push(e.name, e.message) }
results.push(JSON.parse(searchHost("7")).refusal, JSON.parse(searchHost("null")).refusal);
return results;`)
	add("names close to a command", `const near = [];
for (const run of [() => seedNotes(), () => harvest_seed(), () => zzzz_unrelated()]) {
  try { run() } catch (e) { near.push(e.message) }
}
console.log(near);
harvest_seed({})`)
	add("a name close to nothing", "zzzz_unrelated_fn({})")
	add("a name that is not defined, with no commands", "seed_show({})").Functions = []string{}

	// What a script returns.
	add("text returned with every kind of character", `return 'é \u{2028} 😀 \u{d800} \x00 <b>&"\\\n\t\x01'`)
	add("undefined returned", "return undefined")
	add("null returned", "return null")
	add("empty text returned", "return ''")
	add("a number that JSON lacks returned", "return NaN")
	add("a function returned", "return seed_show")
	add("a symbol returned", "return Symbol('s')")
	add("a BigInt returned", "return 12345678901234567890n")
	add("an error returned", "return new RangeError('out')")
	add("a map and a date returned", "return {map: new Map([[1, 2]]), date: new Date(0), typed: new Uint8Array(2)}")
	add("a cyclic object returned", `const a = {};
a.a = a;
return a`)
	add("a BigInt inside an object returned", "return {n: 1n}")
	add("a promise returned", "return Promise.resolve([1])")
	add("a thenable returned", "return {then(resolve) { resolve('then') }}")
	add("text past the limit returned", "return 'aé😀'.repeat(20000)")
	add("text at the limit returned", "return 'x'.repeat(55000)")
	add("text returned after String was replaced", `globalThis.String = () => 5;
return 1n`)

	// What a script logs.
	add("every kind of value logged", `console.log(undefined, null, true, 1.5, -0, 'x', 1n, {a: undefined}, [undefined], () => 1);
console.info();
console.warn('');
console.debug('a\nb\n');
console.log(new TypeError('t'))`)
	add("half a character logged", `console.log('\u{d83d}', '😀', '\u{dc00}\x00')`)
	add("logs past the limit", `for (let i = 0; i < 10; i++) console.log(String(i).repeat(9000));
return 'done'`)
	add("logs that end at the limit", `console.log('x'.repeat(54999));
console.log('');
console.log('y')`)
	add("logs and a result past the limit", `console.log('x'.repeat(60000));
return 'x'.repeat(55001)`)
	add("a BigInt inside a logged object", "console.log({n: 1n})")
	add("the log function called with JSON that is not text", stealLog+`log('null');
try { log('5') } catch (e) { console.log(e.message) }
try { log('"a" x') } catch (e) { console.log(e.message) }
try { log('"a', 'b') } catch (e) { console.log(e.message) }
log(' "spaced\\' + 'ud800" ')`)

	// What a script sends to commands.
	add("arguments of every kind", `seed_note({text: 'é \u{2028} 😀 \u{d800} \x00 <b>&', none: undefined, list: [undefined, NaN, -0, 1e21, 1e-7], date: new Date(0), nested: {a: {}}});
seed_note();
seed_note({toJSON() { return {from: 'toJSON'} }})`)
	add("arguments called wrongly", `const errors = [];
for (const run of [
  () => seed_note('x'),
  () => seed_note(null),
  () => seed_note([]),
  () => seed_note({}, {}),
  () => seed_note({n: 1n}),
  () => seed_note({toJSON() {}}),
  () => seed_note({toJSON() { return 7 }}),
  () => { const a = {}; a.a = a; seed_note(a) },
]) {
  try { run(); errors.push('ok') } catch (e) { errors.push(e.name + ': ' + e.message) }
}
return errors`)
	add("a positional argument left uncaught", `const id = 's-a1';

seed_show(id)`)
	add("arguments past the limit in one call", "seed_note({text: 'x'.repeat(9 << 20)})")
	add("arguments past the limit in several calls, caught", `let calls = 0;
try {
  for (;;) { seed_note({text: 'x'.repeat(3 << 20)}); calls++ }
} catch { return calls }`)
	add("arguments 500 deep", `let deep = {};
for (let i = 0; i < 500; i++) deep = {a: deep};
seed_note(deep);
return 'sent'`)
	add("arguments too deep for the stack", `let deep = {};
for (let i = 0; i < 20000; i++) deep = {a: deep};
seed_note(deep);
return 'sent'`)
	add("the host function called directly", stealHost+`const results = [];
const attempt = (...args) => { try { results.push(JSON.parse(call(...args))) } catch (e) { results.push(e.name + ': ' + e.message) } };
attempt('seed_show', ' { "a" : [ 1 , "b c" ] } ');
attempt('seed_show', '[1]');
attempt('seed_show', 'null');
attempt('seed_show', '{');
attempt('seed_show', '{"a":01}');
attempt('seed_show', '{"a":1e999}');
attempt('seed_show', '{"a":"\x01"}');
attempt('seed_show', '{"a":1} x');
attempt('seed_show', 5);
attempt('seed_show');
attempt('no_command', '{}');
attempt('no_command', '{');
attempt('seed_show\x00x', '{}');
attempt(5, '{}');
attempt('seed_show', '{}', 1);
attempt('seed_show', '{"a":"\u{d800} é"}');
return results`)

	// What a command answers.
	add("answers of every kind", "return [guide(), presence(), seed_show()]")
	add("an answer that is not JSON", "tell({})")
	add("a refusal that names another command, and one with no fix", `try { seed_wither({a: undefined, b: undefined}) } catch (e) { console.log(e) }
seed_wither({})`)
	add("a refusal made by the script", "throw new Refusal('mine', {code: 'c', message: 'm', fix: 'f'}, ['x'])")
	add("a refusal the script changed", `try { seed_harvest({}) } catch (e) {
  e.code = 5;
  throw e;
}`)
	add("an error that calls itself a refusal", `const e = new Error('m');
e.name = 'Refusal';
throw e`)
	add("a refusal rejected with a long message", "throw new Refusal('mine', {code: 'c', message: 'x'.repeat(20001)}, [])")
	add("a command replaced by the script", `globalThis.seed_show = () => 'mine';
return seed_show()`)
	add("a prototype that answers for every command", `Object.prototype.refusal = {code: 'c', message: 'm'};
seed_show({})`)

	// What a script throws.
	add("undefined thrown", "throw undefined")
	add("text thrown", "throw 'text'")
	add("half a character thrown", `throw '\u{d800}\x00x'`)
	add("a number thrown", "throw 1.50")
	add("a BigInt thrown", "throw 5n")
	add("a symbol thrown", "throw Symbol('s')")
	add("a function thrown", "throw () => 1")
	add("an array thrown", "throw [1, undefined]")
	add("a cyclic object thrown", "throw (() => { const a = {}; a.a = a; return a })()")
	add("an object whose toJSON throws thrown", "throw {toJSON() { throw new Error('no') }}")
	add("an error with a cause", "throw new Error('outer', {cause: new Error('inner')})")
	add("an error of the script's own class", `class Mine extends Error { name = 'Mine' }

throw new Mine('m')`)
	add("an error with no message", "throw new Error()")
	add("an error whose name and message are not text", `const e = new Error('x');
e.name = {toString: () => 'N'};
e.message = [1, 2];
throw e`)
	add("an error with undefined fields", `const e = new Error('x');
e.name = undefined;
e.message = undefined;
Object.defineProperty(e, 'stack', {value: undefined});
throw e`)
	add("an error whose fields throw", `const e = new Error('x');
for (const field of ['name', 'message', 'stack']) Object.defineProperty(e, field, {get() { throw new Error('no') }});
throw e`)
	add("an error whose name throws as text", `const e = new Error('kept');
e.name = {toString() { throw 1 }};
throw e`)
	add("an error with a NUL and half a character", `throw new Error('a\u{d800}b\x00c')`)
	add("an error with a long message", "throw new Error('x'.repeat(30000))")
	add("an error at a line past the script", `const e = new Error('x');
e.stack = 'at <input>:99999999999999999999';
throw e`)
	add("an error at no line", `const e = new Error('x');
e.stack = 'at <input>:x';
throw e`)
	add("an error with no stack", `Error.stackTraceLimit = 0;
throw new Error('x')`)
	add("an error whose stack is not text", `Error.prepareStackTrace = () => 7;
throw new Error('x')`)
	add("an error in a function called by a built-in", `const check = (x) => {
  if (x > 1) throw new Error('big');
};
[1, 2].forEach(check)`)
	add("an error in evaluated code", `


eval('1;\n2;\nnull.x')`)
	add("an error in a made function", `


new Function('a', 'return a.b.c')({})`)
	add("an AggregateError", "await Promise.any([Promise.reject(1)])")
	add("a DOMException", "atob('*')")
	add("an error object from Object.create", "throw Object.create(Error.prototype)")
	add("a proxy of an error thrown", "throw new Proxy(new Error('x'), {})")

	// Scripts that do not parse, or that leave their function.
	add("an import statement", "import x from 'y'")
	add("an export statement", "export const x = 1")
	add("text that is not closed", "return 'x")
	add("a bracket too many", "return 1 }")
	add("a closed function and more", "}); globalThis.x = 5; (async () => { return x")
	add("a comment that is not closed", "return 1 /* x")
	add("a comment at the end", "return 1 // x")
	add("an empty script", "")
	add("a redeclared name", `let a;
let a;`)
	add("a strict error", `'use strict';
undeclared = 1`)
	add("a sloppy global", `made = 1;
return globalThis.made`)
	add("a dynamic import left uncaught", "await import('x')")

	// Promises.
	add("a rejection handled later", `const p = Promise.reject(new Error('late'));
await null;
await null;
p.catch(() => {});
return 'done'`)
	add("two rejections nothing handles", `Promise.reject(new Error('one'));

Promise.reject('two');
return 'done'`)
	add("a rejection nothing handles beside an error", `Promise.reject('one');
throw new Error('two')`)
	add("a rejection nothing handles beside a promise nothing resolves", `Promise.reject('one');
await new Promise(() => {})`)
	add("the first of two rejections handled", `const a = Promise.reject('one');
Promise.reject('two');
a.catch(() => {});
return 'done'`)
	add("a rejection with undefined", `Promise.reject();
return 'done'`)
	add("Promise removed", `Promise = undefined;
return 1`)
	add("a rejection nothing handles before Promise is removed", "Promise.reject(new Error('first'));\nPromise = undefined;\nreturn 1")
	// On arm64 the stack holds 478 calls in Go and 486 in Rust; on x86-64, 694 and 695.
	add("a recursion near the stack limit", "const f = (n) => n ? 1 + f(n - 1) : 0;\nreturn f(460)")
	add("Promise.resolve that throws", `Promise.resolve = () => { throw 5 };
return 1`)
	add("Promise.resolve that gives a number", `Promise.resolve = () => 5;
return 1`)
	add("Promise.resolve that gives a rejection", `Promise.resolve = () => Promise.reject('mine');
return 1`)
	add("then replaced", `Promise.prototype.then = () => 5;
return 1`)
	add("work after the return", `(async () => { for (let i = 0; i < 5; i++) await null; console.log('after') })();
return 'done'`)
	add("an async generator", `async function* g() { yield 1; yield 2 }
const all = [];
for await (const x of g()) all.push(x);
return all`)

	// The limits.
	add("an endless loop of promises", `const again = () => { Promise.resolve().then(again) };
again();
await new Promise(() => {})`).Limits.Compute = short
	add("an endless loop left by finally", "try { for (;;); } finally { return 'finally' }").Limits.Compute = short
	add("an endless loop in a promise nothing awaits", `(async () => { await null; for (;;); })();
return 'done'`).Limits.Compute = short
	add("an endless loop in toJSON of the result", "return {toJSON() { for (;;); }}").Limits.Compute = short
	add("an endless loop in the message of an error", `const e = new Error('x');
Object.defineProperty(e, 'message', {get() { for (;;); }});
throw e`).Limits.Compute = short
	add("an endless loop in a sort", "[3, 2, 1].sort(() => { for (;;); })").Limits.Compute = short
	add("an endless loop between logs", `console.log('before');
for (;;);`).Limits.Compute = short
	add("cyclic garbage past the memory limit", `for (let i = 0; i < 3e6; i++) { const a = {}; a.a = a }
return 'done'`)
	add("garbage without cycles past the memory limit", `let last;
for (let i = 0; i < 1e6; i++) last = {i, text: 'x' + i};
return last`)
	add("one text past the memory limit", "return 'x'.repeat(100 << 20).length")
	add("one buffer past the memory limit, caught", "try { new Uint8Array(70 << 20) } catch (e) { return String(e) }")
	add("a buffer within the memory limit", "return new Uint8Array(40 << 20).length")
	add("a smaller memory limit", `const a = [];
for (;;) a.push([])`).Limits.Memory = 8 << 20
	add("a memory limit in KB", `const a = [];
for (;;) a.push([])`).Limits.Memory = 1500 << 10
	add("a larger compute limit", "for (;;);").Limits.Compute = 1500 * time.Millisecond
	add("a smaller stack limit", `const f = () => f() + 1;
f()`).Limits.Stack = 128 << 10
	add("an endless recursion in a promise nothing awaits", `const f = () => f() + 1;
(async () => { await null; f() })();
return 'done'`)
	add("an endless recursion through a sort", `const f = () => [2, 1].sort(f);
f()`)
	add("an endless recursion through a command", `const a = {toJSON() { return seed_show(a) }};
seed_show(a)`)
	add("an endless recursion that ends in a finally", `const f = () => { try { f() } finally { return 1 } };
return f()`)
	add("a RangeError of the script's own", "throw new RangeError('Maximum call stack size exceeded')")
	add("a deep object made into JSON", `let deep = {};
for (let i = 0; i < 1e5; i++) deep = {a: deep};
try { return JSON.stringify(deep).length } catch (e) { return e.name + ': ' + e.message }`)
	add("a deep regular expression", "try { return new RegExp('('.repeat(20000) + ')'.repeat(20000)).test('') } catch (e) { return e.name + ': ' + e.message }")

	// What the engine offers.
	add("the names a script can see", "return Object.getOwnPropertyNames(globalThis).sort()")
	add("the ways to block a thread", "try { return Atomics.wait(new Int32Array(new ArrayBuffer(8)), 0, 0, 10) } catch (e) { return e.name + ': ' + e.message }")
	add("newer parts of the language", `return [Object.groupBy([1, 2, 3], (x) => x % 2 ? 'odd' : 'even'), [3, 1].toSorted(), 'a-b'.replaceAll('-', '+'), /(?<y>\d+)(?<=1)/.exec('x21')?.groups.y, /[\p{L}--[a-z]]/v.test('É'), new Set([1, 2]).union(new Set([3])).size, await Array.fromAsync([Promise.resolve(1)]), typeof structuredClone]`)
	add("numbers and dates as text", "return [0.1 + 0.2, 1e21, 123456789012345680000, 5e-324, (25).toString(2), (0.000001234).toString(), (1.005).toFixed(2), new Date(1766500000000).toISOString(), Date.UTC(2026, 1, 30), 'ß'.toUpperCase(), 'İ'.toLowerCase().length, ['b', 'a', 'Z'].sort(), 'a'.localeCompare('b')]")
	return cases
}
