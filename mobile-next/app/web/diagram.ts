import * as Fs from 'node:fs'
import { createRequire } from 'node:module'
import * as Path from 'node:path'

const root = import.meta.dirname
const output = Path.join(root, '../src/diagram/mermaid.generated.ts')
const script = Fs.readFileSync(createRequire(import.meta.url).resolve('mermaid/dist/mermaid.min.js'), 'utf8')
Fs.mkdirSync(Path.dirname(output), { recursive: true })
Fs.writeFileSync(output, `export const mermaidScript = ${JSON.stringify(script)}\n`)
console.log(`${Path.relative(process.cwd(), output)}: ${(script.length / 1024).toFixed(0)} KiB`)
