use attn_markdown::attndoc::{export_markdown, import_markdown, marshal_canonical, parse_strict};
use serde::Deserialize;

const VECTORS: &str = include_str!("../../../internal/attndoc/testdata/markdown-vectors.json");

#[derive(Deserialize)]
struct Vectors {
    imports: Vec<Imported>,
    exports: Vec<Exported>,
}

#[derive(Deserialize)]
struct Imported {
    markdown: String,
    doc: String,
    exported: String,
}

#[derive(Deserialize)]
struct Exported {
    doc: String,
    exported: String,
}

fn vectors() -> Vectors {
    serde_json::from_str(VECTORS).expect("Go's vectors parse")
}

#[test]
fn import_reads_every_made_up_document_as_go_does() {
    for vector in vectors().imports {
        let doc = import_markdown(&vector.markdown);
        assert_eq!(marshal_canonical(&doc), vector.doc, "{:?}", vector.markdown);
        assert_eq!(
            export_markdown(&doc),
            vector.exported,
            "{:?}",
            vector.markdown
        );
    }
}

#[test]
fn export_writes_every_made_up_document_as_go_does() {
    for vector in vectors().exports {
        let doc = parse_strict(&vector.doc).expect("Go's document parses");
        assert_eq!(export_markdown(&doc), vector.exported, "{}", vector.doc);
    }
}
