use image::{ImageFormat, Rgba, RgbaImage};
use std::io::{Cursor, Write};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// Generate a minimal valid PNG byte buffer (2x2 RGBA pixels).
pub fn make_valid_png_bytes(r: u8, g: u8, b: u8) -> Vec<u8> {
    let mut img = RgbaImage::new(2, 2);
    for px in img.pixels_mut() {
        *px = Rgba([r, g, b, 255]);
    }
    let mut buf = Cursor::new(Vec::new());
    img.write_to(&mut buf, ImageFormat::Png)
        .expect("encode synthetic PNG");
    buf.into_inner()
}

/// Build a synthetic `.docx` ZIP archive from custom `word/document.xml`, optional `word/styles.xml`,
/// optional `word/_rels/document.xml.rels`, and optional media entries `(path_in_zip, bytes)`.
pub fn make_synthetic_docx(
    document_xml: &str,
    styles_xml: Option<&str>,
    rels_xml: Option<&str>,
    media: &[(&str, &[u8])],
) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        zip.start_file("[Content_Types].xml", opts)
            .expect("start content types");
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Default Extension="png" ContentType="image/png"/>
</Types>"#,
        )
        .expect("write content types");

        zip.start_file("word/document.xml", opts)
            .expect("start document.xml");
        zip.write_all(document_xml.as_bytes())
            .expect("write document.xml");

        if let Some(styles) = styles_xml {
            zip.start_file("word/styles.xml", opts)
                .expect("start styles.xml");
            zip.write_all(styles.as_bytes()).expect("write styles.xml");
        }

        if let Some(rels) = rels_xml {
            zip.start_file("word/_rels/document.xml.rels", opts)
                .expect("start rels");
            zip.write_all(rels.as_bytes()).expect("write rels");
        }

        for (path, bytes) in media {
            zip.start_file(*path, opts).expect("start media entry");
            zip.write_all(bytes).expect("write media bytes");
        }
        zip.finish().expect("finish docx zip");
    }
    cursor.into_inner()
}

/// Build a synthetic `.pptx` ZIP archive with explicit `<p:sldIdLst>` slide ordering,
/// slide XML payloads, rels, and media.
pub fn make_synthetic_pptx(
    presentation_xml: &str,
    pres_rels_xml: &str,
    entries: &[(&str, &[u8])],
) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        zip.start_file("ppt/presentation.xml", opts)
            .expect("start presentation.xml");
        zip.write_all(presentation_xml.as_bytes())
            .expect("write presentation.xml");

        zip.start_file("ppt/_rels/presentation.xml.rels", opts)
            .expect("start pres rels");
        zip.write_all(pres_rels_xml.as_bytes())
            .expect("write pres rels");

        for (path, bytes) in entries {
            zip.start_file(*path, opts).expect("start pptx entry");
            zip.write_all(bytes).expect("write pptx entry");
        }
        zip.finish().expect("finish pptx zip");
    }
    cursor.into_inner()
}

/// Build a synthetic `.xlsx` ZIP archive (single sheet `Sheet1` with string cells + optional media).
pub fn make_synthetic_xlsx(rows: &[Vec<&str>], media: &[(&str, &[u8])]) -> Vec<u8> {
    let mut shared_strings = Vec::new();
    let mut sheet_rows_xml = String::new();
    for (r_idx, row) in rows.iter().enumerate() {
        let row_num = r_idx + 1;
        sheet_rows_xml.push_str(&format!("<row r=\"{row_num}\">"));
        for (c_idx, val) in row.iter().enumerate() {
            let col_letter = (b'A' + (c_idx as u8)) as char;
            let s_idx = shared_strings.len();
            shared_strings.push(*val);
            sheet_rows_xml.push_str(&format!(
                "<c r=\"{col_letter}{row_num}\" t=\"s\"><v>{s_idx}</v></c>"
            ));
        }
        sheet_rows_xml.push_str("</row>");
    }

    let mut ss_xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?><sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">"#,
    );
    for s in &shared_strings {
        let esc = s
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        ss_xml.push_str(&format!("<si><t>{esc}</t></si>"));
    }
    ss_xml.push_str("</sst>");

    let sheet_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{sheet_rows_xml}</sheetData></worksheet>"#
    );

    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        let files: [(&str, &[u8]); 5] = [
            (
                "[Content_Types].xml",
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/>
</Types>"#,
            ),
            (
                "_rels/.rels",
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#,
            ),
            (
                "xl/workbook.xml",
                br#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="SOP_Matrix" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>
</Relationships>"#,
            ),
            ("xl/sharedStrings.xml", ss_xml.as_bytes()),
        ];

        for (name, bytes) in files {
            zip.start_file(name, opts).expect("start xlsx core file");
            zip.write_all(bytes).expect("write xlsx core file");
        }
        zip.start_file("xl/worksheets/sheet1.xml", opts)
            .expect("start sheet1");
        zip.write_all(sheet_xml.as_bytes()).expect("write sheet1");

        for (name, bytes) in media {
            zip.start_file(*name, opts).expect("start xlsx media");
            zip.write_all(bytes).expect("write xlsx media");
        }
        zip.finish().expect("finish xlsx zip");
    }
    cursor.into_inner()
}

/// Build a ZIP archive containing an inflated entry exceeding `uncompressed_size` bytes
/// (highly compressible zeros — tests decompression-bomb defenses cleanly).
pub fn make_zip_bomb_docx(uncompressed_size: usize) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file("word/document.xml", opts)
            .expect("start bomb entry");
        let chunk = vec![b'A'; 64 * 1024];
        let mut remaining = uncompressed_size;
        while remaining > 0 {
            let n = remaining.min(chunk.len());
            zip.write_all(&chunk[..n]).expect("write bomb bytes");
            remaining -= n;
        }
        zip.finish().expect("finish bomb zip");
    }
    cursor.into_inner()
}

/// Build a UTF-16LE BOM-encoded text file.
pub fn make_utf16le_bytes(text: &str) -> Vec<u8> {
    let mut out = vec![0xFF, 0xFE];
    for u in text.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

/// Build a binary blob containing NUL bytes masquerading as a script.
pub fn make_binary_blob() -> Vec<u8> {
    vec![0x7F, b'E', b'L', b'F', 0x00, 0x01, 0x02, 0x00, 0xFF]
}
