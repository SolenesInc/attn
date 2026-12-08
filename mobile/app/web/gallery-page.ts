import * as Fs from 'node:fs'
import * as Path from 'node:path'
import { build, type Rollup } from 'vite'

const root = import.meta.dirname
const output = Path.join(root, '../src/gallery/page.generated.ts')

const result = (await build({
  configFile: false,
  logLevel: 'warn',
  root,
  build: {
    write: false,
    target: 'es2022',
    minify: true,
    lib: { entry: Path.join(root, 'gallery.ts'), formats: ['iife'], name: 'gallery' },
  },
})) as ReadonlyArray<Rollup.RollupOutput>
const chunks = result.flatMap((bundle) => bundle.output)
const script = chunks.find((chunk): chunk is Rollup.OutputChunk => chunk.type === 'chunk')
const strays = chunks.filter((chunk) => chunk !== script).map((chunk) => chunk.fileName)
if (script === undefined || strays.length > 0) {
  throw new Error(`the gallery page must build to one inline script, but it also built ${strays.join(', ')}`)
}
Fs.mkdirSync(Path.dirname(output), { recursive: true })
Fs.writeFileSync(output, `export const galleryScript = ${JSON.stringify(script.code)}\n`)
console.log(`${Path.relative(process.cwd(), output)}: ${(script.code.length / 1024).toFixed(0)} KiB`)
