import { describe, expect, it } from 'vitest'
import {
  chatDraftSendable,
  extractChatFiles,
  heard,
  met,
  nothingKept,
  serializeChatFiles,
  together,
  withBroughtFile,
  withoutBroughtFile,
  withoutPicture,
  wordsWithFiles,
  type ChatFile,
  type ChatPictureUpload,
  type Kept,
  type Words,
} from './draft'

const shot = (id: string) => ({ id, width: 4, height: 3 })
const words = (text: string, ...pictures: ReadonlyArray<string>): Words => ({
  text,
  pictures: pictures.map(shot),
})
const at = (generation: number, confirmed: Words, sent: Words | null = null): Kept => ({
  ...nothingKept,
  generation,
  confirmed,
  sent,
})

describe('a draft that meets its home after a time apart', () => {
  it.each<[string, Kept, Words, number, Words, 'mine' | 'theirs' | 'both']>([
    ['neither changed', at(3, words('a')), words('a'), 3, words('a'), 'mine'],
    ['only the phone changed', at(3, words('a')), words('ab'), 3, words('a'), 'mine'],
    ['only the home changed', at(3, words('a')), words('a'), 4, words('b'), 'theirs'],
    ['both changed', at(3, words('a')), words('ab'), 4, words('b'), 'both'],
    ['both changed to the same', at(3, words('a')), words('b'), 4, words('b'), 'mine'],
    ['a save whose answer was lost', at(3, words('a'), words('ab')), words('abc'), 4, words('ab'), 'mine'],
    ['the chat has no draft there', at(3, words('a')), words('ab'), 0, words(''), 'mine'],
    ['a picture was added at home', at(3, words('a')), words('a'), 4, words('a', 'p'), 'theirs'],
  ])('%s', (_, kept, mine, generation, theirs, take) => {
    expect(met(kept, mine, generation, theirs)).toEqual({ take, kept: at(generation, theirs) })
  })
})

it('follows a newer save by another device only while the home has everything written here', () => {
  const synced = at(3, words('a'))
  expect(heard(synced, words('a'), 4, words('b'))).toEqual({ take: 'theirs', kept: at(4, words('b')) })
  expect(heard(synced, words('ab'), 4, words('b'))).toEqual({ take: 'mine', kept: synced })
  expect(heard(synced, words('a'), 3, words('late'))).toEqual({ take: 'mine', kept: synced })
})

it('numbers the pictures of messages put together again, each picture once', () => {
  expect(
    together([
      words('[Picture 2] over [Picture 1]', 'a', 'b'),
      words('  '),
      words('not `[Picture 1]` but [Picture 1] and [Picture 2]', 'b', 'c'),
    ]),
  ).toEqual(
    words('[Picture 2] over [Picture 1]\n\nnot `[Picture 1]` but [Picture 2] and [Picture 3]', 'a', 'b', 'c'),
  )
})

it('takes a picture off with its name, and numbers the ones after it again', () => {
  expect(withoutPicture(words('[Picture 1] [Picture 2] [Picture 3]', 'a', 'b', 'c'), 'b')).toEqual(
    words('[Picture 1]  [Picture 2]', 'a', 'c'),
  )
})

describe('chat draft brought files and pending uploads', () => {
  const hashA = 'a1'.repeat(32)
  const hashB = 'b2'.repeat(32)
  const hashC = 'c3'.repeat(32)
  const pathA = `/home/v/.attn/file-cache/files/p-1/${hashA}/report.pdf`
  const pathB = `/home/v/.attn/file-cache/files/p-1/${hashB}/data.csv`
  const pathC = `/home/v/.attn/file-cache/files/p-1/${hashC}/notes.txt`
  const tickPath = `/home/v/.attn/file-cache/files/p-1/${hashC}/my\`log.txt`

  const chatFile = (
    id: string,
    status: ChatFile['status'],
    path: string | null = null,
    name = `${id}.pdf`,
  ): ChatFile => ({
    id,
    name,
    size: 1024,
    mediaType: 'application/pdf',
    localUri: `file:///uploads/${id}`,
    status,
    progress: status === 'ready' ? 1024 : 256,
    path,
    uploaded: status === 'bringing' || status === 'ready',
    error: status === 'failed' ? 'offline' : null,
  })

  const pendingPic = (id: string, status: ChatPictureUpload['status'] = 'uploading'): ChatPictureUpload => ({
    id,
    name: `${id}.jpg`,
    size: 2048,
    mediaType: 'image/jpeg',
    localUri: `file:///uploads/${id}.jpg`,
    width: 800,
    height: 600,
    status,
    progress: 512,
    error: status === 'failed' ? 'network lost' : null,
  })

  it('round-trips file-only and prose-plus-files drafts and preserves typing whitespace', () => {
    const fileOnly = wordsWithFiles(words(''), [chatFile('u1', 'ready', pathA, 'report.pdf')])
    expect(fileOnly.text).toBe(`\`${pathA}\``)
    expect(extractChatFiles(fileOnly.text)).toEqual({
      text: '',
      attached: [
        {
          id: pathA,
          name: 'report.pdf',
          size: null,
          mediaType: null,
          localUri: null,
          status: 'ready',
          progress: 0,
          path: pathA,
          uploaded: true,
          error: null,
        },
      ],
      inline: [],
    })

    const withTwo = wordsWithFiles(words('Please review '), [
      chatFile('u1', 'ready', pathA, 'report.pdf'),
      chatFile('u2', 'ready', pathB, 'data.csv'),
    ])
    expect(withTwo.text).toBe(`Please review \n\n\`${pathA}\` \`${pathB}\``)
    const extracted = extractChatFiles(withTwo.text)
    expect(extracted.text).toBe('Please review ')
    expect(extracted.attached.map((f) => f.path)).toEqual([pathA, pathB])
    expect(extracted.inline).toEqual([])
    expect(serializeChatFiles(extracted.text, extracted.attached)).toBe(withTwo.text)
  })

  it('preserves inline brought paths from desktop and non-brought inline code while adding/removing attached files', () => {
    const desktop = words(`Compare \`${pathA}\` with \`${pathB}\` and check \`src/main.rs\``)
    const extracted = extractChatFiles(desktop.text)
    expect(extracted.text).toBe(desktop.text)
    expect(extracted.attached).toEqual([])
    expect(extracted.inline).toEqual([
      { name: 'report.pdf', path: pathA },
      { name: 'data.csv', path: pathB },
    ])

    const withPhoneFile = withBroughtFile(desktop, pathC)
    expect(withPhoneFile.text).toBe(`${desktop.text}\n\n\`${pathC}\``)
    expect(withBroughtFile(withPhoneFile, pathA)).toEqual(withPhoneFile)
    expect(withBroughtFile(withPhoneFile, pathC)).toEqual(withPhoneFile)

    const split = extractChatFiles(withPhoneFile.text)
    expect(split.text).toBe(desktop.text)
    expect(split.inline.map((f) => f.path)).toEqual([pathA, pathB])
    expect(split.attached.map((f) => f.path)).toEqual([pathC])

    expect(withoutBroughtFile(withPhoneFile, pathC)).toEqual(desktop)
    expect(withoutBroughtFile(desktop, pathA).text).toBe(
      `Compare with \`${pathB}\` and check \`src/main.rs\``,
    )

    const lineEndPlusTrailing = words(`See \`${pathA}\`\n\n\`${pathB}\``)
    const mixed = extractChatFiles(lineEndPlusTrailing.text)
    expect(mixed.text).toBe(`See \`${pathA}\``)
    expect(mixed.inline).toEqual([{ name: 'report.pdf', path: pathA }])
    expect(mixed.attached.map((f) => f.path)).toEqual([pathB])
    expect(withoutBroughtFile(lineEndPlusTrailing, pathB).text).toBe(`See \`${pathA}\``)
  })

  it('handles filenames containing backticks, unclosed/escaped prose backticks, and code blocks', () => {
    const withTicks = withBroughtFile(words('Check log'), tickPath)
    expect(withTicks.text).toBe(`Check log\n\n\`\`${tickPath}\`\``)
    const extracted = extractChatFiles(withTicks.text)
    expect(extracted.text).toBe('Check log')
    expect(extracted.attached.map((f) => ({ name: f.name, path: f.path }))).toEqual([
      { name: 'my`log.txt', path: tickPath },
    ])
    expect(withoutBroughtFile(withTicks, tickPath).text).toBe('Check log')

    const unclosedProse = withBroughtFile(words('Check `myFn'), pathA)
    expect(extractChatFiles(unclosedProse.text).text).toBe('Check `myFn')
    expect(extractChatFiles(unclosedProse.text).attached.map((f) => f.path)).toEqual([pathA])
    expect(withoutBroughtFile(unclosedProse, pathA).text).toBe('Check `myFn')

    const escapedBacktick = words(`Use \\\` and \`${pathA}\``)
    expect(extractChatFiles(escapedBacktick.text).inline.map((f) => f.path)).toEqual([pathA])

    const crlfFence = words(`\`\`\`\r\ncode\r\n\`\`\`\r\n\r\n\`${pathA}\``)
    expect(extractChatFiles(crlfFence.text).attached.map((f) => f.path)).toEqual([pathA])

    const fenced = words(`\`\`\`\n\`${pathA}\`\n\`\`\``)
    expect(extractChatFiles(fenced.text)).toEqual({ text: fenced.text, attached: [], inline: [] })
    expect(withoutBroughtFile(fenced, pathA)).toEqual(fenced)

    const quotedFence = words(`> \`\`\`\n> \`${pathA}\`\n> \`\`\``)
    expect(extractChatFiles(quotedFence.text)).toEqual({ text: quotedFence.text, attached: [], inline: [] })
  })

  it('blocks send while any file or picture upload is pending or failed, and enables send for ready files', () => {
    expect(chatDraftSendable(words(''))).toBe(false)
    expect(chatDraftSendable(words(''), [chatFile('u1', 'ready', pathA)])).toBe(true)
    expect(chatDraftSendable(words('hello'), [chatFile('u1', 'uploading')])).toBe(false)
    expect(chatDraftSendable(words('hello'), [chatFile('u1', 'bringing')])).toBe(false)
    expect(chatDraftSendable(words('hello'), [chatFile('u1', 'failed')])).toBe(false)
    expect(chatDraftSendable(words('hello', 'p1'), [], [pendingPic('u-pic', 'uploading')])).toBe(false)
    expect(chatDraftSendable(words('hello', 'p1'), [], [pendingPic('u-pic', 'failed')])).toBe(false)
    expect(chatDraftSendable(words('', 'p1'), [chatFile('u1', 'ready', pathA)], [])).toBe(true)
  })

  it('serializes only ready files into persisted Words, omitting uploading, bringing, and failed items even if a path is present', () => {
    const files: ReadonlyArray<ChatFile> = [
      chatFile('ready-file-id', 'ready', pathA, 'report.pdf'),
      chatFile('uploading-file-id', 'uploading', pathB, 'data.csv'),
      chatFile('bringing-file-id', 'bringing', pathC, 'notes.txt'),
      chatFile('failed-file-id', 'failed', tickPath, 'my`log.txt'),
    ]

    const persisted = wordsWithFiles(words('Ship it', 'ready-pic-id'), files)
    expect(persisted).toEqual(words(`Ship it\n\n\`${pathA}\``, 'ready-pic-id'))
    expect(persisted.text).not.toContain(pathB)
    expect(persisted.text).not.toContain(pathC)
    expect(persisted.text).not.toContain(tickPath)

    const split = extractChatFiles(persisted.text)
    expect(split.text).toBe('Ship it')
    expect(split.attached.map((f) => f.path)).toEqual([pathA])
    expect(chatDraftSendable(persisted, split.attached, [])).toBe(true)
  })
})
