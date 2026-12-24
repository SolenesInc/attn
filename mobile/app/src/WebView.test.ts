import { describe, expect, it } from 'vitest'
import { dark } from './ui'
import { diagramPage, galleryPage, rendererPage, zoomPage } from './WebView'

// HTML ends a script at its closing tag in any case.
const scriptsOf = (html: string) =>
  [...html.matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script[\s/>]/gi)].map(
    ([, attributes = '', text = '']) => ({
      attributes,
      text,
    }),
  )

const drawnBy = (html: string) => {
  const drawn: Array<string> = []
  const mermaid = {
    initialize: () => {},
    render: async (_: string, code: string) => {
      drawn.push(code)
      return { svg: '' }
    },
  }
  new Function('mermaid', 'post', scriptsOf(html).at(-1)!.text)(mermaid, () => {})
  return drawn
}

const policyOf = (html: string) =>
  /<meta http-equiv="Content-Security-Policy" content="([^"]*)">/.exec(
    html.split(/<(?:script|style)\b/i)[0]!,
  )?.[1]

const svg = '<svg viewBox="0 0 10 10"></svg>'
const escapes = '</SCRIPT><script>fetch("https://attn.example")</script>'
const pages = {
  renderer: rendererPage('graph TB', false),
  diagram: diagramPage(svg, 'white'),
  zoom: zoomPage(svg, 'white'),
  gallery: galleryPage({ pictures: [{ url: 'data:image/png;base64,', name: escapes }], at: 0 }, dark),
}

describe('the pages that attn shows in a web view', () => {
  it.each([escapes, '</script>', '</ScRiPt >', '<!--<script>', '${post(1)} `\'"\\'])(
    'hands %s to the diagram renderer as text',
    (label) => {
      const code = `graph TB\n  a["${label}"]`
      const html = rendererPage(code, false)
      expect(scriptsOf(html)).toHaveLength(scriptsOf(pages.renderer).length)
      expect(scriptsOf(html).at(-1)!.text).not.toMatch(/<!--|<\/?script/i)
      expect(drawnBy(html)).toEqual([code])
    },
  )

  const itsOwn = expect.stringMatching(/^'nonce-[0-9a-f]{32}'$/)
  it.each([
    ['renderer', itsOwn],
    ['diagram', "'none'"],
    ['zoom', "'none'"],
    ['gallery', itsOwn],
  ] as const)('reaches no network from the %s page', (name, scripts) => {
    const directives = Object.fromEntries(
      policyOf(pages[name])!
        .split('; ')
        .map((directive) => [directive.split(' ')[0], directive.split(' ').slice(1).join(' ')]),
    )
    expect(directives).toEqual({
      'default-src': "'none'",
      'script-src': scripts,
      'style-src': "'unsafe-inline'",
      'img-src': 'data:',
      'form-action': "'none'",
      'base-uri': "'none'",
    })
  })

  it.each(['renderer', 'gallery'] as const)('lets only its own scripts run on the %s page', (name) => {
    const nonce = /'nonce-([0-9a-f]+)'/.exec(policyOf(pages[name])!)![1]
    for (const { attributes } of scriptsOf(pages[name]))
      expect(attributes).toMatch(new RegExp(`nonce="${nonce}"|type="application/json"`))
  })
})
