import * as Fs from 'node:fs'
import * as Path from 'node:path'

const root = import.meta.dirname
const boardTile = Path.join(root, '../../../examples/modules/board/board.luau')
const pulseTile = Path.join(root, 'pulse.luau')
const cardTile = Path.join(root, 'card.luau')
const output = Path.join(root, '../src/tileProof/proof.generated.ts')
const proof = process.env['ATTN_TILE_PROOF'] === '1'
const board = Fs.readFileSync(boardTile, 'utf8')
const card = Fs.readFileSync(cardTile, 'utf8')
const pulse = Fs.readFileSync(pulseTile, 'utf8')
Fs.mkdirSync(Path.dirname(output), { recursive: true })
Fs.writeFileSync(
  output,
  `export const tileProof = ${proof}\nexport const board = ${JSON.stringify(board)}\nexport const pulse = ${JSON.stringify(pulse)}\nexport const card = ${JSON.stringify(card)}\n`,
)
console.log(`${Path.relative(process.cwd(), output)}: tile proof ${proof ? 'on' : 'off'}`)
