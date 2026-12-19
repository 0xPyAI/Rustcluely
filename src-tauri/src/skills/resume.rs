//! Local, text-only import for the editable candidate profile.
use base64::{Engine, engine::general_purpose::STANDARD};
use pdf_extract::{Document, PlainTextOutput, output_doc_page};
use std::io::Write;
use undoc::{doc::DocParser, docx::DocxParser};

const MAX_BYTES: usize = 10 * 1024 * 1024;
const MAX_ENCODED_BYTES: usize = MAX_BYTES.div_ceil(3) * 4;
const TOO_LARGE: &str = "Choose a resume file up to 10 MB.";
const MAX_CHARS: usize = 50_000;
const MAX_PAGES: usize = 50;
const BAD_PDF: &str = "Could not read this PDF. Try an unlocked PDF or paste the text.";
const BAD_WORD: &str = "Could not read this Word file. Try saving an unlocked copy as DOCX.";
const NO_TEXT: &str = "No readable text found. For a scan, use a searchable PDF or paste the text.";
const TOO_LONG: &str =
    "This resume exceeds 50,000 characters. Import a shorter version or paste highlights.";

fn pdf_text(data: &[u8]) -> Result<String, &'static str> {
    let mut doc = Document::load_mem(data).map_err(|_| BAD_PDF)?;
    if doc.is_encrypted() {
        doc.decrypt("").map_err(|_| BAD_PDF)?;
    }
    let pages = doc.page_iter().take(MAX_PAGES + 1).count();
    if pages > MAX_PAGES {
        return Err("Choose a resume PDF with up to 50 pages.");
    }

    // A compressed PDF can expand to much more text than its file size suggests.
    // Bound output while decoding, with up to four UTF-8 bytes per character.
    let mut buffer = vec![0; MAX_CHARS * 4];
    let mut text = String::new();
    for page in 1..=pages as u32 {
        let mut remaining = buffer.as_mut_slice();
        let result = output_doc_page(
            &doc,
            &mut PlainTextOutput::new(&mut remaining as &mut dyn Write),
            page,
        );
        let unused = remaining.len();
        result.map_err(|_| if unused == 0 { TOO_LONG } else { BAD_PDF })?;
        let contents = std::str::from_utf8(&buffer[..buffer.len() - unused])
            .map_err(|_| BAD_PDF)?
            .trim();
        if !contents.is_empty() {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(contents);
            if text.len() > MAX_CHARS * 4 {
                return Err(TOO_LONG);
            }
        }
    }
    Ok(text)
}

pub fn extract_base64(format: &str, content: &str) -> Result<String, &'static str> {
    // Check before allocating, then enforce the exact byte limit after decoding padding.
    if content.len() > MAX_ENCODED_BYTES {
        return Err(TOO_LARGE);
    }
    let data = STANDARD
        .decode(content)
        .map_err(|_| "Could not read the complete resume. Choose the file again.")?;
    extract(format, data)
}

fn extract(format: &str, data: Vec<u8>) -> Result<String, &'static str> {
    if data.len() > MAX_BYTES {
        return Err(TOO_LARGE);
    }
    if data.is_empty() {
        return Err("This file is empty. Choose a different resume.");
    }

    let text = match format {
        "pdf" => pdf_text(&data)?,
        "doc" => DocParser::from_bytes(data)
            .and_then(|mut parser| parser.parse())
            .map_err(|_| BAD_WORD)?
            .plain_text(),
        "docx" => DocxParser::from_bytes(data)
            .and_then(|mut parser| parser.parse())
            .map_err(|_| BAD_WORD)?
            .plain_text(),
        "txt" | "md" | "markdown" if !data.contains(&0) => {
            String::from_utf8(data).map_err(|_| "Save the text file in UTF-8 or paste the text.")?
        }
        _ => return Err("Choose a PDF, DOCX, DOC, UTF-8 text or Markdown file."),
    };

    let text = text.trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        return Err(NO_TEXT);
    }
    if text.chars().nth(MAX_CHARS).is_some() {
        return Err(TOO_LONG);
    }
    Ok(text.replace("\r\n", "\n").replace(['\r', '\x0c'], "\n"))
}

#[cfg(test)]
mod tests;
