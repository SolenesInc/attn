import type * as Mount from '@effect/ui/Mount'
import type * as View from '@effect/ui/View'
import { Image, Pressable } from '@effect/ui-native/kit'
import type * as Native from '@effect/ui-native/Native'
import type { CommandBlock, CommandRun } from 'attn-phone-core/asks/ask'
import {
  SHELLS,
  htmlImages,
  onlyParagraph,
  parsedMarkdown,
  surfaceLink,
  textOf,
  type Parsed,
} from 'attn-phone-core/asks/markdown'
import { broughtName, isFileLink } from 'attn-phone-core/files'
import { fileNamed, splitFiles, type ListedFiles } from 'attn-phone-core/sessionFiles'
import { mentionOf, mentionOfWhole, type MentionIndex } from 'attn-phone-core/mentions'
import type { Change } from 'attn-phone-core/plans'
import type { Code as CodeNode, List, Nodes, RootContent, Table } from 'mdast'
import { type KnownMention, type MentionFont, MentionWords, type ShowMention } from './mentions'
import { AppMessage, type DiagramState, type FileNamed } from './model'
import { monospace } from './monospace'
import { RoundedWords, roundedBackdrop, type RoundedLook } from './roundedText'
import { pictureShape, pictureWidth, type H, type Palette } from './ui'
import { diagramPage, webView } from './WebView'

export type Place = { readonly machine: string; readonly path: string }

export type ImageShown =
  | { readonly status: 'loading'; readonly mount?: Mount.Issued<AppMessage, never, unknown, any> }
  | {
      readonly status: 'loaded'
      readonly key: string
      readonly still: string
      readonly width: number
      readonly height: number
    }
  | { readonly status: 'failed'; readonly message: string; readonly retry?: AppMessage }
  | { readonly status: 'link' }

export type NumberedCommand = { readonly block: CommandBlock; readonly run: AppMessage | null }

export type NumberCommand = (node: CodeNode) => NumberedCommand | null

export type MarkdownLook = {
  readonly fontSize: number
  readonly lineHeight: number
  readonly color: string
  readonly heading: (depth: number) => {
    readonly fontSize: number
    readonly lineHeight?: number
    readonly fontWeight: '600' | '700'
  }
  readonly listGap: number
  readonly listMarker: { readonly color?: string; readonly minWidth: number; readonly paddingRight: number }
  readonly listDot?: { readonly size: number; readonly left: number; readonly color: string }
  readonly inlineCode: {
    readonly fontSize: number
    readonly color?: string
    readonly rounded?: RoundedLook
  }
  readonly wide: 'fits' | 'scrolls'
}

export type MarkdownContext = {
  readonly palette: Palette
  readonly look?: MarkdownLook
  readonly image: (src: string) => ImageShown
  readonly diagram: (code: string) => DiagramState
  readonly mention: ShowMention
  readonly mentions: MentionIndex | null
  readonly files: ReadonlyMap<string, Place>
  readonly press: (href: string) => AppMessage
  /** The listed files that a tap on their written paths opens. */
  readonly paths?: { readonly listed: ListedFiles; readonly press: (path: string) => AppMessage }
  /** Draws a paragraph, heading, table or code block, given as it looks by itself. */
  readonly passage?: (key: string, node: RootContent, shown: ReadonlyArray<Block>) => ReadonlyArray<Block>
  /** How the words look that a revision took out or put in. */
  readonly changes?: Readonly<Record<Change, Native.TextStyle>>
  readonly commands: {
    readonly place: (address: string) => Place | null
    readonly copied: (text: string) => { readonly failure: string | null } | null
    readonly numbered: NumberCommand
  } | null
}

export const pressLink =
  (shownBy: Omit<FileNamed, 'target'>, files?: ReadonlyMap<string, Place>) =>
  (href: string): AppMessage => {
    if (files?.has(href) || isFileLink(href)) return AppMessage.PressedFile({ ...shownBy, target: href })
    const surfaceId = surfaceLink(href)
    return surfaceId === null
      ? AppMessage.PressedLink({ url: href })
      : AppMessage.PressedSurface({ pairingId: shownBy.pairingId, surfaceId })
  }

export const plainContext = (
  palette: Palette,
  diagram: MarkdownContext['diagram'],
  mention: ShowMention,
  mentions: MentionIndex | null,
  press: MarkdownContext['press'] = (url) => AppMessage.PressedLink({ url }),
): MarkdownContext => ({
  palette,
  image: (src) =>
    src.startsWith('data:')
      ? { status: 'failed', message: 'This image opens on your computer.' }
      : { status: 'link' },
  diagram,
  mention,
  mentions,
  files: new Map(),
  press,
  commands: null,
})

type Inline = View.Content<AppMessage, any> | string
export type Block = Exclude<
  Native.NoTextInput<AppMessage, any>,
  ReadonlyArray<unknown> | false | null | undefined
>

export const placeText = ({ machine, path }: Place) =>
  broughtName(path) ?? [machine, path].filter(Boolean).join(' · ')

export const runDuration = (ms: number): string => {
  if (ms < 60_000) return `${(ms / 1000).toFixed(1)} s`
  const seconds = Math.floor((ms + 500) / 1000)
  const hours = Math.floor(seconds / 3600)
  const minutes = Math.floor(seconds / 60) % 60
  return `${hours > 0 ? `${hours}h` : ''}${minutes}m${seconds % 60}s`
}

const runOutcome = (run: CommandRun): string | null => {
  switch (run.state) {
    case 'ended': {
      const exit = run.exitCode === null ? 'no exit status' : `exit ${run.exitCode}`
      return run.durationMs === null ? exit : `${exit} after ${runDuration(run.durationMs)}`
    }
    case 'refused':
      return 'refused, nothing ran'
    case 'running':
      return 'running'
    case 'not_ended':
      return 'attn did not see it end'
    case 'unknown':
      return null
  }
}

export const runLine = (run: CommandRun): string => {
  const outcome = runOutcome(run)
  const line = `Run ${run.run} on ${run.machine}`
  return outcome === null ? line : `${line}: ${outcome}`
}

const runTerms = (block: CommandBlock) => {
  const gets = [
    'its exit status and duration',
    ...(block.tail ? ['its last lines'] : []),
    ...(block.file ? [`the file ${block.file}`] : []),
  ]
  const listed = gets.length === 1 ? gets[0] : `${gets.slice(0, -1).join(', ')}, and ${gets.at(-1)}`
  return `Runs at once${block.shell ? ` in ${block.shell}` : ''}. The agent gets ${listed}.`
}

const headingSizes = [22, 19, 17, 16, 15, 15]

const pageLook = (palette: Palette): MarkdownLook => ({
  fontSize: 15,
  lineHeight: 21,
  color: palette.text,
  heading: (depth) => ({ fontSize: headingSizes[depth - 1]!, fontWeight: '700' }),
  listGap: 4,
  listMarker: { minWidth: 24, paddingRight: 8 },
  inlineCode: { fontSize: 14, color: palette.code },
  wide: 'fits',
})

const renderer = (h: H, context: MarkdownContext, definitions: ReadonlyMap<string, string>) => {
  const { palette, look = pageLook(context.palette) } = context
  const body = { fontSize: look.fontSize, lineHeight: look.lineHeight, color: look.color }
  const CodeBlock = look.wide === 'scrolls' ? WideCode : Code

  const textBlock = (
    key: string,
    effects: boolean,
    text: Native.TextElement<AppMessage, any, Native.TextEvents>,
  ): Block => (effects ? roundedBackdrop.key(key).children(text) : text.key(key))

  const pathLink = (path: string, label: string, shown: Inline) =>
    h.text
      .prop('accessibilityRole', 'link')
      .prop('accessibilityLabel', label)
      .prop('accessibilityHint', path)
      .style({ color: palette.accent, textDecorationLine: 'underline' })
      .on('press', () => context.paths!.press(path))
      .children(shown)

  const pathText = (text: string): ReadonlyArray<Inline> =>
    context.paths === undefined
      ? [text]
      : splitFiles(context.paths.listed, text).map((piece) =>
          typeof piece === 'string' ? piece : pathLink(piece.path, piece.text, piece.text),
        )

  const pathInCode = (code: string) =>
    context.paths === undefined ? null : fileNamed(context.paths.listed, code)

  const mentionText = (text: string, font: MentionFont): ReadonlyArray<Inline> => {
    const { mention, mentions } = context
    if (!mentions) return pathText(text)
    return mentions.split(text).flatMap((piece) => {
      if (typeof piece === 'string') return pathText(piece)
      const shown = mention(piece.mention)
      return shown.status === 'known' ? MentionWords(h, shown, font, piece.text, [piece.text]) : piece.text
    })
  }

  const idInCode = (code: string): KnownMention | null => {
    const mention = mentionOfWhole(context.mentions, code)
    const shown = mention && context.mention(mention)
    return shown?.status === 'known' ? shown : null
  }

  const inlineChildren = (
    node: Nodes,
    inLink: boolean,
    images: 'alt' | 'skip',
    font: MentionFont,
    effects?: { flag: boolean },
  ): Array<Inline> => {
    if (effects !== undefined && node.data?.change === 'old') effects.flag = true
    return 'children' in node
      ? node.children.flatMap((child) => inline(child, inLink, images, font, effects))
      : []
  }

  const link = (
    href: string,
    node: Nodes,
    images: 'alt' | 'skip',
    font: MentionFont,
    effects?: { flag: boolean },
  ): Inline => {
    const label = textOf(node)
    const mention = mentionOf(href)
    const shown = mention && context.mention(mention)
    if (shown?.status === 'known')
      return MentionWords(h, shown, font, label, inlineChildren(node, true, images, font, effects))
    if (shown?.status === 'absent')
      return h.text.children(...inlineChildren(node, true, images, font, effects))
    const file = context.files.get(href)
    const pressed = h.text
      .prop('accessibilityRole', 'link')
      .prop('accessibilityLabel', label)
      .prop('accessibilityHint', href)
      .style({ color: palette.accent, textDecorationLine: 'underline' })
      .on('press', () => shown?.press ?? context.press(href))
      .children(...inlineChildren(node, true, images, font, effects))
    return file
      ? h.text
          .prop('testID', 'ask-file')
          .children(pressed, ' ', h.text.style({ ...monospace, fontSize: 13 }).children(placeText(file)))
      : pressed
  }

  const inline = (
    node: RootContent,
    inLink: boolean,
    images: 'alt' | 'skip',
    font: MentionFont,
    effects?: { flag: boolean },
  ): Array<Inline> => {
    if (effects !== undefined && node.data?.change === 'old') effects.flag = true
    switch (node.type) {
      case 'text': {
        if (inLink) return [node.value]
        const pieces = [...mentionText(node.value, font)]
        if (effects !== undefined && !effects.flag && pieces.some((piece) => typeof piece !== 'string'))
          effects.flag = true
        return pieces
      }
      case 'emphasis':
        if (node.data?.change !== undefined)
          return [
            h.text
              .style(context.changes?.[node.data.change] ?? {})
              .children(...inlineChildren(node, inLink, images, font, effects)),
          ]
        return [
          h.text
            .style({ fontStyle: 'italic' })
            .children(...inlineChildren(node, inLink, images, font, effects)),
        ]
      case 'strong':
        return [
          h.text
            .style({ fontWeight: '700' })
            .children(...inlineChildren(node, inLink, images, font, effects)),
        ]
      case 'delete':
        if (effects !== undefined) effects.flag = true
        return [
          h.text
            .style({ textDecorationLine: 'line-through' })
            .children(...inlineChildren(node, inLink, images, font, effects)),
        ]
      case 'inlineCode': {
        const { rounded, ...style } = look.inlineCode
        const written = broughtName(node.value) ?? node.value
        const known = inLink ? null : idInCode(node.value)
        const path = inLink || known ? null : pathInCode(node.value)
        if (effects !== undefined && (rounded !== undefined || known !== null || path !== null))
          effects.flag = true
        const code = h.text.style({
          ...monospace,
          ...style,
          ...(inLink || known || path !== null ? { color: undefined } : {}),
        })
        if (known)
          return [
            MentionWords(h, known, { ...font, wordSize: style.fontSize }, written, [code.children(written)]),
          ]
        const shown = rounded === undefined ? code.children(written) : RoundedWords(h, rounded, code, written)
        return [path === null ? shown : pathLink(path, written, shown)]
      }
      case 'break':
        return ['\n']
      case 'link':
        if (effects !== undefined) effects.flag = true
        return [link(node.url, node, images, font, effects)]
      case 'linkReference': {
        if (effects !== undefined) effects.flag = true
        const href = definitions.get(node.identifier)
        return href ? [link(href, node, images, font, effects)] : [textOf(node)]
      }
      case 'image':
      case 'imageReference':
        return images === 'alt' ? [node.alt ?? ''] : []
      case 'html': {
        const shown = htmlImages(node.value)
        if (shown.length === 0)
          return [h.text.style({ ...monospace, fontSize: 13, color: palette.muted }).children(node.value)]
        return images === 'alt' ? [shown.map((image) => image.alt).join(' ')] : []
      }
      default:
        return [textOf(node)]
    }
  }

  const imagesIn = (node: Nodes): ReadonlyArray<{ readonly src: string; readonly alt: string }> => {
    switch (node.type) {
      case 'image':
        return node.url ? [{ src: node.url, alt: node.alt ?? '' }] : []
      case 'imageReference': {
        const src = definitions.get(node.identifier)
        return src ? [{ src, alt: node.alt ?? '' }] : []
      }
      case 'html':
        return htmlImages(node.value)
      case 'link':
      case 'linkReference':
        return []
      default:
        return 'children' in node ? node.children.flatMap(imagesIn) : []
    }
  }

  const image = (key: string, src: string, alt: string): Block => {
    const shown = context.image(src)
    switch (shown.status) {
      case 'loaded':
        return Pressable(h, { onPress: AppMessage.PressedImage({ src, key: shown.key }) })
          .key(key)
          .prop('accessibilityRole', 'imagebutton')
          .prop('accessibilityLabel', `Open ${alt || 'the image'} full screen`)
          .style(pictureWidth(shown))
          .children(
            Image(h, { source: shown.still })
              .prop('accessibilityRole', 'image')
              .prop('accessibilityLabel', alt)
              .style({
                ...pictureShape(shown),
                resizeMode: 'contain',
                borderRadius: 8,
              })
              .on('load', ({ source }) =>
                AppMessage.LoadedImageView({ key: shown.key, width: source.width, height: source.height }),
              ),
          )
      case 'loading': {
        const placeholder = h.text
          .key(key)
          .style({ ...body, color: palette.muted })
          .children(alt ? `Loading ${alt}…` : 'Loading image…')
        return shown.mount ? placeholder.onMount(shown.mount) : placeholder
      }
      case 'link': {
        const label = alt || src
        return h.text
          .key(key)
          .prop('accessibilityRole', 'link')
          .prop('accessibilityLabel', label)
          .style({ ...body, color: palette.accent, textDecorationLine: 'underline' })
          .on('press', () => context.press(src))
          .children(label)
      }
      case 'failed': {
        const errorText = h.text
          .prop('accessibilityRole', 'image')
          .prop('accessibilityLabel', alt)
          .style({ ...body, color: palette.error })
          .children(shown.message)
        if (shown.retry === undefined) return errorText.key(key)
        return h.view
          .key(key)
          .style({ gap: 4 })
          .children(
            errorText,
            Pressable(h, { onPress: shown.retry, props: { hitSlop: 12, pressedStyle: { opacity: 0.6 } } })
              .prop('accessibilityRole', 'button')
              .prop('accessibilityLabel', 'Try again')
              .style({ alignSelf: 'flex-start', minHeight: 44, justifyContent: 'center' })
              .children(
                h.text
                  .style({ fontSize: 13, fontWeight: '600', color: palette.accent })
                  .children('Try again'),
              ),
          )
      }
    }
  }

  const diagram = (key: string, code: string): Block => {
    const shown = context.diagram(code)
    switch (shown.status) {
      case 'rendered':
        return Pressable(h, { onPress: AppMessage.PressedDiagram({ svg: shown.svg }) })
          .key(key)
          .prop('testID', 'ask-diagram')
          .prop('accessibilityRole', 'imagebutton')
          .prop('accessibilityLabel', 'Open the diagram full screen')
          .style({
            ...pictureWidth(shown),
            backgroundColor: palette.surface,
            borderRadius: 8,
            overflow: 'hidden',
          })
          .children(
            h.view
              .prop('pointerEvents', 'none')
              .style(pictureShape(shown))
              .children(
                webView
                  .prop('html', diagramPage(shown.svg, palette.surface))
                  .style({ flex: 1, backgroundColor: palette.surface }),
              ),
          )
      case 'loading':
        return Code(h, palette, code).key(key)
      case 'failed':
        return h.view
          .key(key)
          .style({ gap: 6 })
          .children(
            h.text
              .style({ ...body, color: palette.error })
              .children(`Diagram failed to render: ${shown.message}`),
            Code(h, palette, code),
          )
    }
  }

  const command = (key: string, node: CodeNode) => {
    const commands = context.commands!
    const text = node.value
    const place = commands.place(node.meta?.trim().split(/\s+/, 1)[0] ?? '')
    const copied = commands.copied(text)
    const numbered = commands.numbered(node)
    return h.view
      .key(key)
      .prop('testID', 'ask-command')
      .style({ backgroundColor: palette.sunken, borderRadius: 8, padding: 10, gap: 8 })
      .children(
        h.text
          .prop('selectable', true)
          .style({ ...monospace, fontSize: 13, color: palette.text })
          .children(text),
        h.view.style({ flexDirection: 'row', alignItems: 'center', gap: 12 }).children(
          numbered?.run
            ? Pressable(h, {
                onPress: numbered.run,
                props: { pressedStyle: { opacity: 0.5 }, hitSlop: 8 },
              })
                .prop('testID', 'ask-command-run')
                .prop('accessibilityRole', 'button')
                .prop('accessibilityLabel', 'Run')
                .children(
                  h.text.style({ fontSize: 14, fontWeight: '600', color: palette.accent }).children('Run'),
                )
            : null,
          Pressable(h, {
            onPress: AppMessage.PressedCopy({ text }),
            props: { pressedStyle: { opacity: 0.5 }, hitSlop: 8 },
          })
            .prop('accessibilityRole', 'button')
            .prop('accessibilityLabel', 'Copy')
            .children(
              h.text
                .style({ fontSize: 14, fontWeight: '600', color: palette.accent })
                .children(copied && copied.failure === null ? 'Copied' : 'Copy'),
            ),
          place && placeText(place)
            ? h.text
                .prop('testID', 'ask-command-place')
                .style({ ...monospace, flex: 1, fontSize: 12, color: palette.muted })
                .children(placeText(place))
            : null,
        ),
        copied?.failure
          ? h.text
              .prop('testID', 'ask-command-copy-error')
              .style({ fontSize: 13, color: palette.error })
              .children(`Not copied: ${copied.failure}`)
          : null,
        numbered?.run
          ? h.text
              .prop('testID', 'ask-command-terms')
              .style({ fontSize: 13, color: palette.muted })
              .children(runTerms(numbered.block))
          : null,
        ...(numbered?.block.runs ?? []).map((run) =>
          h.text
            .key(`run/${run.run}`)
            .prop('testID', 'ask-command-run-line')
            .style({ ...monospace, fontSize: 12, color: palette.muted })
            .children(runLine(run)),
        ),
      )
  }

  const paragraph = (key: string, node: Nodes, style: object = {}): ReadonlyArray<Block> => {
    const effects = { flag: false }
    const text = inlineChildren(node, false, 'skip', look, effects)
    const shown = imagesIn(node)
    return [
      ...(text.some((piece) => typeof piece !== 'string' || piece.trim() !== '')
        ? [textBlock(key, effects.flag, h.text.style({ ...body, ...style }).children(...text))]
        : []),
      ...shown.map((one, index) => image(`${key}/image${index}`, one.src, one.alt)),
    ]
  }

  const wideTable = (key: string, node: Table): Block => {
    const columns = Math.max(...node.children.map((row) => row.children.length))
    return h.scroll
      .key(key)
      .horizontal()
      .prop('nestedScrollEnabled', true)
      .prop('showsHorizontalScrollIndicator', false)
      .prop('contentContainerStyle', { minWidth: '100%' })
      .style({ borderWidth: 1, borderColor: palette.line, borderRadius: 12, flexGrow: 0 })
      .children(
        ...Array.from({ length: columns }, (_, column) =>
          h.view
            .key(String(column))
            .style({ flexGrow: 1 })
            .children(
              ...node.children.map((row, index) => {
                const cell = row.children[column]
                const font = { fontSize: index === 0 ? 13 : 14, lineHeight: 23 }
                const effects = { flag: false }
                const children = cell ? inlineChildren(cell, false, 'alt', font, effects) : []
                const text = h.text
                  .prop('numberOfLines', 1)
                  .style({
                    paddingHorizontal: 12,
                    paddingVertical: 7,
                    ...font,
                    borderTopWidth: index === 0 ? 0 : 1,
                    borderTopColor: palette.line,
                    ...(index === 0 ? { fontWeight: '600', color: palette.muted } : { color: look.color }),
                  })
                  .children(...children)
                return textBlock(String(index), effects.flag, text)
              }),
            ),
        ),
      )
  }

  const blocks = (node: Nodes, key: string): ReadonlyArray<Block> =>
    'children' in node ? node.children.flatMap((child, index) => block(child, `${key}/${index}`)) : []

  const block = (node: RootContent, key: string): ReadonlyArray<Block> => {
    const shown = plainBlock(node, key)
    const isPassage =
      node.type === 'paragraph' || node.type === 'heading' || node.type === 'table' || node.type === 'code'
    return isPassage && shown.length > 0 ? (context.passage?.(key, node, shown) ?? shown) : shown
  }

  const numberOf = (list: List, index: number) => {
    const isGone = ({ data }: List['children'][number]) => data?.change === 'old'
    if (isGone(list.children[index]!)) return ''
    const before = list.children.slice(0, index).filter((item) => !isGone(item)).length
    return `${(list.start ?? 1) + before}.`
  }

  const plainBlock = (node: RootContent, key: string): ReadonlyArray<Block> => {
    switch (node.type) {
      case 'paragraph':
        return paragraph(key, node)
      case 'heading': {
        const effects = { flag: false }
        const headingLook = look.heading(node.depth)
        const children = inlineChildren(node, false, 'alt', headingLook, effects)
        return [
          textBlock(
            key,
            effects.flag,
            h.text
              .prop('accessibilityRole', 'header')
              .style({
                color: look.color,
                ...headingLook,
              })
              .children(...children),
          ),
        ]
      }
      case 'code':
        if (node.lang === 'mermaid') return [diagram(key, node.value)]
        return context.commands && SHELLS.has(node.lang ?? '')
          ? [command(key, node)]
          : [CodeBlock(h, palette, node.value).key(key)]
      case 'thematicBreak':
        return [h.view.key(key).style({ height: 1, backgroundColor: palette.line })]
      case 'blockquote':
        return [
          h.view
            .key(key)
            .style({ borderLeftWidth: 3, borderLeftColor: palette.line, paddingLeft: 10, gap: 8 })
            .children(...blocks(node, key)),
        ]
      case 'list':
        return [
          h.view
            .key(key)
            .style({ gap: look.listGap })
            .children(
              ...node.children.map((item, index) =>
                h.view
                  .key(String(index))
                  .style({ flexDirection: 'row' })
                  .children(
                    look.listDot && !node.ordered && typeof item.checked !== 'boolean'
                      ? h.view
                          .style({
                            width: look.listMarker.minWidth,
                            height: look.lineHeight,
                            paddingLeft: look.listDot.left,
                            justifyContent: 'center',
                          })
                          .children(
                            h.view.style({
                              width: look.listDot.size,
                              height: look.listDot.size,
                              borderRadius: look.listDot.size / 2,
                              backgroundColor: look.listDot.color,
                            }),
                          )
                      : h.text
                          .style({ ...body, color: palette.muted, ...look.listMarker })
                          .prop(
                            'accessibilityLabel',
                            item.checked === true ? 'done' : item.checked === false ? 'open' : undefined,
                          )
                          .children(
                            item.checked === true
                              ? '☑'
                              : item.checked === false
                                ? '☐'
                                : node.ordered
                                  ? numberOf(node, index)
                                  : '•',
                          ),
                    h.view
                      .style({ flex: 1, minWidth: 0, gap: 4 })
                      .children(...blocks(item, `${key}/${index}`)),
                  ),
              ),
            ),
        ]
      case 'table':
        if (look.wide === 'scrolls') return [wideTable(key, node)]
        return [
          h.view
            .key(key)
            .style({ borderWidth: 1, borderColor: palette.line, borderRadius: 6 })
            .children(
              ...node.children.map((row, rowIndex) =>
                h.view
                  .key(String(rowIndex))
                  .style({
                    flexDirection: 'row',
                    borderTopWidth: rowIndex === 0 ? 0 : 1,
                    borderTopColor: palette.line,
                  })
                  .children(
                    ...row.children.map((cell, cellIndex) =>
                      h.text
                        .key(String(cellIndex))
                        .style({
                          ...body,
                          flex: 1,
                          padding: 6,
                          fontSize: 13,
                          fontWeight: rowIndex === 0 ? '600' : '400',
                        })
                        .children(...inlineChildren(cell, false, 'alt', { ...body, fontSize: 13 })),
                    ),
                  ),
              ),
            ),
        ]
      case 'html': {
        const shown = htmlImages(node.value)
        return shown.length === 0
          ? [
              h.text
                .key(key)
                .style({ ...monospace, fontSize: 13, color: palette.muted })
                .children(node.value),
            ]
          : shown.map((one, index) => image(`${key}/image${index}`, one.src, one.alt))
      }
      case 'definition':
        return []
      default:
        return [h.text.key(key).style(body).children(textOf(node))]
    }
  }

  return {
    blocks,
    inline: (node: Nodes, font: MentionFont) => inlineChildren(node, false, 'alt', font),
    mentionText,
  }
}

export const Code = (h: H, palette: Palette, text: string) =>
  h.text
    .prop('selectable', true)
    .style({
      ...monospace,
      fontSize: 13,
      color: palette.text,
      backgroundColor: palette.sunken,
      borderRadius: 8,
      padding: 10,
    })
    .children(text)

const WideCode = (h: H, palette: Palette, text: string) =>
  h.scroll
    .horizontal()
    .prop('nestedScrollEnabled', true)
    .prop('contentContainerStyle', { paddingHorizontal: 13, paddingVertical: 11 })
    .style({ backgroundColor: palette.sunken, borderRadius: 12, flexGrow: 0 })
    .children(
      h.text
        .prop('selectable', true)
        .style({ ...monospace, fontSize: 13, lineHeight: 19, color: palette.text })
        .children(text),
    )

export const ParsedMarkdown = (h: H, context: MarkdownContext, { root, definitions }: Parsed) =>
  h.view.style({ gap: 10 }).children(...renderer(h, context, definitions).blocks(root, 'md'))

export const Markdown = (h: H, context: MarkdownContext, markdown: string, skipHeading = false) => {
  const { root, definitions } = parsedMarkdown(markdown)
  const shown = skipHeading ? { ...root, children: root.children.slice(1) } : root
  return h.view.style({ gap: 10 }).children(...renderer(h, context, definitions).blocks(shown, 'md'))
}

export const InlineMarkdown = (
  h: H,
  context: MarkdownContext,
  text: string,
  font: MentionFont,
): ReadonlyArray<Inline> => {
  const line = onlyParagraph(text)
  const shown = renderer(h, context, line?.shown.definitions ?? new Map())
  return line ? shown.inline(line.only, font) : shown.mentionText(text, font)
}
