import type { Html, HtmlBuilder } from 'foldkit/html'
import type { Nodes, RootContent } from 'mdast'
import {
  SHELLS,
  htmlImages,
  onlyParagraph,
  parsedMarkdown,
  textOf,
  type DiagramView,
  type ImageView,
} from 'attn-phone-core/asks/markdown'
import type { SeedMentionIndex } from 'attn-phone-core/asks/seedMentions'

const readableDiagramScale = 0.7

export type MarkdownContext<Message> = {
  readonly image: (src: string) => ImageView
  readonly diagram: (code: string) => DiagramView
  readonly zoomImage: (url: string, alt: string) => Message
  readonly zoomDiagram: (svg: string) => Message
  readonly seedMentions?: SeedMentionIndex | null
  readonly openMention?: (seedId: string) => Message
  readonly followLink?: Message
  readonly files?: ReadonlyMap<string, { readonly machine: string; readonly path: string }>
  readonly commands?: {
    readonly place: (address: string) => { readonly machine: string; readonly path: string } | null
    readonly copy: (text: string) => Message
    readonly copied: (text: string) => { readonly failure: string | null } | null
  }
}

export const mentionText = <Message>(
  text: string,
  context: MarkdownContext<Message>,
  h: HtmlBuilder<Message>,
): Array<Html | string> =>
  context.seedMentions && context.openMention
    ? context.seedMentions
        .split(text)
        .map((piece) =>
          typeof piece === 'string'
            ? piece
            : h.button(
                [
                  h.Type('button'),
                  h.Class('seed-mention'),
                  h.OnClick(context.openMention!(piece.seedId), { propagation: 'Stop' }),
                ],
                [piece.text],
              ),
        )
    : [text]

type ImageShown = 'drawn' | 'as its alt text'

const renderer = <Message>(
  definitions: ReadonlyMap<string, string>,
  context: MarkdownContext<Message>,
  h: HtmlBuilder<Message>,
  images: ImageShown,
) => {
  const children = (node: Nodes, inLink = false): Array<Html | string> =>
    'children' in node ? node.children.map((child: RootContent) => render(child, inLink)) : []

  const image = (src: string, alt: string): Html | string => {
    if (images === 'as its alt text') return alt
    const shown = context.image(src)
    switch (shown.status) {
      case 'loaded':
        return h.button(
          [
            h.Class('md-image'),
            h.Type('button'),
            h.AriaLabel(`Open ${alt || 'the image'} full screen`),
            h.OnClick(context.zoomImage(shown.url, alt)),
          ],
          [h.img([h.Src(shown.url), h.Alt(alt)])],
        )
      case 'loading':
        return h.span([h.Class('md-image placeholder')], [alt ? `Loading ${alt}…` : 'Loading image…'])
      case 'failed':
        return h.span([h.Class('md-image failed'), h.Role('img'), h.AriaLabel(alt)], [shown.message])
    }
  }

  const diagram = (code: string): Html => {
    const shown = context.diagram(code)
    switch (shown.status) {
      case 'rendered':
        return h.div(
          [h.Class('md-diagram')],
          [
            h.button(
              [
                h.Type('button'),
                h.AriaLabel('Open the diagram full screen'),
                h.Style({ minWidth: `${Math.round(shown.width * readableDiagramScale)}px` }),
                h.OnClick(context.zoomDiagram(shown.svg)),
                h.InnerHTML(shown.svg),
              ],
              [],
            ),
          ],
        )
      case 'loading':
        return h.pre([h.Class('md-diagram placeholder')], [code])
      case 'failed':
        return h.div(
          [h.Class('md-diagram failed')],
          [h.p([], [`Diagram failed to render: ${shown.message}`]), h.pre([], [code])],
        )
    }
  }

  const linkAttributes = (href: string) => [
    h.Href(href),
    h.Target('_blank'),
    h.Rel('noopener'),
    ...(context.followLink ? [h.OnClick(context.followLink, { propagation: 'Stop' })] : []),
  ]

  const placeText = (place: { readonly machine: string; readonly path: string }): string =>
    [place.machine, place.path].filter(Boolean).join(' · ')

  const link = (href: string, node: Nodes): Html => {
    const file = context.files?.get(href)
    return file
      ? h.span(
          [h.Class('md-file'), h.DataAttribute('testid', 'ask-file')],
          [...children(node, true), ' ', h.code([], [placeText(file)])],
        )
      : h.a(linkAttributes(href), children(node, true))
  }

  const command = (
    text: string,
    address: string,
    commands: NonNullable<MarkdownContext<Message>['commands']>,
  ) => {
    const place = commands.place(address)
    const shownPlace = place ? placeText(place) : ''
    const copied = commands.copied(text)
    return h.div(
      [h.Class('md-command'), h.DataAttribute('testid', 'ask-command')],
      [
        h.pre([], [h.code([], [text])]),
        h.div(
          [h.Class('md-command-bar')],
          [
            h.button(
              [h.Class('md-command-copy'), h.OnClick(commands.copy(text))],
              [copied && copied.failure === null ? 'Copied' : 'Copy'],
            ),
            ...(shownPlace ? [h.code([h.DataAttribute('testid', 'ask-command-place')], [shownPlace])] : []),
          ],
        ),
        copied?.failure
          ? h.p(
              [h.Class('error'), h.DataAttribute('testid', 'ask-command-copy-error')],
              [`Not copied: ${copied.failure}`],
            )
          : h.empty,
      ],
    )
  }

  const render = (node: RootContent, inLink = false): Html | string => {
    switch (node.type) {
      case 'text':
        return inLink ? node.value : h.span([], mentionText(node.value, context, h))
      case 'paragraph':
        return h.p([], children(node, inLink))
      case 'heading':
        return [h.h1, h.h2, h.h3, h.h4, h.h5, h.h6][node.depth - 1]!([], children(node, inLink))
      case 'emphasis':
        return h.em([], children(node, inLink))
      case 'strong':
        return h.strong([], children(node, inLink))
      case 'delete':
        return h.del([], children(node, inLink))
      case 'inlineCode':
        return h.code([], [node.value])
      case 'code':
        if (node.lang === 'mermaid') {
          return diagram(node.value)
        }
        return context.commands && SHELLS.has(node.lang ?? '')
          ? command(node.value, node.meta?.trim().split(/\s+/, 1)[0] ?? '', context.commands)
          : h.pre([], [h.code([], [node.value])])
      case 'break':
        return h.br([])
      case 'thematicBreak':
        return h.hr([])
      case 'blockquote':
        return h.blockquote([], children(node, inLink))
      case 'list':
        return (node.ordered ? h.ol : h.ul)([h.Class('md-list')], children(node, inLink))
      case 'listItem':
        return h.li(
          [],
          node.checked === null || node.checked === undefined
            ? children(node, inLink)
            : [
                h.span(
                  [
                    h.Class(`md-check${node.checked ? ' checked' : ''}`),
                    h.AriaLabel(node.checked ? 'done' : 'open'),
                  ],
                  [],
                ),
                ...children(node, inLink),
              ],
        )
      case 'link':
        return link(node.url, node)
      case 'image':
        return image(node.url, node.alt ?? '')
      case 'imageReference': {
        const src = definitions.get(node.identifier)
        return src ? image(src, node.alt ?? '') : `![${node.alt ?? ''}]`
      }
      case 'linkReference': {
        const href = definitions.get(node.identifier)
        return href ? link(href, node) : textOf(node)
      }
      case 'definition':
        return ''
      case 'table':
        return h.div([h.Class('md-table')], [h.table([], [h.tbody([], children(node, inLink))])])
      case 'tableRow':
        return h.tr([], children(node, inLink))
      case 'tableCell':
        return h.td([], children(node, inLink))
      case 'html': {
        const images = htmlImages(node.value)
        return images.length > 0
          ? h.span(
              [],
              images.map((shown) => image(shown.src, shown.alt)),
            )
          : h.code([h.Class('md-html')], [node.value])
      }
      default:
        return textOf(node)
    }
  }

  return children
}

export const renderMarkdown = <Message>(
  markdown: string,
  context: MarkdownContext<Message>,
  h: HtmlBuilder<Message>,
): Html => {
  const { root, definitions } = parsedMarkdown(markdown)
  return h.div([h.Class('markdown')], renderer(definitions, context, h, 'drawn')(root))
}

export const renderInline = <Message>(
  text: string,
  context: MarkdownContext<Message>,
  h: HtmlBuilder<Message>,
): Array<Html | string> => {
  const line = onlyParagraph(text)
  return line
    ? renderer(line.shown.definitions, context, h, 'as its alt text')(line.only)
    : mentionText(text, context, h)
}
