import * as Fs from 'node:fs'
import * as Path from 'node:path'

const root = import.meta.dirname
const tile = Path.join(root, '../../../internal/viewlang/testdata/v1/tiles/board.luau')
const output = Path.join(root, '../src/tileProof/proof.generated.ts')
const proof = process.env['ATTN_TILE_PROOF'] === '1'
const board = { file: 'board.luau', source: Fs.readFileSync(tile, 'utf8') }
Fs.mkdirSync(Path.dirname(output), { recursive: true })
Fs.writeFileSync(output, `export const tileProof = ${proof}\nexport const board = ${JSON.stringify(board)}\n`)
console.log(`${Path.relative(process.cwd(), output)}: tile proof ${proof ? 'on' : 'off'}`)
