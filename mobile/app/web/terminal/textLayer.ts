import { lineText, type TextLine } from 'attn-phone-core/terminal/screenText'

export const createTextLayer = (
  stage: HTMLElement,
  fontSize: number,
  fontFamily: string,
  ended: () => void,
) => {
  const font = `${fontSize}px ${fontFamily}`
  const layer = document.createElement('div')
  layer.className = 'term-text'
  layer.style.font = font
  stage.appendChild(layer)
  const measure = document.createElement('canvas').getContext('2d')!
  measure.font = font
  let selected = false

  const selecting = () => {
    const selection = window.getSelection()
    return selection !== null && !selection.isCollapsed && layer.contains(selection.anchorNode)
  }
  const changed = () => {
    if (selected === selecting()) return
    selected = !selected
    if (!selected) ended()
  }
  const clear = () => {
    if (selecting()) window.getSelection()?.removeAllRanges()
    layer.replaceChildren()
    changed()
  }
  const copied = () => setTimeout(clear)
  document.addEventListener('selectionchange', changed)
  document.addEventListener('copy', copied)

  return {
    selecting,
    show: (
      lines: ReadonlyArray<TextLine>,
      first: number,
      cols: number,
      cellWidth: number,
      cellHeight: number,
    ) => {
      layer.style.lineHeight = `${cellHeight}px`
      layer.style.letterSpacing = `${cellWidth - measure.measureText('M').width}px`
      layer.replaceChildren(
        ...lines.map((line) => {
          const element = document.createElement('div')
          element.style.top = `${(line.row - first) * cellHeight}px`
          element.style.width = `${cols * cellWidth + 0.5}px`
          element.append(lineText(line) || document.createElement('br'))
          return element
        }),
      )
    },
    clear,
    dispose: () => {
      document.removeEventListener('selectionchange', changed)
      document.removeEventListener('copy', copied)
      layer.remove()
    },
  }
}
