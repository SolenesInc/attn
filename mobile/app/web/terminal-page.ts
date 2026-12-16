import { execFileSync } from 'node:child_process'
import * as Fs from 'node:fs'
import * as Path from 'node:path'
import { build, type Rollup } from 'vite'

const root = import.meta.dirname
const output = Path.join(root, '../src/terminal/page.generated.ts')
const wasm = Path.join(root, '../../core/vendor/ghostty-vt/ghostty-vt.wasm')

const pageOf = (script: string) => `<!doctype html>
<html>
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, maximum-scale=1, user-scalable=no">
<style>
html, body { margin: 0; height: 100%; overflow: hidden; background: #1e1e1e; }
#terminal { position: fixed; inset: 0; }
.term-viewport { position: absolute; inset: 0; overflow: hidden; touch-action: none; -webkit-user-select: none; user-select: none; }
.term-stage { position: absolute; left: 0; top: 0; transform-origin: 0 0; }
.term-stage canvas { display: block; }
.term-text { position: absolute; left: 0; top: 0; color: transparent; -webkit-user-select: text; user-select: text; }
.term-text div { position: absolute; left: 0; white-space: break-spaces; word-break: break-all; line-break: anywhere; }
.term-text ::selection { color: transparent; background: rgba(110, 168, 255, 0.45); }
</style>
</head>
<body>
<div id="terminal"></div>
<script>${script.replaceAll('</script', '<\\/script')}</script>
</body>
</html>
`

execFileSync('bash', [Path.join(root, '../../../scripts/ensure-ghostty-vt-wasm.sh'), wasm], {
  stdio: ['ignore', 'ignore', 'inherit'],
})
const result = (await build({
  configFile: false,
  logLevel: 'warn',
  root,
  resolve: { dedupe: ['effect', '@noble/curves', '@noble/hashes'] },
  build: {
    write: false,
    target: 'es2022',
    minify: true,
    assetsInlineLimit: () => true,
    lib: { entry: Path.join(root, 'terminal.ts'), formats: ['iife'], name: 'terminal' },
  },
})) as ReadonlyArray<Rollup.RollupOutput>
const chunks = result.flatMap((bundle) => bundle.output)
const script = chunks.find((chunk): chunk is Rollup.OutputChunk => chunk.type === 'chunk')
const strays = chunks.filter((chunk) => chunk !== script).map((chunk) => chunk.fileName)
if (script === undefined || strays.length > 0) {
  throw new Error(`the terminal page must build to one inline script, but it also built ${strays.join(', ')}`)
}
const page = pageOf(script.code)
Fs.writeFileSync(output, `export const terminalPage = ${JSON.stringify(page)}\n`)
console.log(`${Path.relative(process.cwd(), output)}: ${(page.length / 1024).toFixed(0)} KiB`)
