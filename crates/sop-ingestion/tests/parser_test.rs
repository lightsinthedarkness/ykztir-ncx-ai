use sop_core::{BlockType, SopIngestionErrorCode};
use sop_ingestion::parser::{parse_document, ResourceLimits};
use sop_test_support::{make_synthetic_docx, make_valid_png_bytes, make_zip_bomb_docx};
use std::fs;
use tempfile::tempdir;

#[test]
fn parses_docx_runs_styles_outline_tables_drawingml_vml_and_rejects_external_targets() {
    let dir = tempdir().expect("tempdir");
    let png1 = make_valid_png_bytes(255, 0, 0);
    let png2 = make_valid_png_bytes(0, 255, 0);

    let styles_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="CustomJudulBab">
    <w:name w:val="Custom Bab"/>
    <w:pPr><w:outlineLvl w:val="0"/></w:pPr>
  </w:style>
</w:styles>"#;

    let rels_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image2.png"/>
  <Relationship Id="rIdExt" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="http://evil.example/leak.png" TargetMode="External"/>
</Relationships>"#;

    let document_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
            xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
            xmlns:v="urn:schemas-microsoft-com:vml">
  <w:body>
    <w:p>
      <w:pPr><w:pStyle w:val="CustomJudulBab"/></w:pPr>
      <w:r><w:t>1. Konfigurasi </w:t></w:r><w:r><w:t>HTTPS OHS</w:t></w:r>
    </w:p>
    <w:p>
      <w:r><w:t>keytool --import</w:t><w:br/><w:tab/><w:t>&lt;Connector port="8443"/&gt;</w:t></w:r>
    </w:p>
    <w:p>
      <w:r><w:drawing><a:blip r:embed="rId1"/></w:drawing></w:r>
      <w:r><w:drawing><a:blip r:embed="rIdExt"/></w:drawing></w:r>
    </w:p>
    <w:tbl>
      <w:tr><w:tc><w:p><w:r><w:t>Env</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Port</w:t></w:r></w:p></w:tc></w:tr>
      <w:tr><w:tc><w:p><w:r><w:t>Prod</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>8443</w:t></w:r></w:p></w:tc></w:tr>
    </w:tbl>
    <w:p>
      <w:r><w:pict><v:shape><v:imagedata r:id="rId2"/></v:shape></w:pict></w:r>
    </w:p>
  </w:body>
</w:document>"#;

    let bytes = make_synthetic_docx(
        document_xml,
        Some(styles_xml),
        Some(rels_xml),
        &[
            ("word/media/image1.png", &png1),
            ("word/media/image2.png", &png2),
        ],
    );
    let file_path = dir.path().join("SOP_HTTPS.DOCX");
    fs::write(&file_path, bytes).expect("write docx");

    let doc = parse_document(&file_path, &ResourceLimits::default()).expect("parse DOCX");
    assert_eq!(doc.source_filename, "SOP_HTTPS.DOCX");
    assert!(doc
        .blocks
        .iter()
        .any(|b| b.block_type == BlockType::Heading && b.text == "1. Konfigurasi HTTPS OHS"));

    let cli_block = doc
        .blocks
        .iter()
        .find(|b| b.text.contains("keytool --import"))
        .expect("run concat block");
    assert!(
        cli_block.text.contains("\n\t<Connector port=\"8443\"/>"),
        "expected preserved br/tab & unescaped XML, got: {:?}",
        cli_block.text
    );

    let tbl = doc
        .blocks
        .iter()
        .find(|b| b.block_type == BlockType::Table)
        .expect("table block");
    assert!(tbl.text.contains("| Env | Port |"));
    assert!(tbl.text.contains("| Prod | 8443 |"));

    assert_eq!(
        doc.images.len(),
        2,
        "must extract DrawingML + VML images and skip TargetMode=External"
    );
    assert_eq!(doc.images[0].data, png1);
    assert_eq!(doc.images[1].data, png2);
    assert_eq!(doc.images[0].section_heading, "1. Konfigurasi HTTPS OHS");
    assert!(doc.images[1].block_index > doc.images[0].block_index);
}

#[test]
fn enforces_zip_bomb_and_error_codes() {
    let dir = tempdir().expect("tempdir");

    // 1. Missing file
    let err = parse_document(&dir.path().join("missing.docx"), &ResourceLimits::default())
        .expect_err("missing");
    assert_eq!(err.code, SopIngestionErrorCode::FileNotFound);

    // 2. Empty file
    let empty = dir.path().join("empty.docx");
    fs::write(&empty, b"").expect("write empty");
    let err = parse_document(&empty, &ResourceLimits::default()).expect_err("empty");
    assert_eq!(err.code, SopIngestionErrorCode::EmptyFile);

    // 3. Unsupported format
    let exe = dir.path().join("bad.exe");
    fs::write(&exe, b"MZ").expect("write exe");
    let err = parse_document(&exe, &ResourceLimits::default()).expect_err("exe");
    assert_eq!(err.code, SopIngestionErrorCode::UnsupportedFormat);

    // 4. Corrupt DOCX
    let corrupt = dir.path().join("corrupt.docx");
    fs::write(&corrupt, b"not a zip archive").expect("write corrupt");
    let err = parse_document(&corrupt, &ResourceLimits::default()).expect_err("corrupt");
    assert_eq!(err.code, SopIngestionErrorCode::CorruptFile);

    // 5. Decompression bomb exceeding max_uncompressed_entry_bytes
    let bomb = dir.path().join("bomb.docx");
    fs::write(&bomb, make_zip_bomb_docx(2 * 1024 * 1024)).expect("write bomb");
    let tight = ResourceLimits {
        max_uncompressed_entry_bytes: 512 * 1024,
        ..Default::default()
    };
    let err = parse_document(&bomb, &tight).expect_err("bomb must fail");
    assert_eq!(err.code, SopIngestionErrorCode::ResourceLimitExceeded);
}
