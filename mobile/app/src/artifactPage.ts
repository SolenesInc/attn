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

const commentLayer = (nonce: string) =>
  `<script>(function(){"use strict";` +
  'var w=window,d=document,call=Function.prototype.call,' +
  'handler=w.webkit&&w.webkit.messageHandlers&&w.webkit.messageHandlers.ReactNativeWebView,' +
  'bridge=handler||w.ReactNativeWebView,post=call.bind(bridge.postMessage,bridge),' +
  'listen=call.bind(EventTarget.prototype.addEventListener),' +
  'stop=call.bind(Event.prototype.stopImmediatePropagation),prevent=call.bind(Event.prototype.preventDefault),' +
  'targetOf=call.bind(Object.getOwnPropertyDescriptor(Event.prototype,"target").get),' +
  'boxOf=call.bind(Element.prototype.getBoundingClientRect),append=call.bind(Element.prototype.append),' +
  'remove=call.bind(Element.prototype.remove),setAttribute=call.bind(Element.prototype.setAttribute),' +
  'json=JSON.stringify,round=Math.round,freeze=Object.freeze,define=Object.defineProperty,Promised=Promise,Failure=Error,' +
  'pending={},answers=0,' +
  'outline=d.createElement("attn-pick"),told="off";' +
  'if(d.currentScript)remove(d.currentScript);' +
  'var textOf=function(el){return String(el.innerText||el.value||el.placeholder||el.alt||el.getAttribute("aria-label")||"").slice(0,400)};' +
  'var pathOf=function(el){var path="";for(var i=0;i<3&&el&&el.localName;i++,el=el.parentElement)' +
  'path=el.localName+(el.id?"#"+el.id:el.classList[0]?"."+el.classList[0]:"")+(path&&" > "+path);return path};' +
  'listen(w,"pointerup",function(e){if((told!=="armed"&&told!=="marked")||!e.isTrusted)return;' +
  'var el=targetOf(e),r=boxOf(el);' +
  'setAttribute(outline,"style","position:absolute;z-index:2147483647;pointer-events:none;outline:2px solid #f5a524;background:#f5a52422;left:"+(r.left+w.scrollX)+"px;top:"+(r.top+w.scrollY)+"px;width:"+r.width+"px;height:"+r.height+"px");' +
  'append(d.documentElement,outline);' +
  `post('{"nonce":"${nonce}","pick":'+` +
  'json({text:textOf(el),path:pathOf(el),box:{x:round(r.left),y:round(r.top),width:round(r.width),height:round(r.height)},window:{width:round(w.innerWidth),height:round(w.innerHeight)}})' +
  `+'}')},true);` +
  '["pointerdown","pointerup","mousedown","mouseup","click","dblclick","auxclick","contextmenu","touchstart","touchend"].forEach(function(type){' +
  'listen(w,type,function(e){if(told==="off"||!e.isTrusted)return;stop(e);if(type!=="touchstart")prevent(e)},true)});' +
  'define(w,"attnComments",{value:freeze({set:function(layer){if(layer==="off"||layer==="armed")remove(outline);told=layer}})});' +
  'define(w,"attn",{value:freeze({answer:freeze(function(proposal){var p=proposal||{},id=++answers;' +
  'return new Promised(function(resolve,reject){pending[id]={resolve:resolve,reject:reject};' +
  `post(json({nonce:"${nonce}",answer:{id:id,question:p.question,choice:p.choice,text:p.text}}))})})})});` +
  'define(w,"attnAnswered",{value:freeze(function(id,refusal){var p=pending[id];if(!p)return;delete pending[id];' +
  'refusal===null?p.resolve():p.reject(new Failure(refusal))})})' +
  '})()</script>'

export type CommentLayer = 'off' | 'armed' | 'marked' | 'held'

export const layerScript = (layer: CommentLayer) =>
  `window.attnComments&&window.attnComments.set('${layer}');true`

export const answeredScript = (id: number, refusal: string | null) =>
  `window.attnAnswered&&window.attnAnswered(${id},${refusal === null ? 'null' : scriptText(refusal)});true`

export const artifactPage = (
  html: string,
  {
    policy,
    width,
    state,
    nonce,
  }: {
    readonly policy: string
    readonly width: number | null
    readonly state: string
    readonly nonce: string
  },
) => {
  const fitted = width === null ? html : html.replace(viewports, '')
  const first =
    `<meta http-equiv="Content-Security-Policy" content="${attribute(policy)}">` +
    (width === null ? '' : `<meta name="viewport" content="width=${width}">`) +
    commentLayer(nonce) +
    (state === '' ? '' : `<script>history.replaceState(null,'','#'+${scriptText(state)})</script>`)
  const doctype = /^\s*<!doctype[^>]*>/i.exec(fitted)
  return doctype ? doctype[0] + first + fitted.slice(doctype[0].length) : first + fitted
}
