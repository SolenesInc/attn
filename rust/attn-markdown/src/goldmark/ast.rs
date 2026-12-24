use super::text::Segment;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeId(u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alignment {
    None,
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug)]
pub struct Text {
    pub segment: Segment,
    pub soft_line_break: bool,
    pub hard_line_break: bool,
    pub raw: bool,
}

#[derive(Clone, Debug)]
pub struct Delimiter {
    pub(super) segment: Segment,
    pub(super) can_open: bool,
    pub(super) can_close: bool,
    pub(super) length: isize,
    pub(super) original_length: isize,
    pub(super) char: u8,
    pub(super) previous: Option<NodeId>,
    pub(super) next: Option<NodeId>,
}

#[derive(Clone, Debug)]
pub struct LinkLabelState {
    pub(super) segment: Segment,
    pub(super) is_image: bool,
    pub(super) prev: Option<NodeId>,
    pub(super) next: Option<NodeId>,
    pub(super) first: Option<NodeId>,
    pub(super) last: Option<NodeId>,
}

#[derive(Clone, Debug)]
pub enum Kind {
    Document,
    TextBlock,
    Paragraph,
    Heading {
        level: isize,
    },
    ThematicBreak,
    CodeBlock,
    FencedCodeBlock {
        info: Option<Segment>,
    },
    Blockquote,
    List {
        marker: u8,
        is_tight: bool,
        start: i64,
    },
    ListItem {
        offset: isize,
    },
    HtmlBlock {
        html_type: u8,
        closure: Option<Segment>,
    },
    LinkReferenceDefinition,
    Table {
        alignments: Vec<Alignment>,
    },
    TableHeader,
    TableRow,
    TableCell,
    Text(Text),
    CodeSpan,
    Emphasis {
        level: isize,
    },
    Strikethrough,
    Link {
        destination: Vec<u8>,
    },
    Image {
        destination: Vec<u8>,
    },
    AutoLink {
        value: Segment,
        protocol: Option<&'static str>,
    },
    RawHtml {
        segments: Vec<Segment>,
    },
    TaskCheckBox {
        checked: bool,
    },
    Delimiter(Delimiter),
    LinkLabelState(LinkLabelState),
}

#[derive(Debug)]
struct Node {
    kind: Kind,
    first_child: Option<NodeId>,
    last_child: Option<NodeId>,
    parent: Option<NodeId>,
    next: Option<NodeId>,
    prev: Option<NodeId>,
    child_count: isize,
    lines: Vec<Segment>,
    blank_previous_lines: bool,
}

#[derive(Debug, Default)]
pub struct Tree {
    nodes: Vec<Node>,
}

impl Tree {
    pub(crate) fn add(&mut self, kind: Kind) -> NodeId {
        self.nodes.push(Node {
            kind,
            first_child: None,
            last_child: None,
            parent: None,
            next: None,
            prev: None,
            child_count: 0,
            lines: Vec::new(),
            blank_previous_lines: false,
        });
        NodeId(self.nodes.len() as u32 - 1)
    }

    pub(crate) fn add_text(&mut self, segment: Segment, raw: bool) -> NodeId {
        self.add(Kind::Text(Text {
            segment,
            soft_line_break: false,
            hard_line_break: false,
            raw,
        }))
    }

    fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.0 as usize]
    }

    fn node_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.nodes[id.0 as usize]
    }

    pub fn kind(&self, id: NodeId) -> &Kind {
        &self.node(id).kind
    }

    pub(crate) fn kind_mut(&mut self, id: NodeId) -> &mut Kind {
        &mut self.node_mut(id).kind
    }

    pub fn first_child(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).first_child
    }

    pub(crate) fn last_child(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).last_child
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).parent
    }

    pub fn next_sibling(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).next
    }

    pub(crate) fn previous_sibling(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).prev
    }

    pub(crate) fn child_count(&self, id: NodeId) -> isize {
        self.node(id).child_count
    }

    pub fn children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(self.first_child(id), |&child| self.next_sibling(child))
    }

    /// The node and all that it holds, each before what it holds.
    pub fn within(&self, root: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(Some(root), move |&node| {
            self.first_child(node).or_else(|| {
                let up = std::iter::successors(Some(node), |&node| self.parent(node));
                up.take_while(|&node| node != root)
                    .find_map(|node| self.next_sibling(node))
            })
        })
    }

    pub fn lines(&self, id: NodeId) -> &[Segment] {
        &self.node(id).lines
    }

    pub(crate) fn lines_mut(&mut self, id: NodeId) -> &mut Vec<Segment> {
        &mut self.node_mut(id).lines
    }

    pub(crate) fn has_blank_previous_lines(&self, id: NodeId) -> bool {
        self.node(id).blank_previous_lines
    }

    pub(crate) fn set_blank_previous_lines(&mut self, id: NodeId, blank: bool) {
        self.node_mut(id).blank_previous_lines = blank;
    }

    pub fn is_paragraph(&self, id: NodeId) -> bool {
        matches!(self.kind(id), Kind::Paragraph)
    }

    pub(crate) fn delimiter(&self, id: NodeId) -> &Delimiter {
        match self.kind(id) {
            Kind::Delimiter(delimiter) => delimiter,
            other => panic!("{other:?} is not a delimiter"),
        }
    }

    pub(crate) fn delimiter_mut(&mut self, id: NodeId) -> &mut Delimiter {
        match self.kind_mut(id) {
            Kind::Delimiter(delimiter) => delimiter,
            other => panic!("{other:?} is not a delimiter"),
        }
    }

    pub(crate) fn label(&self, id: NodeId) -> &LinkLabelState {
        match self.kind(id) {
            Kind::LinkLabelState(state) => state,
            other => panic!("{other:?} is not a link label"),
        }
    }

    pub(crate) fn label_mut(&mut self, id: NodeId) -> &mut LinkLabelState {
        match self.kind_mut(id) {
            Kind::LinkLabelState(state) => state,
            other => panic!("{other:?} is not a link label"),
        }
    }

    fn ensure_isolated(&mut self, id: NodeId) {
        if let Some(parent) = self.parent(id) {
            self.remove_child(parent, id);
        }
    }

    pub(crate) fn remove_child(&mut self, parent: NodeId, child: NodeId) {
        if self.parent(child) != Some(parent) {
            return;
        }
        self.node_mut(parent).child_count -= 1;
        let (prev, next) = (self.node(child).prev, self.node(child).next);
        match prev {
            Some(prev) => self.node_mut(prev).next = next,
            None => self.node_mut(parent).first_child = next,
        }
        match next {
            Some(next) => self.node_mut(next).prev = prev,
            None => self.node_mut(parent).last_child = prev,
        }
        let child = self.node_mut(child);
        child.parent = None;
        child.prev = None;
        child.next = None;
    }

    pub(crate) fn append_child(&mut self, parent: NodeId, child: NodeId) {
        self.ensure_isolated(child);
        let last = self.node(parent).last_child;
        match last {
            None => self.node_mut(parent).first_child = Some(child),
            Some(last) => self.node_mut(last).next = Some(child),
        }
        self.node_mut(child).prev = last;
        self.node_mut(child).parent = Some(parent);
        self.node_mut(parent).last_child = Some(child);
        self.node_mut(parent).child_count += 1;
    }

    pub(crate) fn replace_child(&mut self, parent: NodeId, old: NodeId, new: NodeId) {
        self.insert_before(parent, Some(old), new);
        self.remove_child(parent, old);
    }

    pub(crate) fn insert_after(&mut self, parent: NodeId, after: NodeId, new: NodeId) {
        self.insert_before(parent, self.next_sibling(after), new);
    }

    pub(crate) fn insert_before(&mut self, parent: NodeId, before: Option<NodeId>, new: NodeId) {
        self.node_mut(parent).child_count += 1;
        let Some(before) = before else {
            self.append_child(parent, new);
            return;
        };
        self.ensure_isolated(new);
        if self.parent(before) != Some(parent) {
            return;
        }
        let prev = self.node(before).prev;
        match prev {
            Some(prev) => self.node_mut(prev).next = Some(new),
            None => self.node_mut(parent).first_child = Some(new),
        }
        self.node_mut(new).prev = prev;
        self.node_mut(new).next = Some(before);
        self.node_mut(before).prev = Some(new);
        self.node_mut(new).parent = Some(parent);
    }

    fn extend_text(&mut self, id: Option<NodeId>, segment: Segment) -> bool {
        let Some(id) = id else { return false };
        match self.kind_mut(id) {
            Kind::Text(text) if text.segment.stop == segment.start && !text.soft_line_break => {
                text.segment = text.segment.with_stop(segment.stop);
                true
            }
            _ => false,
        }
    }

    pub(crate) fn merge_or_append_text(&mut self, parent: NodeId, segment: Segment) {
        if !self.extend_text(self.last_child(parent), segment) {
            let text = self.add_text(segment, false);
            self.append_child(parent, text);
        }
    }

    pub(crate) fn merge_or_replace_text(&mut self, node: NodeId, segment: Segment) {
        let parent = self.parent(node).expect("node is in the tree");
        if self.extend_text(self.previous_sibling(node), segment) {
            self.remove_child(parent, node);
        } else {
            let text = self.add_text(segment, false);
            self.replace_child(parent, node, text);
        }
    }
}
