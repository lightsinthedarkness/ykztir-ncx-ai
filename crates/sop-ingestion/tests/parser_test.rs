use sop_core::{BlockType, SopIngestionErrorCode};
use sop_ingestion::parser::{parse_document, ResourceLimits};
use sop_test_support::{
    make_binary_blob, make_synthetic_docx, make_synthetic_pdf, make_synthetic_pptx,
    make_synthetic_xlsx, make_utf16le_bytes, make_valid_png_bytes, make_zip_bomb_docx,
};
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

#[test]
fn parses_pptx_using_sldidlst_order_and_resolves_relative_media() {
    let dir = tempdir().expect("tempdir");
    let png_first = make_valid_png_bytes(11, 22, 33);
    let png_second = make_valid_png_bytes(44, 55, 66);

    // Note: slide10.xml is listed FIRST in <p:sldIdLst>, slide2.xml SECOND (proving non-lexical ordering!)
    let presentation_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:sldIdLst>
    <p:sldId id="256" r:id="rIdSlideA"/>
    <p:sldId id="257" r:id="rIdSlideB"/>
  </p:sldIdLst>
</p:presentation>"#;

    let pres_rels_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdSlideA" Target="slides/slide10.xml"/>
  <Relationship Id="rIdSlideB" Target="slides/slide2.xml"/>
</Relationships>"#;

    let slide10_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
       xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:cSld><p:spTree>
    <p:sp><p:txBody><a:p><a:r><a:t>Step Pertama: Cek OHS</a:t></a:r></a:p></p:txBody></p:sp>
    <p:pic><p:blipFill><a:blip r:embed="rIdImg1"/></p:blipFill></p:pic>
  </p:spTree></p:cSld>
</p:sld>"#;

    let slide10_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdImg1" Target="../media/imageA.png"/>
</Relationships>"#;

    let slide2_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
       xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:cSld><p:spTree>
    <p:sp><p:txBody><a:p><a:r><a:t>Step Kedua: Restart Service</a:t></a:r></a:p></p:txBody></p:sp>
    <p:pic><p:blipFill><a:blip r:embed="rIdImg2"/></p:blipFill></p:pic>
  </p:spTree></p:cSld>
</p:sld>"#;

    let slide2_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdImg2" Target="../media/imageB.png"/>
</Relationships>"#;

    let pptx = make_synthetic_pptx(
        presentation_xml,
        pres_rels_xml,
        &[
            ("ppt/slides/slide10.xml", slide10_xml),
            ("ppt/slides/_rels/slide10.xml.rels", slide10_rels),
            ("ppt/slides/slide2.xml", slide2_xml),
            ("ppt/slides/_rels/slide2.xml.rels", slide2_rels),
            ("ppt/media/imageA.png", &png_first),
            ("ppt/media/imageB.png", &png_second),
        ],
    );

    let path = dir.path().join("runbook.pptx");
    fs::write(&path, pptx).expect("write pptx");

    let doc = parse_document(&path, &ResourceLimits::default()).expect("parse pptx");
    let texts: Vec<&str> = doc.blocks.iter().map(|b| b.text.as_str()).collect();
    let idx_first = texts
        .iter()
        .position(|t| t.contains("Step Pertama"))
        .expect("slide10 text");
    let idx_second = texts
        .iter()
        .position(|t| t.contains("Step Kedua"))
        .expect("slide2 text");
    assert!(
        idx_first < idx_second,
        "slide10 must appear before slide2 per <p:sldIdLst> order"
    );
    assert_eq!(doc.images.len(), 2);
    assert_eq!(doc.images[0].data, png_first);
    assert_eq!(doc.images[1].data, png_second);
}

#[test]
fn parses_xlsx_sheets_media_and_enforces_cell_limit() {
    let dir = tempdir().expect("tempdir");
    let png = make_valid_png_bytes(77, 88, 99);
    let xlsx = make_synthetic_xlsx(
        &[
            vec!["Segment", "Component", "Action"],
            vec!["EBIS", "EAIObjMgr_enu", "Check log"],
            vec!["WIBS", "WfProcMgr", "Verify queue"],
        ],
        &[("xl/media/chart1.png", &png)],
    );
    let path = dir.path().join("matrix.xlsx");
    fs::write(&path, xlsx).expect("write xlsx");

    let doc = parse_document(&path, &ResourceLimits::default()).expect("parse xlsx");
    assert!(doc.blocks.iter().any(|b| b.block_type == BlockType::Table
        && b.text.contains("| EBIS | EAIObjMgr_enu | Check log |")));
    assert_eq!(doc.images.len(), 1);
    assert_eq!(doc.images[0].data, png);

    let tight = ResourceLimits {
        max_xlsx_cells: 4,
        ..Default::default()
    };
    let err = parse_document(&path, &tight).expect_err("must enforce max_xlsx_cells");
    assert_eq!(err.code, SopIngestionErrorCode::ResourceLimitExceeded);
}

#[test]
fn parses_born_digital_pdf_and_reencodes_raw_flatedecode_xobject_to_png() {
    let dir = tempdir().expect("tempdir");
    let pdf = make_synthetic_pdf(
        &["SOP Siebel 16 OHS Restart", "/opt/Siebel16/opmnctl status"],
        true,
    );
    let path = dir.path().join("ohs_restart.pdf");
    fs::write(&path, pdf).expect("write pdf");

    let doc = parse_document(&path, &ResourceLimits::default()).expect("parse pdf");
    let full_text: String = doc
        .blocks
        .iter()
        .map(|b| b.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(full_text.contains("SOP Siebel 16 OHS Restart"));
    assert!(full_text.contains("/opt/Siebel16/opmnctl status"));

    assert_eq!(doc.images.len(), 1);
    assert_eq!(doc.images[0].mime_type, "image/png");
    assert!(
        doc.images[0].data.starts_with(&[0x89, b'P', b'N', b'G']),
        "raw RGB XObject must be re-encoded to valid PNG"
    );
}

#[test]
fn parses_scanned_zero_text_pdf_as_image_backed_and_rejects_corrupt_pdf() {
    let dir = tempdir().expect("tempdir");
    let scanned = make_synthetic_pdf(&[], true);
    let scan_path = dir.path().join("scanned_sop.pdf");
    fs::write(&scan_path, scanned).expect("write scanned pdf");

    let doc = parse_document(&scan_path, &ResourceLimits::default())
        .expect("0-text scanned PDF must succeed as image-backed document");
    assert!(doc.blocks.is_empty());
    assert_eq!(doc.images.len(), 1);
    assert!(doc.images[0].data.starts_with(&[0x89, b'P', b'N', b'G']));

    let corrupt_path = dir.path().join("broken.pdf");
    fs::write(&corrupt_path, b"not a valid pdf file").expect("write corrupt pdf");
    let err = parse_document(&corrupt_path, &ResourceLimits::default()).expect_err("corrupt pdf");
    assert_eq!(err.code, SopIngestionErrorCode::CorruptFile);
}

#[test]
fn parses_markdown_yaml_sql_xml_and_scripts_with_utf16_cp1252_and_binary_rejection() {
    let dir = tempdir().expect("tempdir");

    // 1. Markdown with headings, fenced CLI, table
    let md_path = dir.path().join("oracle12c-catalog.md");
    fs::write(
        &md_path,
        "# Oracle 12c Tables\n\n## S_ORDER\n\nPrimary order header table.\n\n```sql\nSELECT ROW_ID, ORDER_NUM FROM SIEBEL.S_ORDER;\n```\n\n| Col | Desc |\n| --- | --- |\n| ROW_ID | PK |\n",
    )
    .expect("write md");
    let md_doc = parse_document(&md_path, &ResourceLimits::default()).expect("parse md");
    assert!(md_doc
        .blocks
        .iter()
        .any(|b| b.block_type == BlockType::Heading && b.text == "S_ORDER"));
    assert!(md_doc
        .blocks
        .iter()
        .any(|b| b.block_type == BlockType::CodeCli && b.text.contains("SELECT ROW_ID")));
    assert!(md_doc
        .blocks
        .iter()
        .any(|b| b.block_type == BlockType::Table && b.text.contains("| ROW_ID | PK |")));

    // 2. YAML / YML domain pack
    let yml_path = dir.path().join("siebel-components.yml");
    fs::write(
        &yml_path,
        "components:\n  - name: EAIObjMgr_enu\n    role: EAI integration\n",
    )
    .expect("write yml");
    let yml_doc = parse_document(&yml_path, &ResourceLimits::default()).expect("parse yml");
    assert!(yml_doc
        .blocks
        .iter()
        .any(|b| b.block_type == BlockType::CodeCli && b.text.contains("EAIObjMgr_enu")));

    // 3. UTF-16LE BOM shell script
    let utf16_path = dir.path().join("restart.sh");
    fs::write(
        &utf16_path,
        make_utf16le_bytes("#!/bin/bash\n/opt/Siebel16/opmnctl restartproc ias-component=ohs1\n"),
    )
    .expect("write utf16");
    let u16_doc = parse_document(&utf16_path, &ResourceLimits::default()).expect("parse utf16 sh");
    assert!(u16_doc
        .blocks
        .iter()
        .any(|b| b.block_type == BlockType::CodeCli && b.text.contains("opmnctl restartproc")));

    // 4. Windows-1252 encoded SQL with curly quote (0x93 / 0x94)
    let cp1252_path = dir.path().join("check.sql");
    let mut cp_bytes = b"-- Check \x93order\x94 status\nSELECT * FROM S_ORDER;\n".to_vec();
    cp_bytes.push(b'\n');
    fs::write(&cp1252_path, cp_bytes).expect("write cp1252");
    let cp_doc = parse_document(&cp1252_path, &ResourceLimits::default()).expect("parse cp1252");
    assert!(cp_doc
        .blocks
        .iter()
        .any(|b| b.text.contains("SELECT * FROM S_ORDER;")));

    // 5. XML config
    let xml_path = dir.path().join("server.xml");
    fs::write(&xml_path, "<Server><Connector port=\"8443\"/></Server>").expect("write xml");
    let xml_doc = parse_document(&xml_path, &ResourceLimits::default()).expect("parse xml");
    assert!(xml_doc.blocks.iter().any(
        |b| b.block_type == BlockType::CodeCli && b.text.contains("<Connector port=\"8443\"/>")
    ));

    // 6. Binary file masquerading as .sh MUST be rejected as CorruptFile
    let bin_path = dir.path().join("fake.sh");
    fs::write(&bin_path, make_binary_blob()).expect("write binary");
    let err = parse_document(&bin_path, &ResourceLimits::default()).expect_err("binary as .sh");
    assert_eq!(err.code, SopIngestionErrorCode::CorruptFile);
}

#[test]
fn parses_docx_nested_textbox_without_clobbering_outer_paragraph_and_skips_emf() {
    let dir = tempdir().expect("tempdir");
    let png_box = make_valid_png_bytes(12, 34, 56);
    let png_after = make_valid_png_bytes(78, 90, 12);

    let rels_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdBox" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/box.png"/>
  <Relationship Id="rIdAfter" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/after.png"/>
  <Relationship Id="rIdEmf" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/legacy.emf"/>
</Relationships>"#;

    let doc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
            xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
            xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">
  <w:body>
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Step 1</w:t></w:r></w:p>
    <w:p>
      <w:r><w:t>Outer before textbox. </w:t></w:r>
      <w:r><w:drawing><wps:txbx><w:txbxContent>
        <w:p><w:r><w:t>Inside textbox</w:t></w:r><w:r><w:drawing><a:blip r:embed="rIdBox"/></w:drawing></w:r></w:p>
      </w:txbxContent></wps:txbx></w:drawing></w:r>
      <w:r><w:t>Outer after textbox.</w:t></w:r>
      <w:r><w:drawing><a:blip r:embed="rIdAfter"/></w:drawing></w:r>
      <w:r><w:drawing><a:blip r:embed="rIdEmf"/></w:drawing></w:r>
    </w:p>
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Step 2</w:t></w:r></w:p>
    <w:p><w:r><w:t>Second section body</w:t></w:r></w:p>
  </w:body>
</w:document>"#;

    let bytes = make_synthetic_docx(
        doc_xml,
        None,
        Some(rels_xml),
        &[
            ("word/media/box.png", &png_box),
            ("word/media/after.png", &png_after),
            ("word/media/legacy.emf", b"not-a-png-emf"),
        ],
    );
    let path = dir.path().join("textbox.docx");
    fs::write(&path, bytes).expect("write docx");

    let doc = parse_document(&path, &ResourceLimits::default()).expect("parse textbox docx");
    let full: String = doc
        .blocks
        .iter()
        .map(|b| b.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        full.contains("Outer before textbox."),
        "outer prefix clobbered:\n{full}"
    );
    assert!(
        full.contains("Inside textbox"),
        "inner textbox lost:\n{full}"
    );
    assert!(
        full.contains("Outer after textbox."),
        "outer suffix dropped:\n{full}"
    );
    assert_eq!(doc.images.len(), 2, "must keep 2 PNGs and skip .emf");

    // Both images belong to Step 1 and their block_index MUST be < Step 2's heading block_index
    let step2_idx = doc
        .blocks
        .iter()
        .find(|b| b.text == "Step 2")
        .expect("Step 2 heading")
        .block_index;
    for img in &doc.images {
        assert!(
            img.block_index < step2_idx,
            "Step 1 image block_index {} leaked into Step 2 (index {step2_idx})",
            img.block_index
        );
    }
}

#[test]
fn enforces_remaining_resource_limits_file_entries_and_images() {
    let dir = tempdir().expect("tempdir");
    let png = make_valid_png_bytes(1, 2, 3);
    let rels_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/i1.png"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/i2.png"/>
</Relationships>"#;
    let doc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
            xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <w:body>
    <w:p><w:r><w:t>Hello</w:t><w:drawing><a:blip r:embed="rId1"/></w:drawing><w:drawing><a:blip r:embed="rId2"/></w:drawing></w:r></w:p>
  </w:body>
</w:document>"#;
    let bytes = make_synthetic_docx(
        doc_xml,
        None,
        Some(rels_xml),
        &[("word/media/i1.png", &png), ("word/media/i2.png", &png)],
    );
    let path = dir.path().join("limits.docx");
    fs::write(&path, &bytes).expect("write");

    let cases = [
        ResourceLimits {
            max_file_bytes: 10,
            ..Default::default()
        },
        ResourceLimits {
            max_zip_entries: 1,
            ..Default::default()
        },
        ResourceLimits {
            max_total_uncompressed_bytes: 100,
            ..Default::default()
        },
        ResourceLimits {
            max_images_per_doc: 1,
            ..Default::default()
        },
        ResourceLimits {
            max_image_bytes: 10,
            ..Default::default()
        },
        ResourceLimits {
            max_total_image_bytes: png.len(),
            ..Default::default()
        },
    ];
    for lim in cases {
        let err = parse_document(&path, &lim).expect_err("must enforce resource limit");
        assert_eq!(err.code, SopIngestionErrorCode::ResourceLimitExceeded);
    }
}
