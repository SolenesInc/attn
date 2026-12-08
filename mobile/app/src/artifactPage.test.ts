import { assert, describe, it } from '@effect/vitest'
import { Window } from 'happy-dom'
import { artifactPage, clearPickScript, pickScript } from './artifactPage'

const nonce = '5f3a9c0d1e2b4a6f'

const board =
  '<!doctype html><html><body><div class="as"><span class="mchips"><span class="mchip" id="oma">oma ×3</span></span></div></body></html>'

const open = (artifact: string) => {
  const window = new Window({ url: 'https://art-m0qake/', settings: { enableJavaScriptEvaluation: true } })
  const posted: Array<string> = []
  Object.assign(window, { ReactNativeWebView: { postMessage: (data: string) => posted.push(data) } })
  window.document.write(
    artifactPage(artifact, { policy: "default-src 'unsafe-inline'", width: null, state: '', nonce }),
  )
  const run = (script: string) => window.eval(script) as unknown
  const tap = (selector: string, { trusted }: { readonly trusted: boolean }) => {
    const up = new window.PointerEvent('pointerup', { bubbles: true })
    if (trusted) Object.defineProperty(up, 'isTrusted', { value: true })
    window.document.querySelector(selector)!.dispatchEvent(up)
  }
  return { window, posted, run, tap }
}

describe('the comment layer in an artifact page', () => {
  it("reports the next real tap after attn arms it, once, with the load's nonce", () => {
    const page = open(board)
    page.tap('#oma', { trusted: true })
    assert.deepStrictEqual(page.posted, [])

    page.run(pickScript)
    page.tap('#oma', { trusted: true })
    page.tap('#oma', { trusted: true })
    assert.strictEqual(page.posted.length, 1)
    const message = JSON.parse(page.posted[0]!)
    assert.strictEqual(message.nonce, nonce)
    assert.strictEqual(message.pick.text, 'oma ×3')
    assert.strictEqual(message.pick.path, 'div.as > span.mchips > span#oma')
    assert.deepStrictEqual(Object.keys(message.pick.box), ['x', 'y', 'width', 'height'])
    assert.deepStrictEqual(Object.keys(message.pick.window), ['width', 'height'])
    assert.isNotNull(page.window.document.querySelector('attn-pick'))

    page.run(clearPickScript)
    assert.isNull(page.window.document.querySelector('attn-pick'))
  })

  it('never takes a tap that is not trusted, as the key row and the artifact dispatch', () => {
    const page = open(board)
    page.run(pickScript)
    page.tap('#oma', { trusted: false })
    assert.deepStrictEqual(page.posted, [])
    page.tap('#oma', { trusted: true })
    assert.strictEqual(page.posted.length, 1)
  })

  it('keeps the nonce from the artifact, which cannot read it, see the pick, or replace the arming', () => {
    const page = open(
      board.replace(
        '</body>',
        '<script>window.source=document.documentElement.outerHTML;' +
          'var real=ReactNativeWebView.postMessage;ReactNativeWebView.postMessage=function(m){window.seen=m;real(m)};' +
          'try{window.attnComments=null}catch(e){}</script></body>',
      ),
    )
    page.run(pickScript)
    page.tap('#oma', { trusted: true })
    const source = String(page.run('window.source'))
    assert.include(source, 'mchip')
    assert.notInclude(source, nonce)
    assert.strictEqual(page.run('window.seen'), undefined)
    assert.strictEqual(page.posted.length, 1)
  })
})
