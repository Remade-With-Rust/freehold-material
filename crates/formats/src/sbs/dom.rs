//! A read-only XML tree for SBS packages: rusty_xml (Remade With Rust) parses and checks the
//! document, and this module gives MaterialCraft's readers the small part of roxmltree's `Document`
//! and `Node` they were written against (tag names, attributes, children, descendants, parents,
//! and each element's byte range in the source text).
//!
//! rusty_xml's tree keeps no source positions, and MaterialCraft copies some elements through
//! verbatim (unknown filters' parameters, unknown functions' data), so the byte ranges come from a
//! scan of the source after rusty_xml has accepted it: in a well-formed document without a DTD,
//! the n-th start tag in the text is the n-th element of the tree in document order. The scan
//! and the tree must agree on the number of elements, or the document is refused.
//!
//! As roxmltree was used: a DTD is refused, the encoding named in the XML declaration is ignored
//! (the text is already UTF-8), and a document with more nodes than the caller allows is refused.
//! Unlike libxml2's defaults, text nodes over 10 MB are accepted (`XML_PARSE_HUGE`), because an
//! SBS package can embed a resource as one long base64 text.

use std::ops::Range;

use rusty_xml::{NodeId, NodeKind, XmlDoc};

/// What a parse allows, as roxmltree's `ParsingOptions` did.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ParsingOptions {
    /// Whether a `<!DOCTYPE>` is accepted (MaterialCraft never accepts one).
    pub allow_dtd: bool,
    /// The most nodes (elements, text, comments and processing instructions) a document may have.
    pub nodes_limit: u32,
}

impl Default for ParsingOptions {
    fn default() -> Self {
        Self { allow_dtd: false, nodes_limit: u32::MAX }
    }
}

/// Why a document was refused.
#[derive(Debug)]
pub(crate) enum Error {
    /// rusty_xml found the document not well-formed (its message, with line and column).
    Xml(String),
    /// The document has a `<!DOCTYPE>`.
    Dtd,
    /// The document has more nodes than allowed.
    NodesLimitReached,
    /// The document has no root element.
    NoRoot,
    /// The scan of the source found a different number of elements than the tree has.
    Spans,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Xml(m) => f.write_str(m),
            Error::Dtd => f.write_str("a DTD is not allowed"),
            Error::NodesLimitReached => f.write_str("nodes limit reached"),
            Error::NoRoot => f.write_str("the document has no root element"),
            Error::Spans => f.write_str("the element positions could not be read"),
        }
    }
}

impl std::error::Error for Error {}

/// A parsed document and the text it was parsed from.
pub(crate) struct Document<'input> {
    doc: XmlDoc,
    text: &'input str,
    root: NodeId,
    /// Element number (document order) by node index; `u32::MAX` for other nodes.
    ordinal: Vec<u32>,
    /// Each element's byte range in `text`, by element number.
    spans: Vec<Range<usize>>,
}

impl<'input> Document<'input> {
    /// Parses `text` with the default options (no DTD, no node limit).
    #[cfg(test)]
    pub(crate) fn parse(text: &'input str) -> Result<Self, Error> {
        Self::parse_with_options(text, ParsingOptions::default())
    }

    /// Parses `text` within `options`.
    pub(crate) fn parse_with_options(text: &'input str, options: ParsingOptions) -> Result<Self, Error> {
        use rusty_xml::{XML_PARSE_HUGE, XML_PARSE_IGNORE_ENC, XML_PARSE_NO_XXE, XML_PARSE_NONET};
        if !options.allow_dtd && has_doctype(text) {
            return Err(Error::Dtd);
        }
        let flags = XML_PARSE_NONET | XML_PARSE_NO_XXE | XML_PARSE_IGNORE_ENC | XML_PARSE_HUGE;
        // rusty_xml 0.10.2 still converts from an encoding the declaration names, despite
        // XML_PARSE_IGNORE_ENC and the "UTF-8" given here, so such a declaration is handed over
        // naming UTF-8 (the text is UTF-8 already; roxmltree ignored the name too).
        let source = utf8_declaration(text);
        let doc = rusty_xml::xml_read_memory(source.as_bytes(), None, Some("UTF-8"), flags).map_err(|e| Error::Xml(e.to_string()))?;
        if !options.allow_dtd && doc.dtd.is_some() {
            return Err(Error::Dtd);
        }
        let root = doc.xml_doc_get_root_element().ok_or(Error::NoRoot)?;
        let mut ordinal = vec![u32::MAX; doc.len()];
        let mut nodes: u64 = 1;
        let mut elements: u32 = 0;
        let mut stack = vec![NodeId::DOCUMENT];
        // Preorder over the tree (attributes aren't children, so they aren't visited).
        while let Some(id) = stack.pop() {
            for child in doc.children(id).collect::<Vec<_>>().into_iter().rev() {
                stack.push(child);
            }
            if id == NodeId::DOCUMENT {
                continue;
            }
            nodes += 1;
            if nodes > u64::from(options.nodes_limit) {
                return Err(Error::NodesLimitReached);
            }
            if doc.kind(id) == NodeKind::Element {
                if let Some(slot) = ordinal.get_mut(id.index()) {
                    *slot = elements;
                }
                elements += 1;
            }
        }
        let spans = element_spans(text);
        if spans.len() != elements as usize {
            return Err(Error::Spans);
        }
        Ok(Self { doc, text, root, ordinal, spans })
    }

    /// The root element.
    pub(crate) fn root_element(&self) -> Node<'_, 'input> {
        Node { document: self, id: self.root }
    }

    /// The text the document was parsed from.
    pub(crate) fn input_text(&self) -> &'input str {
        self.text
    }
}

/// `text`, or a copy whose XML declaration names UTF-8 when it named another encoding.
fn utf8_declaration(text: &str) -> std::borrow::Cow<'_, str> {
    let Some(decl) = text.strip_prefix("<?xml").and_then(|rest| rest.find("?>").map(|end| &rest[..end])) else {
        return std::borrow::Cow::Borrowed(text);
    };
    let Some(at) = decl.find("encoding") else { return std::borrow::Cow::Borrowed(text) };
    let after = decl[at + "encoding".len()..].trim_start();
    let Some(after) = after.strip_prefix('=') else { return std::borrow::Cow::Borrowed(text) };
    let after = after.trim_start();
    let Some(quote) = after.chars().next().filter(|q| *q == '"' || *q == '\'') else { return std::borrow::Cow::Borrowed(text) };
    let Some(len) = after[1..].find(quote) else { return std::borrow::Cow::Borrowed(text) };
    let name = &after[1..1 + len];
    if name.eq_ignore_ascii_case("utf-8") {
        return std::borrow::Cow::Borrowed(text);
    }
    // Offsets of the name inside `text`: "<?xml" is 5 bytes, then `decl`.
    let start = 5 + (decl.len() - after.len()) + 1;
    let mut fixed = String::with_capacity(text.len() + 5);
    fixed.push_str(&text[..start]);
    fixed.push_str("UTF-8");
    fixed.push_str(&text[start + len..]);
    std::borrow::Cow::Owned(fixed)
}

/// Whether `text` has a `<!DOCTYPE` before its root element.
fn has_doctype(text: &str) -> bool {
    let mut rest = text;
    loop {
        rest = rest.trim_start();
        if let Some(r) = rest.strip_prefix("<?") {
            match r.find("?>") {
                Some(end) => rest = &r[end + 2..],
                None => return false,
            }
        } else if let Some(r) = rest.strip_prefix("<!--") {
            match r.find("-->") {
                Some(end) => rest = &r[end + 3..],
                None => return false,
            }
        } else {
            return rest.starts_with("<!DOCTYPE");
        }
    }
}

/// The byte range of every element in well-formed `text`, in document order: from its start tag's
/// `<` to the end of its end tag (or of its empty-element tag).
fn element_spans(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut spans: Vec<Range<usize>> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut i = 0;
    let find = |from: usize, pat: &[u8]| -> Option<usize> { bytes.get(from..)?.windows(pat.len()).position(|w| w == pat).map(|p| from + p) };
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        let rest = &bytes[i..];
        if rest.starts_with(b"<!--") {
            i = find(i + 4, b"-->").map_or(bytes.len(), |e| e + 3);
        } else if rest.starts_with(b"<![CDATA[") {
            i = find(i + 9, b"]]>").map_or(bytes.len(), |e| e + 3);
        } else if rest.starts_with(b"<?") {
            i = find(i + 2, b"?>").map_or(bytes.len(), |e| e + 2);
        } else if rest.starts_with(b"<!") {
            // A declaration (refused before this scan runs, but stepped over all the same).
            i = find(i + 2, b">").map_or(bytes.len(), |e| e + 1);
        } else if rest.starts_with(b"</") {
            let end = find(i + 2, b">").map_or(bytes.len(), |e| e + 1);
            if let Some(n) = open.pop()
                && let Some(span) = spans.get_mut(n)
            {
                span.end = end;
            }
            i = end;
        } else {
            // A start tag: step over quoted attribute values, which may hold `>` or `/`.
            let start = i;
            let mut j = i + 1;
            let mut quote = 0u8;
            while j < bytes.len() {
                let c = bytes[j];
                if quote != 0 {
                    if c == quote {
                        quote = 0;
                    }
                } else if c == b'"' || c == b'\'' {
                    quote = c;
                } else if c == b'>' {
                    break;
                }
                j += 1;
            }
            let end = (j + 1).min(bytes.len());
            let empty = j > start && bytes.get(j - 1) == Some(&b'/');
            spans.push(start..end);
            if !empty {
                open.push(spans.len() - 1);
            }
            i = end;
        }
    }
    spans
}

/// A node of a [`Document`].
#[derive(Clone, Copy)]
pub(crate) struct Node<'a, 'input> {
    document: &'a Document<'input>,
    id: NodeId,
}

impl PartialEq for Node<'_, '_> {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.document, other.document) && self.id == other.id
    }
}

impl std::fmt::Debug for Node<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Node({:?} {:?})", self.document.doc.kind(self.id), self.tag_name().name())
    }
}

/// An element's name: its local name (SBS packages use no namespaces).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TagName<'a> {
    name: &'a str,
}

impl<'a> TagName<'a> {
    /// The local name, without a prefix.
    pub(crate) fn name(&self) -> &'a str {
        self.name
    }
}

impl<'a, 'input: 'a> Node<'a, 'input> {
    fn doc(&self) -> &'a XmlDoc {
        &self.document.doc
    }

    fn at(&self, id: NodeId) -> Self {
        Node { document: self.document, id }
    }

    /// Whether this is an element.
    pub(crate) fn is_element(&self) -> bool {
        self.doc().kind(self.id) == NodeKind::Element
    }

    /// The element's name; empty for other nodes.
    pub(crate) fn tag_name(&self) -> TagName<'a> {
        TagName { name: if self.is_element() { self.doc().name(self.id) } else { "" } }
    }

    /// Whether this is an element called `name`.
    pub(crate) fn has_tag_name(&self, name: &str) -> bool {
        self.is_element() && self.doc().name(self.id) == name
    }

    /// The value of the attribute `name` (without a namespace).
    pub(crate) fn attribute(&self, name: &str) -> Option<&'a str> {
        let doc = self.doc();
        doc.attrs(self.id).find(|&a| doc.prefix(a).is_none() && doc.name(a) == name).map(|a| doc.content(a))
    }

    /// The child nodes (elements, text, comments and processing instructions), in order.
    pub(crate) fn children(&self) -> impl DoubleEndedIterator<Item = Node<'a, 'input>> + use<'a, 'input> {
        let this = *self;
        let ids: Vec<NodeId> = self.doc().children(self.id).collect();
        ids.into_iter().map(move |id| this.at(id))
    }

    /// This node and everything under it, in document order (roxmltree's `descendants`).
    pub(crate) fn descendants(&self) -> impl Iterator<Item = Node<'a, 'input>> + use<'a, 'input> {
        let this = *self;
        let mut stack = vec![self.id];
        std::iter::from_fn(move || {
            let id = stack.pop()?;
            let doc = this.doc();
            let children: Vec<NodeId> = doc.children(id).collect();
            stack.extend(children.into_iter().rev());
            Some(this.at(id))
        })
    }

    /// The parent node (the document for the root element).
    pub(crate) fn parent(&self) -> Option<Node<'a, 'input>> {
        self.doc().parent(self.id).map(|id| self.at(id))
    }

    /// The document this node belongs to.
    pub(crate) fn document(&self) -> &'a Document<'input> {
        self.document
    }

    /// An element's byte range in the source text (empty for other nodes).
    pub(crate) fn range(&self) -> Range<usize> {
        self.document.ordinal.get(self.id.index()).and_then(|&n| self.document.spans.get(n as usize)).cloned().unwrap_or(0..0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_cover_each_element_from_its_start_tag_to_its_end_tag() {
        let text = "<?xml version=\"1.0\"?>\n<!-- <x> -->\n<a k='&gt;/'><b/><c v=\"a>b\"><![CDATA[<d>]]></c>\n<?pi <e>?></a>";
        let doc = Document::parse(text).unwrap();
        let root = doc.root_element();
        let names: Vec<(&str, &str)> = root.descendants().filter(|n| n.is_element()).map(|n| (n.tag_name().name(), &text[n.range()])).collect();
        assert_eq!(names, [("a", &text[35..]), ("b", "<b/>"), ("c", "<c v=\"a>b\"><![CDATA[<d>]]></c>")]);
        assert_eq!(root.attribute("k"), Some(">/"));
        assert_eq!(root.children().filter(|n| n.is_element()).count(), 2);
        let c = root.descendants().find(|n| n.has_tag_name("c")).unwrap();
        assert_eq!(c.parent().and_then(|a| a.parent()).map(|d| d.tag_name().name()), Some(""));
        assert_eq!(c.parent(), Some(root));
    }

    #[test]
    fn a_dtd_and_too_many_nodes_are_refused() {
        assert!(matches!(Document::parse("<!DOCTYPE a [<!ENTITY e 'x'>]><a>&e;</a>"), Err(Error::Dtd)));
        assert!(matches!(Document::parse("<?xml version='1.0'?><!-- c --><!DOCTYPE a><a/>"), Err(Error::Dtd)));
        let options = ParsingOptions { allow_dtd: false, nodes_limit: 3 };
        assert!(Document::parse_with_options("<a><b/></a>", options).is_ok());
        assert!(matches!(Document::parse_with_options("<a><b/><c/><d/></a>", options), Err(Error::NodesLimitReached)));
        assert!(matches!(Document::parse("<a><b></a>"), Err(Error::Xml(_))));
    }

    #[test]
    fn the_declared_encoding_is_ignored_because_the_text_is_already_utf8() {
        let text = "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><a v=\"\u{e9}\u{4e2d}\"/>";
        let doc = Document::parse(text).unwrap();
        assert_eq!(doc.root_element().attribute("v"), Some("\u{e9}\u{4e2d}"));
    }

    /// Every element of `text` as this tree sees it: name, attributes in order, byte range, and
    /// the text directly inside it.
    fn ours(text: &str) -> Vec<String> {
        let doc = Document::parse(text).unwrap();
        let root = doc.root_element();
        root.descendants()
            .filter(|n| n.is_element())
            .map(|n| {
                let d = n.doc();
                let attrs: Vec<String> = d.attrs(n.id).map(|a| format!("{}={:?}", d.name(a), d.content(a))).collect();
                let inner: String =
                    d.children(n.id).filter(|&c| matches!(d.kind(c), NodeKind::Text | NodeKind::CData)).map(|c| d.content(c).to_string()).collect();
                format!("{} {attrs:?} {:?} {inner:?}", n.tag_name().name(), n.range())
            })
            .collect()
    }

    /// The same, as roxmltree (what MaterialCraft read packages with before) sees it.
    fn theirs(text: &str) -> Vec<String> {
        let doc = roxmltree::Document::parse(text).unwrap();
        doc.root_element()
            .descendants()
            .filter(|n| n.is_element())
            .map(|n| {
                let attrs: Vec<String> = n.attributes().map(|a| format!("{}={:?}", a.name(), a.value())).collect();
                let inner: String = n.children().filter(|c| c.is_text()).filter_map(|c| c.text()).collect();
                format!("{} {attrs:?} {:?} {inner:?}", n.tag_name().name(), n.range())
            })
            .collect()
    }

    /// Parse speed against roxmltree on `MATERIALCRAFT_XML_BENCH` (an SBS file; default the
    /// bundled library), ABBA-ordered pairs, `Instant`. Arms: roxmltree's `Document::parse`,
    /// rusty_xml's tree parse alone (`xml_read_memory`), and this module's `Document::parse`
    /// (that parse plus the span scan and the node walk). `MATERIALCRAFT_XML_BENCH_NULL=1` times
    /// roxmltree against itself. Run with `--release --ignored --nocapture`, pinned.
    #[test]
    #[ignore = "a benchmark"]
    fn parse_speed_against_roxmltree() {
        use std::time::Instant;
        let owned = std::env::var("MATERIALCRAFT_XML_BENCH").ok().map(|p| std::fs::read_to_string(p).unwrap());
        let text = owned.as_deref().unwrap_or(include_str!("../../../../assets/sbs/functions.sbs")).trim_start_matches('\u{feff}');
        let null = std::env::var("MATERIALCRAFT_XML_BENCH_NULL").is_ok();
        let pairs: usize = std::env::var("MATERIALCRAFT_XML_BENCH_PAIRS").ok().and_then(|v| v.parse().ok()).unwrap_or(21);
        let opts = rusty_xml::XML_PARSE_NONET | rusty_xml::XML_PARSE_NO_XXE | rusty_xml::XML_PARSE_IGNORE_ENC | rusty_xml::XML_PARSE_HUGE;
        let theirs = || std::hint::black_box(roxmltree::Document::parse(text).unwrap()).root_element().children().count();
        let tree = || std::hint::black_box(rusty_xml::xml_read_memory(text.as_bytes(), None, Some("UTF-8"), opts).unwrap()).len();
        let ours = || std::hint::black_box(Document::parse(text).unwrap()).root_element().children().count();
        // Work parity: the same elements, attributes and ranges (the parity test above), and the
        // same root child count here.
        assert_eq!(theirs(), ours());
        let reps = 10;
        let time = |f: &dyn Fn() -> usize| {
            let t = Instant::now();
            for _ in 0..reps {
                f();
            }
            t.elapsed().as_secs_f64() / f64::from(reps)
        };
        let arms: [(&str, &dyn Fn() -> usize); 2] =
            if null { [("roxmltree(null)", &theirs), ("roxmltree(null)", &theirs)] } else { [("rusty_xml tree", &tree), ("dom::Document", &ours)] };
        println!("METHOD\t{} bytes, ABBA pairs {pairs}, {reps} parses per sample, Instant, arm A = roxmltree 0.20 Document::parse", text.len());
        for (label, arm) in arms {
            time(&theirs);
            time(arm);
            let (mut a, mut b, mut wins) = (Vec::new(), Vec::new(), 0usize);
            for p in 0..pairs {
                let (x, y) = if p % 2 == 0 {
                    let x = time(&theirs);
                    (x, time(arm))
                } else {
                    let y = time(arm);
                    (time(&theirs), y)
                };
                wins += usize::from(y < x);
                a.push(x);
                b.push(y);
            }
            a.sort_by(|x, y| x.partial_cmp(y).unwrap());
            b.sort_by(|x, y| x.partial_cmp(y).unwrap());
            let (ma, mb) = (a[a.len() / 2], b[b.len() / 2]);
            let z = (wins as f64 - pairs as f64 / 2.0) / (0.5 * (pairs as f64).sqrt());
            println!(
                "XMLBENCH\t{label}\troxmltree med {:.3} ms min {:.3}\t{label} med {:.3} ms min {:.3}\tratio {:.3}\tfaster {wins}/{pairs} z {z:+.2}\t{:.1} vs {:.1} MB/s",
                ma * 1e3,
                a[0] * 1e3,
                mb * 1e3,
                b[0] * 1e3,
                mb / ma,
                text.len() as f64 / ma / 1e6,
                text.len() as f64 / mb / 1e6
            );
        }
    }

    #[test]
    fn the_tree_matches_roxmltree_on_the_bundled_library_and_awkward_packages() {
        let library = include_str!("../../../../assets/sbs/functions.sbs").trim_start_matches('\u{feff}');
        let (a, b) = (ours(library), theirs(library));
        assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(x, y);
        }
        // More packages, when a folder of them is given (the -2 corpus: saved packages, .mcmat sources).
        if let Ok(dir) = std::env::var("MATERIALCRAFT_XML_PARITY") {
            let mut paths: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
            paths.sort();
            for path in paths {
                let text = std::fs::read_to_string(&path).unwrap();
                let text = text.trim_start_matches('\u{feff}');
                let (a, b) = (ours(text), theirs(text));
                assert_eq!(a, b, "{}", path.display());
                println!("same\t{}\t{} elements", path.display(), a.len());
            }
        }
        for text in [
            "<package><a v=\"&lt;&amp;&gt;&quot;&apos;&#38;&#x41;\" w='tab\there\nnewline'/></package>",
            "<package>\r\n<c><![CDATA[ <raw> & ]]>tail &amp; more</c><!-- comment <x/> --><?pi data?></package>",
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<package xmlns:x=\"urn:x\"><x:e x:k=\"1\" k=\"2\"/><e2   k = \"3\" /></package>",
            "<package><paramsArray><paramsArrayCell><parameter><name v=\"a/b>\"/></parameter></paramsArrayCell></paramsArray></package>",
        ] {
            assert_eq!(ours(text), theirs(text), "{text}");
        }
    }
}
