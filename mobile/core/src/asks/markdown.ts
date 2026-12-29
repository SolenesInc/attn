import { ASK_SHELLS } from '../goValues.generated'
import { decodeNamedCharacterReference } from 'decode-named-character-reference'
import type { Code, Nodes, Root } from 'mdast'
import type { Part } from './ask'
import { mentionOfWhole, type Mention, type MentionIndex } from '../mentions'
import { fromMarkdown } from 'mdast-util-from-markdown'
import { gfmFromMarkdown } from 'mdast-util-gfm'
import { gfm } from 'micromark-extension-gfm'

const walk = (node: Nodes, visit: (node: Nodes) => void) => {
  visit(node)
  if ('children' in node) for (const child of node.children) walk(child, visit)
}

const attribute = (tag: string, name: string): string | undefined => {
  const match = new RegExp(`\\s${name}\\s*=\\s*(?:"([^"]*)"|'([^']*)'|([^\\s>]+))`, 'i').exec(tag)
  const value = match?.[1] ?? match?.[2] ?? match?.[3]
  return value === undefined ? undefined : decodeReferences(value)
}

const decodeReferences = (value: string) =>
  value.replace(/&(#x[0-9a-f]+|#[0-9]+|[a-z][a-z0-9]*);/gi, (reference, name: string) => {
    if (name[0] !== '#') return decodeNamedCharacterReference(name) || reference
    const code =
      name[1] === 'x' || name[1] === 'X' ? parseInt(name.slice(2), 16) : parseInt(name.slice(1), 10)
    return code > 0 && code <= 0x10ffff ? String.fromCodePoint(code) : reference
  })

export const htmlImages = (html: string): ReadonlyArray<{ readonly src: string; readonly alt: string }> =>
  [...html.matchAll(/<img\b[^>]*>/gi)].flatMap(([tag]) => {
    const src = attribute(tag, 'src')
    return src ? [{ src, alt: attribute(tag, 'alt') ?? '' }] : []
  })

export type Parsed = {
  readonly root: Root
  readonly definitions: ReadonlyMap<string, string>
  readonly images: ReadonlyArray<{ readonly src: string; readonly alt: string }>
  readonly diagrams: ReadonlyArray<string>
}

export const parseMarkdown = (markdown: string): Parsed => {
  const root = fromMarkdown(markdown, { extensions: [gfm()], mdastExtensions: [gfmFromMarkdown()] })
  const definitions = new Map<string, string>()
  walk(root, (node) => {
    if (node.type === 'definition' && !definitions.has(node.identifier))
      definitions.set(node.identifier, node.url)
  })
  const images: Array<{ src: string; alt: string }> = []
  const diagrams: Array<string> = []
  walk(root, (node) => {
    if (node.type === 'image' && node.url) images.push({ src: node.url, alt: node.alt ?? '' })
    if (node.type === 'imageReference') {
      const src = definitions.get(node.identifier)
      if (src) images.push({ src, alt: node.alt ?? '' })
    }
    if (node.type === 'html') images.push(...htmlImages(node.value))
    if (node.type === 'code' && node.lang === 'mermaid') diagrams.push(node.value)
  })
  return { root, definitions, images, diagrams }
}

let parsed = new Map<string, Parsed>()

export const parsedMarkdown = (markdown: string): Parsed => {
  const cached = parsed.get(markdown)
  if (cached) return cached
  const fresh = parseMarkdown(markdown)
  parsed.set(markdown, fresh)
  return fresh
}

export const keepParsed = (markdowns: Iterable<string>) => {
  const kept = new Map<string, Parsed>()
  for (const markdown of markdowns) kept.set(markdown, parsedMarkdown(markdown))
  parsed = kept
}

const surfaceAddress = /^attn:\/\/surface\/([^/?#]+)\/?(?:#.*)?$/

/** The surface that an address names. */
export const surfaceLink = (url: string): string | null => surfaceAddress.exec(url)?.[1] ?? null

/** The surfaces that a text links, each once, in the order of their first link. */
export const linkedSurfaces = (
  markdown: string,
  { root, definitions } = parsedMarkdown(markdown),
): ReadonlyArray<string> => {
  if (!markdown.includes('attn://surface/')) return []
  const linked = new Set<string>()
  walk(root, (node) => {
    const url =
      node.type === 'link'
        ? node.url
        : node.type === 'linkReference'
          ? definitions.get(node.identifier)
          : undefined
    const surface = url === undefined ? null : surfaceLink(url)
    if (surface !== null) linked.add(surface)
  })
  return [...linked]
}

export type Visuals = { readonly images: ReadonlyArray<string>; readonly diagrams: ReadonlyArray<string> }

export const visualsOf = (markdowns: ReadonlyArray<string>): Visuals => {
  const images = new Set<string>()
  const diagrams = new Set<string>()
  for (const markdown of markdowns) {
    const shown = parsedMarkdown(markdown)
    for (const image of shown.images) images.add(image.src)
    for (const code of shown.diagrams) diagrams.add(code)
  }
  return { images: [...images], diagrams: [...diagrams] }
}

export type ImageView =
  | { readonly status: 'loading' }
  | { readonly status: 'loaded'; readonly url: string }
  | { readonly status: 'failed'; readonly message: string }

export type DiagramView =
  | { readonly status: 'loading' }
  | { readonly status: 'rendered'; readonly svg: string; readonly width: number }
  | { readonly status: 'failed'; readonly message: string }

export const SHELLS = new Set<string>(ASK_SHELLS)

const shellBlocks = (markdown: string): ReadonlyArray<Code> => {
  const found: Array<Code> = []
  walk(parsedMarkdown(markdown).root, (node) => {
    if (node.type === 'code' && SHELLS.has(node.lang ?? '')) found.push(node)
  })
  return found
}

export const commandBlockIndexes = (parts: ReadonlyArray<Part>): ReadonlyArray<ReadonlyMap<Code, number>> => {
  let index = 0
  return parts.map(
    (part) =>
      new Map(
        part.markdown === null ? [] : shellBlocks(part.markdown).map((node) => [node, ++index] as const),
      ),
  )
}

export const textOf = (node: Nodes): string =>
  node.type === 'image' || node.type === 'imageReference'
    ? (node.alt ?? '')
    : 'value' in node
      ? node.value
      : 'children' in node
        ? node.children.map(textOf).join('')
        : ''

export const onlyParagraph = (text: string) => {
  const shown = parsedMarkdown(text)
  const [only] = shown.root.children
  return shown.root.children.length === 1 && only?.type === 'paragraph' ? { only, shown } : null
}

export const plainInline = (text: string): string => {
  const line = onlyParagraph(text)
  return line ? textOf(line.only) : text
}

const links = (
  node: Nodes,
  { definitions }: Parsed,
  mentions: MentionIndex | null,
  isKnown: (mention: Mention) => boolean,
) => {
  const targets = new Set<string>()
  const collect = (part: Nodes) => {
    if (part.type === 'link') targets.add(part.url)
    else if (part.type === 'linkReference') {
      const url = definitions.get(part.identifier)
      if (url) targets.add(url)
    } else if (part.type === 'text' && mentions) {
      for (const piece of mentions.split(part.value))
        if (typeof piece !== 'string' && isKnown(piece.mention)) targets.add(piece.mention.id)
    } else if (part.type === 'inlineCode') {
      const mention = mentionOfWhole(mentions, part.value)
      if (mention && isKnown(mention)) targets.add(mention.id)
    } else if ('children' in part) part.children.forEach(collect)
  }
  collect(node)
  return targets
}

export const redundantTitle = (
  subject: string,
  first: string,
  mentions: MentionIndex | null,
  isKnown: (mention: Mention) => boolean = () => true,
) => {
  const body = parsedMarkdown(first)
  const heading = body.root.children[0]
  if (heading?.type !== 'heading' || heading.depth !== 1 || !textOf(heading).trim()) return null
  const targets = links(heading, body, mentions, isKnown)
  const label = onlyParagraph(subject)
  if (label && [...links(label.only, label.shown, mentions, isKnown)].some((url) => !targets.has(url)))
    return targets.size ? null : 'heading'
  return 'subject'
}
