export const artifactKeys = [
  'ArrowLeft',
  'ArrowUp',
  'ArrowDown',
  'ArrowRight',
  ' ',
  'Enter',
  'Escape',
] as const
export type ArtifactKey = (typeof artifactKeys)[number]

export const artifactKeyLabels: Record<ArtifactKey, { readonly shown: string; readonly name: string }> = {
  ArrowLeft: { shown: '←', name: 'Left arrow' },
  ArrowUp: { shown: '↑', name: 'Up arrow' },
  ArrowDown: { shown: '↓', name: 'Down arrow' },
  ArrowRight: { shown: '→', name: 'Right arrow' },
  ' ': { shown: 'Space', name: 'Space' },
  Enter: { shown: '⏎', name: 'Enter' },
  Escape: { shown: 'Esc', name: 'Escape' },
}

const keyCodes: Record<ArtifactKey, { readonly code: string; readonly keyCode: number }> = {
  ArrowLeft: { code: 'ArrowLeft', keyCode: 37 },
  ArrowUp: { code: 'ArrowUp', keyCode: 38 },
  ArrowDown: { code: 'ArrowDown', keyCode: 40 },
  ArrowRight: { code: 'ArrowRight', keyCode: 39 },
  ' ': { code: 'Space', keyCode: 32 },
  Enter: { code: 'Enter', keyCode: 13 },
  Escape: { code: 'Escape', keyCode: 27 },
}

export const keyScript = (key: ArtifactKey) => {
  const { code, keyCode } = keyCodes[key]
  const init = JSON.stringify({ key, code, bubbles: true, cancelable: true })
  return `(function(){var t=document.activeElement||document.body||document;['keydown','keyup'].forEach(function(type){var e=new KeyboardEvent(type,${init});Object.defineProperty(e,'keyCode',{get:function(){return ${keyCode}}});Object.defineProperty(e,'which',{get:function(){return ${keyCode}}});t.dispatchEvent(e)})})();true`
}

const artifactAddress = /^attn:\/\/artifact\/(art-[0-9a-z]+)\/?(?:#(.*))?$/

export const artifactLink = (url: string) => {
  const found = artifactAddress.exec(url)
  return found ? { artifactId: found[1]!, state: found[2] ?? '' } : null
}

export const artifactBaseUrl = (artifactId: string) => `https://${artifactId}/`

// The home refuses a version over 12 MiB (artifactsnap.MaxBytes): the Android WebView showed 14 MiB and went blank at
// 16 MiB (s-7qqgjf, phone-measurements.md).
export const maxArtifactBytes = 12 << 20

const attribute = (text: string) => text.replaceAll('&', '&amp;').replaceAll('"', '&quot;')

const viewports = /<meta\s[^>]*name\s*=\s*["']?viewport["']?[^>]*>/gi

const scriptText = (value: string) => JSON.stringify(value).replaceAll('<', '\\u003c')

export const artifactPage = (
  html: string,
  {
    policy,
    width,
    state,
  }: { readonly policy: string; readonly width: number | null; readonly state: string },
) => {
  const fitted = width === null ? html : html.replace(viewports, '')
  const first =
    `<meta http-equiv="Content-Security-Policy" content="${attribute(policy)}">` +
    (width === null ? '' : `<meta name="viewport" content="width=${width}">`) +
    (state === '' ? '' : `<script>history.replaceState(null,'','#'+${scriptText(state)})</script>`)
  const doctype = /^\s*<!doctype[^>]*>/i.exec(fitted)
  return doctype ? doctype[0] + first + fitted.slice(doctype[0].length) : first + fitted
}
