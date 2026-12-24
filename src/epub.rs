use std::io::{Cursor, Write};

use chrono::{SecondsFormat, Utc};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};
use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

use crate::upload::{DocumentTitle, UploadFile, UploadFileName, UploadKind};

const MIMETYPE: &str = "application/epub+zip";
const CONTAINER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#;
const STYLESHEET: &str = "body { font-family: serif; line-height: 1.4; }
h1, h2, h3 { font-family: sans-serif; }
pre, code { font-family: monospace; white-space: pre-wrap; }
table { border-collapse: collapse; }
td, th { border: 1px solid #888; padding: 0.2em 0.4em; }
";

pub fn markdown_to_epub(
    title: DocumentTitle,
    markdown: &str,
) -> Result<UploadFile, zip::result::ZipError> {
    let escaped_title = escape(title.as_str());
    let identifier = uuid::Uuid::new_v4().hyphenated().to_string();
    let modified = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
    let body = markdown_to_xhtml(markdown);

    let package = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="book-id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="book-id">urn:uuid:{identifier}</dc:identifier>
    <dc:title>{escaped_title}</dc:title>
    <dc:language>en</dc:language>
    <meta property="dcterms:modified">{modified}</meta>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="text" href="text.xhtml" media-type="application/xhtml+xml"/>
    <item id="style" href="style.css" media-type="text/css"/>
  </manifest>
  <spine>
    <itemref idref="text"/>
  </spine>
</package>
"#
    );
    let navigation = xhtml_page(
        &escaped_title,
        &format!(
            "<nav epub:type=\"toc\"><ol><li><a href=\"text.xhtml\">{escaped_title}</a></li></ol></nav>"
        ),
    );
    let text = xhtml_page(&escaped_title, &format!("<h1>{escaped_title}</h1>\n{body}"));

    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    writer.start_file("mimetype", stored)?;
    writer.write_all(MIMETYPE.as_bytes())?;
    for (name, contents) in [
        ("META-INF/container.xml", CONTAINER),
        ("OEBPS/content.opf", package.as_str()),
        ("OEBPS/nav.xhtml", navigation.as_str()),
        ("OEBPS/text.xhtml", text.as_str()),
        ("OEBPS/style.css", STYLESHEET),
    ] {
        writer.start_file(name, deflated)?;
        writer.write_all(contents.as_bytes())?;
    }
    let bytes = writer.finish()?.into_inner();
    Ok(UploadFile {
        name: UploadFileName::new(title, UploadKind::Epub),
        bytes,
    })
}

fn xhtml_page(escaped_title: &str, body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="en" lang="en">
<head>
  <title>{escaped_title}</title>
  <link rel="stylesheet" type="text/css" href="style.css"/>
</head>
<body>
{body}
</body>
</html>
"#
    )
}

fn markdown_to_xhtml(markdown: &str) -> String {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES;
    let events = Parser::new_ext(markdown, options).filter_map(|event| match event {
        Event::Html(raw) | Event::InlineHtml(raw) => Some(Event::Text(raw)),
        Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => None,
        other => Some(other),
    });
    let mut output = String::new();
    html::push_html(&mut output, events);
    output
}

fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            other => escaped.push(other),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read};

    use super::markdown_to_epub;
    use crate::upload::DocumentTitle;

    fn entry(bytes: &[u8], name: &str) -> String {
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut text = String::new();
        archive
            .by_name(name)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        text
    }

    #[test]
    fn the_epub_starts_with_an_uncompressed_mimetype_and_holds_the_markdown() {
        let title = DocumentTitle::try_from("Notes & <Plans>".to_owned()).unwrap();
        let epub =
            markdown_to_epub(title, "# Agenda\n\n- one\n- two\n\n<script>x</script>").unwrap();

        assert_eq!(epub.name.to_string(), "Notes & <Plans>.epub");
        assert_eq!(epub.bytes.get(30..38), Some(b"mimetype".as_slice()));
        let mut archive = zip::ZipArchive::new(Cursor::new(epub.bytes.as_slice())).unwrap();
        assert_eq!(
            archive.by_index(0).unwrap().compression(),
            zip::CompressionMethod::Stored
        );
        let text = entry(&epub.bytes, "OEBPS/text.xhtml");
        assert!(
            text.contains("<h1>Notes &amp; &lt;Plans&gt;</h1>"),
            "{text}"
        );
        assert!(text.contains("<li>one</li>"), "{text}");
        assert!(text.contains("&lt;script&gt;"), "{text}");
        assert!(entry(&epub.bytes, "OEBPS/content.opf").contains("dcterms:modified"));
    }
}
