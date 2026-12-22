import * as Fs from 'node:fs'
import * as Path from 'node:path'

const output = Path.join(import.meta.dirname, '../src/chat/shows.generated.ts')
const shows = process.env['ATTN_PHONE_CHATS'] === '1'
Fs.writeFileSync(output, `export const showsChats: boolean = ${shows}\n`)
console.log(`${Path.relative(process.cwd(), output)}: chats ${shows ? 'on' : 'off'}`)
