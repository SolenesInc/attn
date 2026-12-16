import { execFileSync } from 'node:child_process'
import * as Fs from 'node:fs'
import * as Path from 'node:path'

const root = import.meta.dirname
const native = Path.join(root, '../../../native/crates')
const output = Path.join(root, '../src/roleIcons.generated.ts')

const svg = (view: string, width: string, body: string) =>
  `<svg xmlns="http://www.w3.org/2000/svg" width="${view}" height="${view}" viewBox="0 0 ${view} ${view}">` +
  `<g fill="none" stroke="#000" stroke-width="${width}" stroke-linecap="round" stroke-linejoin="round">` +
  `${body.replaceAll('currentColor', '#000')}</g></svg>`

export const macRoleIconSources = (): Record<string, string> => {
  const roles = Fs.readFileSync(Path.join(native, 'attn-app/src/desktop/role_icon.rs'), 'utf8')
  const icons = Fs.readFileSync(Path.join(native, 'attn-ui/src/icon.rs'), 'utf8')
  const sources: Record<string, string> = {}
  for (const [, name, body] of roles.matchAll(/stroked!\(\s*"role-([a-z]+)",\s*r#"(.*?)"#\s*\)/gs)) {
    if (name !== 'chain') sources[name!] = svg('16', '1.5', body!)
  }
  const crew = /CREW_SUN,\s*([\d.]+),\s*"([\d.]+)",\s*r#"(.*?)"#/s.exec(icons)
  if (crew === null || Object.keys(sources).length === 0) throw new Error('the Mac role icons moved')
  sources['crew'] = svg(String(Number(crew[1])), crew[2]!, crew[3]!)
  return sources
}

if (process.argv[1] === import.meta.filename) {
  const sources = macRoleIconSources()
  const images: Record<string, string> = JSON.parse(
    execFileSync('xcrun', ['swift', Path.join(root, 'role-icons.swift')], {
      input: JSON.stringify(sources),
      encoding: 'utf8',
    }),
  )
  const entries = Object.keys(sources).map(
    (name) =>
      `  ${name}: {\n    source:\n      '${sources[name]}',\n` +
      `    uri: 'data:image/png;base64,${images[name]}',\n  },\n`,
  )
  Fs.writeFileSync(output, `export const roleIcons = {\n${entries.join('')}} as const\n`)
  console.log(`${Path.relative(process.cwd(), output)}: ${entries.length} icons`)
}
