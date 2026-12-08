//! Saving and loading documents as JSON.
//!
//! Version 2: other formats (e.g. Visio `.vsdx`) plug in through the
//! [`Importer`] trait and produce a regular [`Document`].

use crate::model::{Document, FORMAT_VERSION};
use std::path::Path;

/// Serialize a document to pretty-printed JSON.
pub fn document_to_json(doc: &Document) -> Result<String, String> {
    serde_json::to_string_pretty(doc).map_err(|e| format!("Could not encode the diagram: {e}"))
}

/// Parse a document from JSON, checking the file-format version.
pub fn document_from_json(json: &str) -> Result<Document, String> {
    let mut doc: Document = serde_json::from_str(json).map_err(|e| format!("This file is not a valid diagram: {e}"))?;
    if doc.format_version > FORMAT_VERSION {
        return Err(format!(
            "This diagram was saved by a newer version (format {}); this version reads format {FORMAT_VERSION}.",
            doc.format_version
        ));
    }
    doc.format_version = FORMAT_VERSION;
    doc.repair_ids();
    Ok(doc)
}

pub fn save_document(doc: &Document, path: &Path) -> Result<(), String> {
    let json = document_to_json(doc)?;
    std::fs::write(path, json).map_err(|e| format!("Could not save {}: {e}", path.display()))
}

pub fn load_document(path: &Path) -> Result<Document, String> {
    let json = std::fs::read_to_string(path).map_err(|e| format!("Could not open {}: {e}", path.display()))?;
    document_from_json(&json)
}

/// A file format that can be turned into a document (version 2: `.vsdx`).
pub trait Importer {
    /// Human-readable format name, e.g. "Visio drawing".
    fn name(&self) -> &str;
    /// File extensions without the dot, e.g. `["vsdx"]`.
    fn extensions(&self) -> &[&str];
    fn import(&self, bytes: &[u8]) -> Result<Document, String>;
}

/// The native JSON format, exposed through the same interface.
pub struct JsonImporter;

impl Importer for JsonImporter {
    fn name(&self) -> &str {
        "Diagram (JSON)"
    }
    fn extensions(&self) -> &[&str] {
        &["json"]
    }
    fn import(&self, bytes: &[u8]) -> Result<Document, String> {
        let text = std::str::from_utf8(bytes).map_err(|_| "The file is not UTF-8 text".to_string())?;
        document_from_json(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::example::example_document;
    use crate::model::*;

    #[test]
    fn json_round_trip_keeps_everything() {
        let doc = example_document();
        let json = document_to_json(&doc).unwrap();
        let back = document_from_json(&json).unwrap();
        assert_eq!(doc, back);
    }

    /// Save, close, reopen: the JSON text must be byte-for-byte identical,
    /// covering rotated shapes, stencil symbols with custom connection
    /// points, every line style and arrowhead, and several pages.
    #[test]
    fn save_reopen_json_is_identical() {
        let lib = crate::stencil::StencilLibrary::load_dir(
            &std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stencils"),
        )
        .library;
        let mut doc = crate::example::example_document_with(&lib);
        doc.pages[0].shapes[2].rotation = 37.5;
        doc.pages[0].shapes[3].text = "Ünïcode \"quotes\" & <tags>\nsecond line".into();
        for (i, ls) in LineStyle::ALL.into_iter().enumerate() {
            let c = &mut doc.pages[0].connectors[i];
            c.style.line_style = ls;
            c.start_arrow = ArrowHead::ALL[i % 3];
        }
        let before = document_to_json(&doc).unwrap();

        let dir = std::env::temp_dir().join(format!("flowdraft-rt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("round-trip.json");
        save_document(&doc, &path).unwrap();
        let on_disk = std::fs::read_to_string(&path).unwrap();
        let reopened = load_document(&path).unwrap();
        let after = document_to_json(&reopened).unwrap();
        assert_eq!(on_disk, before, "file content differs from the document");
        assert_eq!(after, before, "JSON changed after save + reopen");
        assert_eq!(reopened, doc);
        // Saving the reopened document again gives the same bytes.
        let path2 = dir.join("round-trip-2.json");
        save_document(&reopened, &path2).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), std::fs::read(&path2).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_round_trip() {
        let dir = std::env::temp_dir().join(format!("flowdraft-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("diagram.json");
        let doc = example_document();
        save_document(&doc, &path).unwrap();
        assert_eq!(load_document(&path).unwrap(), doc);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn rejects_garbage_and_newer_versions() {
        assert!(document_from_json("{not json").is_err());
        let mut doc = Document::new();
        doc.format_version = FORMAT_VERSION + 1;
        let json = serde_json::to_string(&doc).unwrap();
        assert!(document_from_json(&json).unwrap_err().contains("newer"));
    }

    #[test]
    fn missing_optional_fields_get_defaults() {
        // A minimal hand-written file: no layers, rotation, text, layer or group.
        let json = r#"{
            "format_version": 1, "next_id": 1,
            "pages": [{ "name": "P", "connectors": [], "shapes": [{
                "id": 7, "kind": "Rectangle", "center": {"x": 1, "y": 2}, "size": {"x": 30, "y": 20},
                "style": {"fill": {"r":1,"g":2,"b":3,"a":255}, "stroke": {"r":0,"g":0,"b":0,"a":255},
                          "stroke_width": 1, "font_size": 12, "text_color": {"r":0,"g":0,"b":0,"a":255}}
            }]}]
        }"#;
        let doc = document_from_json(json).unwrap();
        let s = &doc.pages[0].shapes[0];
        assert_eq!(s.rotation, 0.0);
        assert_eq!(s.style.line_style, LineStyle::Solid);
        assert_eq!(doc.pages[0].layers.len(), 1);
        // The page gets its uid from the same id space, after the shape id 7.
        assert_ne!(doc.pages[0].uid, 0, "page uid repaired");
        assert_eq!(doc.next_id, 9, "ids repaired");
    }

    /// A version 1 file (no process data) opens, saves as version 2 and
    /// reopens equal; nothing but the version number changes.
    #[test]
    fn version_1_files_migrate() {
        let doc = example_document();
        assert!(!doc.has_process_data());
        let mut v1 = serde_json::to_value(&doc).unwrap();
        v1["format_version"] = serde_json::json!(1);
        // A version 1 file has none of the new fields at all.
        let text = serde_json::to_string_pretty(&v1).unwrap();
        for key in ["components", "unit_op", "port_info", "\"stream\""] {
            assert!(!text.contains(key), "{key} must not appear in a drawing without process data");
        }
        let loaded = document_from_json(&text).unwrap();
        assert_eq!(loaded.format_version, FORMAT_VERSION);
        assert_eq!(FORMAT_VERSION, 2);
        let mut expected = doc.clone();
        expected.format_version = FORMAT_VERSION;
        assert_eq!(loaded, expected, "only the version differs");
        let saved = document_to_json(&loaded).unwrap();
        assert!(saved.contains("\"format_version\": 2"));
        assert_eq!(document_from_json(&saved).unwrap(), loaded);
        // The old shape-level fields still mean what they did: a typed-port
        // free stencil shape keeps its point list.
        assert_eq!(loaded.pages[0].shapes.len(), doc.pages[0].shapes.len());
    }

    #[test]
    fn process_data_round_trips() {
        let doc = crate::example::process_example_document();
        assert!(doc.has_process_data());
        let json = document_to_json(&doc).unwrap();
        let back = document_from_json(&json).unwrap();
        assert_eq!(back, doc);
        assert_eq!(back.components.len(), 2);
        assert_eq!(back.pages[0].connectors[0].stream.as_ref().unwrap().specs.composition.len(), 2);
        assert_eq!(back.pages[0].shapes[3].port_info[1].id, "vapour");
        // The pre-existing example (no process data) is untouched by the new fields.
        let plain = document_to_json(&example_document()).unwrap();
        assert!(!plain.contains("port_info") && !plain.contains("unit_op"));
    }

    #[test]
    fn json_importer_trait() {
        let doc = example_document();
        let bytes = document_to_json(&doc).unwrap().into_bytes();
        assert_eq!(JsonImporter.import(&bytes).unwrap(), doc);
        assert_eq!(JsonImporter.extensions(), &["json"]);
    }
}
