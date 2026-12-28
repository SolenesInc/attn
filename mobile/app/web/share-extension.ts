import * as Fs from 'node:fs'
import * as Path from 'node:path'
import { build, type Rollup } from 'vite'

const root = Path.join(import.meta.dirname, '..')
const [output] = process.argv.slice(2)
if (output === undefined) throw new Error('usage: node web/share-extension.ts <output file>')

const result = (await build({
  configFile: false,
  logLevel: 'warn',
  root,
  resolve: { dedupe: ['effect', '@noble/curves', '@noble/hashes'] },
  build: {
    write: false,
    target: 'safari17',
    minify: true,
    lib: { entry: Path.join(root, 'share-extension/link.ts'), formats: ['iife'], name: 'share' },
  },
})) as ReadonlyArray<Rollup.RollupOutput>
const chunks = result.flatMap((bundle) => bundle.output)
const script = chunks.find((chunk): chunk is Rollup.OutputChunk => chunk.type === 'chunk')
if (script === undefined || chunks.length > 1) throw new Error('the share extension must build to one script')
Fs.writeFileSync(output, script.code)
console.log(`${Path.relative(process.cwd(), output)}: ${(script.code.length / 1024).toFixed(0)} KiB`)
