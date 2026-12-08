import { assert, describe, it } from '@effect/vitest'
import { Window } from 'happy-dom'
import { answeredScript, artifactPage, layerScript } from './artifactPage'

const nonce = '5f3a9c0d1e2b4a6f'

const board =
  '<!doctype html><html><body><div class="as"><span class="mchips"><span class="mchip" id="oma">oma ×3</span></span></div>' +
  '<h1 id="title">Machines</h1><button id="count" onclick="this.textContent=String(Number(this.textContent)+1)">0</button></body></html>'

const open = (artifact: string) => {
  const window = new Window({ url: 'https://art-m0qake/', settings: { enableJavaScriptEvaluation: true } })
  const posted: Array<string> = []
  Object.assign(window, { ReactNativeWebView: { postMessage: (data: string) => posted.push(data) } })
  window.document.write(
    artifactPage(artifact, { policy: "default-src 'unsafe-inline'", width: null, state: '', nonce }),
  )
  const run = (script: string) => window.eval(script) as unknown
  const tap = (selector: string, { trusted }: { readonly trusted: boolean }) => {
    const target = window.document.querySelector(selector)!
    for (const event of [
      new window.PointerEvent('pointerup', { bubbles: true, cancelable: true }),
      new window.MouseEvent('click', { bubbles: true, cancelable: true }),
    ]) {
      if (trusted) Object.defineProperty(event, 'isTrusted', { value: true })
      target.dispatchEvent(event)
    }
  }
  const picks = () => posted.map((data) => JSON.parse(data).pick.text as string)
  const count = () => window.document.querySelector('#count')!.textContent
  return { window, posted, run, tap, picks, count }
}

describe('the comment layer in an artifact page', () => {
  it("reports each real tap while attn arms it, with the load's nonce, and moves the outline", () => {
    const page = open(board)
    page.tap('#oma', { trusted: true })
    assert.deepStrictEqual(page.posted, [])

    page.run(layerScript('armed'))
    page.tap('#oma', { trusted: true })
    const message = JSON.parse(page.posted[0]!)
    assert.strictEqual(message.nonce, nonce)
    assert.strictEqual(message.pick.text, 'oma ×3')
    assert.strictEqual(message.pick.path, 'div.as > span.mchips > span#oma')
    assert.deepStrictEqual(Object.keys(message.pick.box), ['x', 'y', 'width', 'height'])
    assert.deepStrictEqual(Object.keys(message.pick.window), ['width', 'height'])
    assert.isNotNull(page.window.document.querySelector('attn-pick'))

    page.run(layerScript('marked'))
    page.tap('#title', { trusted: true })
    assert.deepStrictEqual(page.picks(), ['oma ×3', 'Machines'])
    assert.strictEqual(page.window.document.querySelectorAll('attn-pick').length, 1)

    page.run(layerScript('held'))
    page.tap('#oma', { trusted: true })
    assert.deepStrictEqual(page.picks(), ['oma ×3', 'Machines'], 'held picks nothing')
    assert.isNotNull(page.window.document.querySelector('attn-pick'), 'and keeps the outline')

    page.run(layerScript('armed'))
    assert.isNull(page.window.document.querySelector('attn-pick'))
    page.run(layerScript('off'))
    assert.isNull(page.window.document.querySelector('attn-pick'))
  })

  it('lets no real tap reach the artifact unless attn turns the layer off', () => {
    const page = open(board)
    page.tap('#count', { trusted: true })
    assert.strictEqual(page.count(), '1')
    for (const layer of ['armed', 'marked', 'held'] as const) {
      page.run(layerScript(layer))
      page.tap('#count', { trusted: true })
      assert.strictEqual(page.count(), '1', layer)
    }
    page.run(layerScript('off'))
    page.tap('#count', { trusted: true })
    assert.strictEqual(page.count(), '2')
  })

  it('never takes a tap that is not trusted, as the key row and the artifact dispatch', () => {
    const page = open(board)
    page.run(layerScript('armed'))
    page.tap('#count', { trusted: false })
    assert.deepStrictEqual(page.posted, [])
    assert.strictEqual(page.count(), '1', 'the artifact still hears its own events')
    page.tap('#oma', { trusted: true })
    assert.strictEqual(page.posted.length, 1)
  })

  it('keeps the nonce from the artifact, which cannot read it, see the pick, or replace the layer', () => {
    const page = open(
      board.replace(
        '</body>',
        '<script>window.source=document.documentElement.outerHTML;' +
          'var real=ReactNativeWebView.postMessage;ReactNativeWebView.postMessage=function(m){window.seen=m;real(m)};' +
          'try{window.attnComments=null}catch(e){}</script></body>',
      ),
    )
    page.run(layerScript('armed'))
    page.tap('#oma', { trusted: true })
    const source = String(page.run('window.source'))
    assert.include(source, 'mchip')
    assert.notInclude(source, nonce)
    assert.strictEqual(page.run('window.seen'), undefined)
    assert.strictEqual(page.posted.length, 1)
  })
})

describe('window.attn.answer in an artifact page', () => {
  it('posts the proposal and settles with what attn answers', async () => {
    const page = open(board)
    const run = (script: string) => page.window.eval(script) as Promise<unknown>
    const taken = run("window.attn.answer({question: 'q1', choice: 'Grid'})")
    const refused = run("window.attn.answer({question: 'q9', text: 'x'})").catch(
      (error: Error) => error.message,
    )
    assert.deepStrictEqual(
      page.posted.map((data) => JSON.parse(data)),
      [
        { nonce, answer: { id: 1, question: 'q1', choice: 'Grid' } },
        { nonce, answer: { id: 2, question: 'q9', text: 'x' } },
      ],
    )
    page.run(answeredScript(2, 'the ask has no question "q9"'))
    page.run(answeredScript(1, null))
    assert.strictEqual(await taken, undefined)
    assert.strictEqual(await refused, 'the ask has no question "q9"')
  })
})
