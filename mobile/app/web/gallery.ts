import { Reel } from 'attn-phone-core/gif'

type Picture = { readonly url: string; readonly name: string }

type Look =
  | {
      readonly kind: 'clip'
      readonly reel: Reel
      readonly element: HTMLCanvasElement
      readonly context: CanvasRenderingContext2D
      readonly image: ImageData
      frame: number
    }
  | { readonly kind: 'still'; readonly element: HTMLImageElement }

type Slot = {
  readonly section: HTMLElement
  readonly caption: HTMLElement
  readonly said: HTMLElement
  readonly box: HTMLElement
  index: number
  look: Look
}

const speeds = [1, 0.5, 0.25, 0.1]
const most = 8
const swipe = 48

const { pictures, at } = JSON.parse(document.getElementById('gallery')!.textContent!) as {
  readonly pictures: ReadonlyArray<Picture>
  readonly at: number
}

const element = <K extends keyof HTMLElementTagNameMap>(tag: K, className = '') => {
  const made = document.createElement(tag)
  made.className = className
  return made
}

const byId = (id: string) => document.getElementById(id)!
const stage = byId('stage')
const buttons = {
  back: byId('back'),
  play: byId('play'),
  forward: byId('forward'),
  speed: byId('speed'),
  previous: byId('previous'),
  two: byId('two'),
  next: byId('next'),
}

const state = {
  at,
  partner: (at + 1) % pictures.length,
  two: false,
  playing: false,
  speed: 0,
  clock: 0,
  last: null as number | null,
  scale: 1,
  x: 0,
  y: 0,
}
let slots: Array<Slot> = []
let frameRequest = 0

const gifBytes = (url: string) => {
  const prefix = 'data:image/gif;base64,'
  if (!url.startsWith(prefix)) return null
  return Uint8Array.from(atob(url.slice(prefix.length)), (char) => char.charCodeAt(0))
}

const lookOf = (picture: Picture): Look => {
  const bytes = gifBytes(picture.url)
  const reel = bytes && Reel.open(bytes)
  if (reel && reel.count > 1) {
    const canvas = element('canvas', 'picture')
    canvas.width = reel.width
    canvas.height = reel.height
    return {
      kind: 'clip',
      reel,
      element: canvas,
      context: canvas.getContext('2d')!,
      image: new ImageData(reel.canvas, reel.width, reel.height),
      frame: -1,
    }
  }
  const image = element('img', 'picture')
  image.alt = picture.name
  image.onload = layout
  image.src = picture.url
  return { kind: 'still', element: image }
}

const natural = (look: Look) =>
  look.kind === 'clip'
    ? { width: look.reel.width, height: look.reel.height }
    : { width: look.element.naturalWidth, height: look.element.naturalHeight }

const shown = () => (state.two ? [state.at, state.partner] : [state.at])

const clips = () => slots.flatMap((slot) => (slot.look.kind === 'clip' ? [{ slot, look: slot.look }] : []))

const draw = (slot: Slot, frame: number) => {
  if (slot.look.kind !== 'clip') return
  const look = slot.look
  look.reel.show(frame)
  look.context.putImageData(look.image, 0, 0)
  look.frame = frame
  slot.said.textContent = `frame ${frame + 1} of ${look.reel.count}`
}

const follow = () => {
  for (const { slot, look } of clips()) {
    const frame = look.reel.frameAt(state.clock)
    if (frame !== look.frame) draw(slot, frame)
  }
}

const fitOf = (slot: Slot) => {
  const { width, height } = natural(slot.look)
  if (width === 0 || height === 0) return null
  const room = { width: slot.box.clientWidth, height: slot.box.clientHeight }
  const fit = Math.min(room.width / width, room.height / height, 1)
  return { room, width: width * fit, height: height * fit }
}

const clampPan = () => {
  const fitted = slots[0] && fitOf(slots[0])
  const reach = (size: number, room: number) => Math.max(0, (size * state.scale - room) / 2)
  const x = fitted ? reach(fitted.width, fitted.room.width) : 0
  const y = fitted ? reach(fitted.height, fitted.room.height) : 0
  state.x = Math.min(x, Math.max(-x, state.x))
  state.y = Math.min(y, Math.max(-y, state.y))
}

function layout() {
  stage.classList.toggle('stacked', stage.clientHeight >= stage.clientWidth)
  clampPan()
  for (const slot of slots) {
    const fitted = fitOf(slot)
    if (!fitted) continue
    const style = slot.look.element.style
    style.width = `${fitted.width}px`
    style.height = `${fitted.height}px`
    style.left = `${(fitted.room.width - fitted.width) / 2}px`
    style.top = `${(fitted.room.height - fitted.height) / 2}px`
    style.transform = `translate(${state.x}px, ${state.y}px) scale(${state.scale})`
  }
}

const show = (slot: Slot, look: Look) => {
  slot.look = look
  slot.box.replaceChildren(look.element)
  slot.said.textContent = ''
  if (look.kind === 'clip') draw(slot, look.reel.frameAt(state.clock))
}

const slotFor = (index: number): Slot => {
  const section = element('section', 'pane')
  const header = element('header')
  const caption = element('span', 'caption')
  const said = element('span', 'said')
  const box = element('div', 'box')
  header.append(caption, said)
  section.append(header, box)
  const look = lookOf(pictures[index]!)
  const slot = { section, caption, said, box, index, look }
  show(slot, look)
  return slot
}

const controls = () => {
  const moving = clips().length > 0
  buttons.back.hidden = !moving
  buttons.play.hidden = !moving
  buttons.forward.hidden = !moving
  buttons.speed.hidden = !moving
  buttons.play.textContent = state.playing ? 'Pause' : 'Play'
  buttons.speed.textContent = `${speeds[state.speed]}x`
  const several = pictures.length > 1
  buttons.previous.hidden = !several
  buttons.next.hidden = !several
  buttons.two.hidden = !several
  buttons.two.textContent = state.two ? 'One picture' : 'Two together'
}

const render = () => {
  const wanted = shown()
  slots = wanted.map((index, position) => {
    const slot = slots[position]
    if (slot === undefined) return slotFor(index)
    if (slot.index !== index) {
      slot.index = index
      show(slot, lookOf(pictures[index]!))
    }
    return slot
  })
  stage.replaceChildren(...slots.map((slot) => slot.section))
  for (const slot of slots)
    slot.caption.textContent = `${slot.index + 1} of ${pictures.length} · ${pictures[slot.index]!.name}`
  if (clips().length === 0) state.playing = false
  controls()
  layout()
}

const tick = (now: number) => {
  frameRequest = 0
  const lead = clips()[0]
  if (!state.playing || !lead) return
  state.clock += state.last === null ? 0 : ((now - state.last) / 1000) * speeds[state.speed]!
  state.last = now
  const { reel } = lead.look
  if (reel.frameAt(state.clock) !== lead.look.frame) {
    const next = (lead.look.frame + 1) % reel.count
    draw(lead.slot, next)
    if (reel.frameAt(state.clock) !== next) state.clock = reel.starts(next)
  }
  follow()
  frameRequest = requestAnimationFrame(tick)
}

const play = (playing: boolean) => {
  state.playing = playing
  state.last = null
  if (playing && frameRequest === 0) frameRequest = requestAnimationFrame(tick)
  controls()
}

const step = (by: number) => {
  play(false)
  const lead = clips()[0]
  if (!lead) return
  const { reel, frame } = lead.look
  state.clock = reel.starts((frame + by + reel.count) % reel.count)
  follow()
}

const turn = (by: number) => {
  state.at = (state.at + by + pictures.length) % pictures.length
  if (state.partner === state.at) state.partner = (state.at + 1) % pictures.length
  render()
}

const turnPartner = (by: number) => {
  do state.partner = (state.partner + by + pictures.length) % pictures.length
  while (state.partner === state.at)
  render()
}

buttons.play.addEventListener('click', () => play(!state.playing))
buttons.back.addEventListener('click', () => step(-1))
buttons.forward.addEventListener('click', () => step(1))
buttons.speed.addEventListener('click', () => {
  state.speed = (state.speed + 1) % speeds.length
  controls()
})
buttons.previous.addEventListener('click', () => turn(-1))
buttons.next.addEventListener('click', () => turn(1))
buttons.two.addEventListener('click', () => {
  state.two = !state.two
  render()
})

type Gesture = {
  readonly slot: number
  readonly start: { readonly x: number; readonly y: number }
  readonly from: { readonly scale: number; readonly x: number; readonly y: number }
  readonly spread: number
  readonly center: { readonly x: number; readonly y: number }
  pinched: boolean
}

let gesture: Gesture | null = null

const middle = (touches: TouchList) => {
  const a = touches[0]!
  const b = touches[1] ?? a
  return { x: (a.clientX + b.clientX) / 2, y: (a.clientY + b.clientY) / 2 }
}

const spread = (touches: TouchList) =>
  touches.length < 2
    ? 0
    : Math.hypot(touches[0]!.clientX - touches[1]!.clientX, touches[0]!.clientY - touches[1]!.clientY)

const begin = (event: TouchEvent) => {
  const at = middle(event.touches)
  const slot = Math.max(
    0,
    slots.findIndex((one) => one.box.contains(document.elementFromPoint(at.x, at.y))),
  )
  const box = slots[slot]!.box.getBoundingClientRect()
  gesture = {
    slot,
    start: at,
    from: { scale: state.scale, x: state.x, y: state.y },
    spread: spread(event.touches),
    center: { x: box.left + box.width / 2, y: box.top + box.height / 2 },
    pinched: (gesture?.pinched ?? false) || event.touches.length > 1,
  }
}

stage.addEventListener('touchstart', begin)
stage.addEventListener('touchmove', (event) => {
  if (!gesture) return
  const at = middle(event.touches)
  if (event.touches.length > 1 && gesture.spread > 0) {
    state.scale = Math.min(most, Math.max(1, (gesture.from.scale * spread(event.touches)) / gesture.spread))
    const grown = state.scale / gesture.from.scale
    state.x = at.x - gesture.center.x - (gesture.start.x - gesture.center.x - gesture.from.x) * grown
    state.y = at.y - gesture.center.y - (gesture.start.y - gesture.center.y - gesture.from.y) * grown
  } else if (gesture.from.scale > 1) {
    state.x = gesture.from.x + at.x - gesture.start.x
    state.y = gesture.from.y + at.y - gesture.start.y
  } else return
  layout()
})
stage.addEventListener('touchend', (event) => {
  if (event.touches.length > 0) {
    begin(event)
    return
  }
  const ended = gesture
  gesture = null
  const touch = event.changedTouches[0]
  if (!ended || !touch || ended.pinched || ended.from.scale > 1) return
  const dx = touch.clientX - ended.start.x
  const dy = touch.clientY - ended.start.y
  if (pictures.length < 2 || Math.abs(dx) < swipe || Math.abs(dx) < 2 * Math.abs(dy)) return
  if (ended.slot === 1) turnPartner(dx < 0 ? 1 : -1)
  else turn(dx < 0 ? 1 : -1)
})
stage.addEventListener('touchcancel', () => (gesture = null))
document.addEventListener('visibilitychange', () => (state.last = null))
window.addEventListener('resize', layout)

render()
