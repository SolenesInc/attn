// iOS draws 500 rows of text in one view, and nothing at all of the 8,400 rows that a 256 KiB file of code takes. A row
// holds at least 40 characters.
const blockRows = 200
const rowChars = 40

/** Cuts a text into pieces that a phone can each draw as one text view, at line ends where it can. */
export const textBlocks = (text: string): ReadonlyArray<string> => {
  const blocks: Array<string> = []
  let block: Array<string> = []
  let rows = 0
  const close = () => {
    if (block.length > 0) blocks.push(block.join('\n'))
    block = []
    rows = 0
  }
  for (const line of text.split('\n'))
    for (let from = 0; from === 0 || from < line.length; from += blockRows * rowChars) {
      const piece = line.slice(from, from + blockRows * rowChars)
      const tall = Math.max(1, Math.ceil(piece.length / rowChars))
      if (rows + tall > blockRows) close()
      block.push(piece)
      rows += tall
    }
  close()
  return blocks
}
