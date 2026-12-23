use super::*;
use pdf_extract::{Object, Stream, dictionary};
use std::io::{Cursor, Write};

/// Synthetic fixtures keep personal data and machine-specific metadata out of the repository.
fn pdf(contents: &[&[u8]]) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages = doc.new_object_id();
    let font = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
    });
    let mut kids: Vec<Object> = Vec::new();
    for content in contents {
        let stream = doc.add_object(Stream::new(dictionary! {}, content.to_vec()));
        let page = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages, "Contents" => stream,
            "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
        });
        kids.push(page.into());
    }
    doc.objects.insert(
        pages,
        Object::Dictionary(dictionary! {
            "Type" => "Pages", "Kids" => kids, "Count" => contents.len() as i64,
        }),
    );
    let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
    doc.trailer.set("Root", root);
    let mut data = Vec::new();
    doc.save_to(&mut data).unwrap();
    data
}

#[test]
fn pdf_reads_text_and_rejects_pages_with_only_graphics() {
    let text = pdf(&[
        b"BT /F1 12 Tf 20 750 Td (Sample Candidate) Tj ET",
        b"BT /F1 12 Tf 20 750 Td (Systems Engineer) Tj ET",
    ]);
    assert_eq!(
        extract_base64("pdf", &STANDARD.encode(text)).unwrap(),
        "Sample Candidate\n\nSystems Engineer"
    );
    assert_eq!(extract("pdf", pdf(&[b"0 0 100 100 re f"])), Err(NO_TEXT));
}

#[test]
fn oversized_pdf_returns_an_error_without_partial_text() {
    let pages: [&[u8]; MAX_PAGES + 1] = [b"BT /F1 12 Tf (Page) Tj ET"; MAX_PAGES + 1];
    assert!(
        extract("pdf", pdf(&pages))
            .unwrap_err()
            .contains("50 pages")
    );
    let long = format!("BT /F1 12 Tf ({}) Tj ET", "a".repeat(MAX_CHARS * 4 + 1));
    assert_eq!(extract("pdf", pdf(&[long.as_bytes()])), Err(TOO_LONG));
}

#[test]
fn docx_reads_unicode_text_and_paragraphs_without_xml_markup() {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    archive
        .start_file(
            "word/document.xml",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
    archive
        .write_all(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
        <w:body><w:p><w:r><w:t>Résumé</w:t></w:r></w:p>
        <w:p><w:r><w:t>Rust &amp; Go</w:t></w:r></w:p></w:body>
    </w:document>"#
                .as_bytes(),
        )
        .unwrap();
    let data = archive.finish().unwrap().into_inner();
    assert_eq!(
        extract_base64("docx", &STANDARD.encode(data)).unwrap(),
        "Résumé\nRust & Go"
    );
}

#[test]
fn docx_zip_bomb_rejected_before_unpacking() {
    // 40 MB of repeated XML compresses to a tiny archive well under 10 MB.
    let xml = format!("<w:document>{}</w:document>", "a".repeat(40 * 1024 * 1024));
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    archive
        .start_file(
            "word/document.xml",
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated),
        )
        .unwrap();
    archive.write_all(xml.as_bytes()).unwrap();
    let data = archive.finish().unwrap().into_inner();
    assert!(data.len() < 1024 * 1024);
    let err = extract("docx", data).unwrap_err();
    assert!(
        err.contains("unpacked") || err.contains(BAD_WORD),
        "got: {err}"
    );
}

#[test]
fn doc_reads_legacy_word_text() {
    // A single uncompressed Word 95 text story in a compound file.
    let text = b"Sample Candidate\rSystems Engineer\r";
    let mut document = vec![0u8; 1024];
    document[0..4].copy_from_slice(&[0xdc, 0xa5, 0x68, 0]);
    document[0x18..0x1c].copy_from_slice(&768u32.to_le_bytes());
    document[0x1c..0x20].copy_from_slice(&(768 + text.len() as u32).to_le_bytes());
    document[0x34..0x38].copy_from_slice(&(text.len() as u32).to_le_bytes());
    document[768..768 + text.len()].copy_from_slice(text);
    let mut file = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
    file.create_stream("/WordDocument")
        .unwrap()
        .write_all(&document)
        .unwrap();
    assert_eq!(
        extract_base64("doc", &STANDARD.encode(file.into_inner().into_inner())).unwrap(),
        "Sample Candidate\nSystems Engineer"
    );
}

#[test]
fn text_import_preserves_newlines_and_markdown() {
    for format in ["txt", "md", "markdown"] {
        let text = "\u{feff}Résumé\r\n- Rust\r- Go\n";
        assert_eq!(
            extract(format, text.as_bytes().to_vec()).unwrap(),
            "Résumé\n- Rust\n- Go"
        );
    }
}

#[test]
fn json_transport_preserves_text_and_rejects_malformed_or_oversized_messages() {
    let text = "Résumé – 工程師";
    assert_eq!(
        extract_base64("txt", &STANDARD.encode(text)),
        Ok(text.into())
    );
    assert!(extract_base64("pdf", "incomplete!").is_err());
    assert!(extract_base64("docx", "").is_err());
    assert_eq!(
        extract_base64("pdf", &"A".repeat(MAX_ENCODED_BYTES + 1)),
        Err(TOO_LARGE)
    );
    // An extra byte may fit in the same encoded length by using less padding.
    let encoded = STANDARD.encode(vec![b'x'; MAX_BYTES + 1]);
    assert_eq!(encoded.len(), MAX_ENCODED_BYTES);
    assert_eq!(extract_base64("pdf", &encoded), Err(TOO_LARGE));
}

#[test]
fn rejects_invalid_or_oversize_files_instead_of_truncating() {
    for format in ["doc", "docx", "pdf", "exe"] {
        assert!(extract(format, b"not a document".to_vec()).is_err());
    }
    assert_eq!(extract("txt", b" \n".to_vec()), Err(NO_TEXT));
    assert!(extract("txt", Vec::new()).is_err());
    assert!(extract("txt", vec![0xff]).is_err());
    assert!(extract("md", vec![0; 20]).is_err());
    assert!(
        extract("pdf", vec![1; MAX_BYTES + 1])
            .unwrap_err()
            .contains("10 MB")
    );
    assert!(extract("txt", "é".repeat(MAX_CHARS).into_bytes()).is_ok());
    assert_eq!(extract("txt", vec![b'a'; MAX_CHARS + 1]), Err(TOO_LONG));
}
