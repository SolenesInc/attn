import { execFileSync } from 'node:child_process'
import * as Fs from 'node:fs'
import * as Path from 'node:path'

const root = import.meta.dirname
const native = Path.join(root, '../../../native/crates')

const svg = (view: string, width: string, body: string) =>
  `<svg xmlns="http://www.w3.org/2000/svg" width="${view}" height="${view}" viewBox="0 0 ${view} ${view}">` +
  `<g fill="none" stroke="#000" stroke-width="${width}" stroke-linecap="round" stroke-linejoin="round">` +
  `${body.replaceAll('currentColor', '#000')}</g></svg>`

const macIcons = () => Fs.readFileSync(Path.join(native, 'attn-ui/src/icon.rs'), 'utf8')

export const macRoleIconSources = (): Record<string, string> => {
  const icons = macIcons()
  const sources: Record<string, string> = {}
  for (const [, name, body] of icons.matchAll(/stroked!\(\s*"role-([a-z]+)",\s*r#"(.*?)"#\s*\)/gs)) {
    if (name !== 'chain') sources[name!] = svg('16', '1.5', body!)
  }
  const crew = /CREW_SUN,\s*([\d.]+),\s*"([\d.]+)",\s*r#"(.*?)"#/s.exec(icons)
  if (crew === null || Object.keys(sources).length === 0) throw new Error('the Mac role icons moved')
  sources['crew'] = svg(String(Number(crew[1])), crew[2]!, crew[3]!)
  return sources
}

const phoneIcons: Record<string, { readonly width: string; readonly body: string }> = {
  back: { width: '2', body: '<path d="M15 5l-7 7 7 7"/>' },
  previous: { width: '2.2', body: '<path d="M15 5l-7 7 7 7"/>' },
  find: {
    width: '1.8',
    body: '<circle cx="12" cy="12" r="3"/><path d="M12 3v4M12 17v4M3 12h4M17 12h4"/>',
  },
  files: {
    width: '1.8',
    body: '<path d="M3.5 18V6.5A1.5 1.5 0 015 5h4l2 2.5h8A1.5 1.5 0 0120.5 9v9a1.5 1.5 0 01-1.5 1.5H5A1.5 1.5 0 013.5 18z"/>',
  },
  chevron: { width: '2.2', body: '<path d="M9 5l7 7-7 7"/>' },
  down: { width: '2', body: '<path d="M12 5v14M6 13l6 6 6-6"/>' },
  copy: {
    width: '1.8',
    body: '<rect x="9" y="9" width="11" height="11" rx="2.5"/><path d="M5 15H4.5A1.5 1.5 0 013 13.5V4.5A1.5 1.5 0 014.5 3h9A1.5 1.5 0 0115 4.5V5"/>',
  },
  check: { width: '2.2', body: '<path d="M5 12.5l4.5 4.5L19 7.5"/>' },
  bell: { width: '1.8', body: '<path d="M6 16V11a6 6 0 0112 0v5l1.5 2h-15zM10 21h4"/>' },
  bellOff: { width: '1.8', body: '<path d="M6 16V11a6 6 0 0112 0v5l1.5 2h-15zM10 21h4M4 4l16 16"/>' },
  send: { width: '2.4', body: '<path d="M12 19V5M6 11l6-6 6 6"/>' },
  queue: {
    width: '1.9',
    body: '<path d="M10 6h10M10 12h10M10 18h10M4 4.5L5.5 4v4M4 11h2.2L4 14.5h2.3M4 17.5h2l-1 1.4c1.6 0 1.6 2.1-.8 2"/>',
  },
  play: { width: '2', body: '<path d="M8 5l11 7-11 7z"/>' },
  close: { width: '2', body: '<path d="M6 6l12 12M18 6L6 18"/>' },
  shrink: { width: '1.8', body: '<path d="M20 4l-6 6m0-5v5h5M4 20l6-6m0 5v-5H5"/>' },
  read: {
    width: '1.8',
    body: '<path d="M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12z"/><circle cx="12" cy="12" r="2.6"/>',
  },
  edit: { width: '1.8', body: '<path d="M4 20l1-4L16 5l3 3L8 19z"/>' },
  execute: { width: '1.8', body: '<path d="M5 7l5 5-5 5M13 17h6"/>' },
  tree: {
    width: '1.8',
    body: '<circle cx="6" cy="5" r="2"/><circle cx="6" cy="19" r="2"/><circle cx="18" cy="12" r="2"/><path d="M6 7v10M6 7c0 5 5 5 10 5"/>',
  },
  info: { width: '1.8', body: '<circle cx="12" cy="12" r="9"/><path d="M12 11v5M12 7.6v.1"/>' },
  search: { width: '1.8', body: '<circle cx="11" cy="11" r="6"/><path d="M20 20l-4.5-4.5"/>' },
  attach: {
    width: '1.8',
    body: '<path d="M20.5 11.5l-8.1 8.1a5 5 0 01-7.1-7.1l8.8-8.8a3.2 3.2 0 014.5 4.5l-8.8 8.8a1.5 1.5 0 01-2.1-2.1l8.1-8.1"/>',
  },
  photo: {
    width: '1.8',
    body: '<rect x="3.5" y="5" width="17" height="14" rx="2.5"/><circle cx="8.5" cy="9.5" r="1.4"/><path d="M4 16.5l4.8-4.5 3.6 3.4 2.8-2.6 4.8 4.2"/>',
  },
  camera: {
    width: '1.8',
    body: '<path d="M4 8.5A2 2 0 016 6.5h2l1.4-2h5.2L16 6.5h2a2 2 0 012 2V17a2 2 0 01-2 2H6a2 2 0 01-2-2V8.5z"/><circle cx="12" cy="12.5" r="3.2"/>',
  },
  paste: {
    width: '1.8',
    body: '<rect x="6" y="5" width="12" height="15" rx="2"/><path d="M9 5V4a1 1 0 011-1h4a1 1 0 011 1v1a1 1 0 01-1 1h-4a1 1 0 01-1-1z"/>',
  },
  retry: {
    width: '1.8',
    body: '<path d="M4 12a8 8 0 0113.6-5.7L20 8.5M20 4v4.5h-4.5M20 12a8 8 0 01-13.6 5.7L4 15.5M4 20v-4.5h4.5"/>',
  },
}

const macChatIcons = {
  agent: 'AGENT',
  fetch: 'BROWSER',
  plan: 'PLAN',
  other: 'PLUG',
  reasoning: 'BRAIN',
  steer: 'STEER',
  file: 'FILE',
  failed: 'FAILED',
  stopped: 'STOP',
  background: 'BACKGROUND',
  chat: 'MESSAGE',
}

export const chatIconSources = (): Record<string, string> => {
  const icons = macIcons()
  const sources = Object.fromEntries(
    Object.entries(phoneIcons).map(([name, { width, body }]) => [name, svg('24', width, body)]),
  )
  for (const [name, mac] of Object.entries(macChatIcons)) {
    const icon = new RegExp(`\\b${mac},\\s*([\\d.]+),\\s*"([\\d.]+)",\\s*r#"(.*?)"#`, 's').exec(icons)
    if (icon === null) throw new Error(`the Mac icon ${mac} moved`)
    sources[name] = svg(String(Number(icon[1])), icon[2]!, icon[3]!)
  }
  return sources
}

const seedStates = ['planted', 'growing', 'parked', 'harvested', 'withered', 'unknown']

export const seedIconSources = (): Record<string, string> => {
  const icons = macIcons()
  const width = /macro_rules! seed \{.*?stroke-width="([\d.]+)"/s.exec(icons)?.[1]
  return Object.fromEntries(
    seedStates.map((state) => {
      const body = new RegExp(`seed!\\(\\s*SEED_${state.toUpperCase()},\\s*r#"(.*?)"#`, 's').exec(icons)?.[1]
      if (width === undefined || body === undefined)
        throw new Error(`the Mac drawing of a ${state} seed moved`)
      return [state, svg('32', width, body)]
    }),
  )
}

const generate = (constant: string, sources: Record<string, string>, pixels: number) => {
  const output = Path.join(root, `../src/${constant}.generated.ts`)
  const images: Record<string, string> = JSON.parse(
    execFileSync('xcrun', ['swift', Path.join(root, 'icons.swift'), String(pixels)], {
      input: JSON.stringify(sources),
      encoding: 'utf8',
    }),
  )
  const entries = Object.keys(sources).map(
    (name) =>
      `  ${name}: {\n    source:\n      '${sources[name]}',\n` +
      `    uri: 'data:image/png;base64,${images[name]}',\n  },\n`,
  )
  Fs.writeFileSync(output, `export const ${constant} = {\n${entries.join('')}} as const\n`)
  console.log(`${Path.relative(process.cwd(), output)}: ${entries.length} icons`)
}

if (process.argv[1] === import.meta.filename) {
  generate('roleIcons', macRoleIconSources(), 48)
  // The largest chat icon is 24 pt, drawn at 3 pixels a point.
  generate('chatIcons', chatIconSources(), 72)
  // The largest seed drawing stands in a 22 pt heading, 25 pt, drawn at 3 pixels a point.
  generate('seedIcons', seedIconSources(), 75)
}
