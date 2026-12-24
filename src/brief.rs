use std::process::Stdio;

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::upload::{DocumentTitle, UploadFile, UploadFileName, UploadKind};

const TYPST_PROGRAM: &str = "typst";
const PAGE_SETUP: &str = r#"#let notes-width = 118pt
#set page(
  width: 447.3pt,
  height: 596.4pt,
  margin: (left: 24pt, right: notes-width + 10pt, top: 28pt, bottom: 30pt),
  background: place(top + right, dx: -notes-width, dy: 20pt,
    line(angle: 90deg, length: 556pt, stroke: 0.4pt + luma(190))),
  footer: context align(right, text(size: 7pt, fill: luma(130),
    counter(page).display("1 / 1", both: true))),
)
#set text(size: 10pt, hyphenate: false)
#set par(leading: 0.6em, spacing: 1.1em)
#set list(spacing: 0.9em, indent: 4pt)
#set enum(spacing: 0.9em, indent: 4pt)
#show heading: set block(above: 1.4em, below: 0.8em)
#show heading.where(level: 1): set text(size: 15pt)
#show heading.where(level: 2): set text(size: 12pt)
#show raw: set text(size: 8.5pt)
#let unchecked = box(baseline: 1pt, stroke: 0.6pt, width: 8pt, height: 8pt)
#let checked = box(baseline: 1pt, stroke: 0.6pt, fill: luma(120), width: 8pt, height: 8pt)
"#;

#[derive(Debug, thiserror::Error)]
pub enum BriefProblem {
    #[error("starting typst failed: {0}")]
    Start(std::io::Error),
    #[error("typst could not lay out the brief: {0}")]
    Layout(String),
}

enum Frame {
    Content(String),
    List {
        start: Option<u64>,
        items: Vec<String>,
    },
    Table {
        columns: usize,
        cells: Vec<String>,
    },
}

struct Converter {
    stack: Vec<(Tag<'static>, Frame)>,
    root: String,
}

impl Converter {
    fn new() -> Self {
        Self {
            stack: Vec::new(),
            root: String::new(),
        }
    }

    fn output(&mut self) -> &mut String {
        for (_, frame) in self.stack.iter_mut().rev() {
            if let Frame::Content(content) = frame {
                return content;
            }
        }
        &mut self.root
    }

    fn push_markup(&mut self, markup: &str) {
        self.output().push_str(markup);
    }

    fn start(&mut self, tag: Tag<'static>) {
        let frame = match &tag {
            Tag::List(start) => Frame::List {
                start: *start,
                items: Vec::new(),
            },
            Tag::Table(alignments) => Frame::Table {
                columns: alignments.len().max(1),
                cells: Vec::new(),
            },
            _ => Frame::Content(String::new()),
        };
        self.stack.push((tag, frame));
    }

    fn end(&mut self) {
        let Some((tag, frame)) = self.stack.pop() else {
            return;
        };
        match frame {
            Frame::Content(content) => self.close_content(tag, content),
            Frame::List { start, items } => {
                let items = items.join(", ");
                let markup = match start {
                    Some(first) => format!("#enum(start: {first}, {items})\n"),
                    None => format!("#list({items})\n"),
                };
                self.push_markup(&markup);
            }
            Frame::Table { columns, cells } => {
                let markup = format!(
                    "#table(columns: {columns}, stroke: 0.4pt + luma(160), inset: 4pt, {})\n",
                    cells.join(", ")
                );
                self.push_markup(&markup);
            }
        }
    }

    fn close_content(&mut self, tag: Tag<'static>, content: String) {
        let markup = match tag {
            Tag::Paragraph => format!("{content}\n\n"),
            Tag::Heading { level, .. } => {
                format!("#heading(level: {})[{content}]\n", heading_depth(level))
            }
            Tag::BlockQuote(_) => format!("#quote(block: true)[{content}]\n"),
            Tag::Emphasis => format!("#emph[{content}]"),
            Tag::Strong => format!("#strong[{content}]"),
            Tag::Strikethrough => format!("#strike[{content}]"),
            Tag::Link { dest_url, .. } => {
                format!("#link({})[{content}]", string_literal(&dest_url))
            }
            Tag::CodeBlock(_) => format!(
                "#raw(block: true, {})\n",
                string_literal(content.trim_end_matches('\n'))
            ),
            Tag::Item => {
                self.add_to_parent_list(format!("[{content}]"));
                return;
            }
            Tag::TableCell => {
                self.add_to_parent_table(format!("[{content}]"));
                return;
            }
            _ => content,
        };
        self.push_markup(&markup);
    }

    fn add_to_parent_list(&mut self, item: String) {
        if let Some((_, Frame::List { items, .. })) = self.stack.last_mut() {
            items.push(item);
        }
    }

    fn add_to_parent_table(&mut self, cell: String) {
        let table = self
            .stack
            .iter_mut()
            .rev()
            .find_map(|(_, frame)| match frame {
                Frame::Table { cells, .. } => Some(cells),
                _ => None,
            });
        if let Some(cells) = table {
            cells.push(cell);
        }
    }

    fn in_code_block(&self) -> bool {
        matches!(self.stack.last(), Some((Tag::CodeBlock(_), _)))
    }

    fn event(&mut self, event: Event<'_>) {
        match event {
            Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => {}
            Event::Start(Tag::CodeBlock(_)) => {
                self.start(Tag::CodeBlock(CodeBlockKind::Indented));
            }
            Event::Start(tag) => self.start(tag.into_static()),
            Event::End(_) => self.end(),
            Event::Text(text) if self.in_code_block() => self.push_markup(&text),
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                let literal = format!("#{}", string_literal(&text));
                self.push_markup(&literal);
            }
            Event::Code(code) => {
                let literal = format!("#raw({})", string_literal(&code));
                self.push_markup(&literal);
            }
            Event::SoftBreak => self.push_markup(" "),
            Event::HardBreak => self.push_markup("#linebreak()"),
            Event::Rule => self.push_markup("#line(length: 100%, stroke: 0.4pt + luma(160))\n"),
            Event::TaskListMarker(done) => {
                self.push_markup(if done {
                    "#checked#h(4pt)"
                } else {
                    "#unchecked#h(4pt)"
                });
            }
            _ => {}
        }
    }
}

fn heading_depth(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn string_literal(text: &str) -> String {
    let mut literal = String::with_capacity(text.len().saturating_add(2));
    literal.push('"');
    for character in text.chars() {
        match character {
            '\\' => literal.push_str("\\\\"),
            '"' => literal.push_str("\\\""),
            '\n' => literal.push_str("\\n"),
            '\r' => literal.push_str("\\r"),
            '\t' => literal.push_str("\\t"),
            other => literal.push(other),
        }
    }
    literal.push('"');
    literal
}

pub fn typst_source(title: &DocumentTitle, markdown: &str) -> String {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut converter = Converter::new();
    for event in Parser::new_ext(markdown, options) {
        converter.event(event);
    }
    while !converter.stack.is_empty() {
        converter.end();
    }
    format!(
        "{PAGE_SETUP}#block(below: 1.4em, text(size: 17pt, weight: \"bold\", {}))\n\n{}",
        string_literal(title.as_str()),
        converter.root
    )
}

pub async fn markdown_to_pdf(
    title: DocumentTitle,
    markdown: &str,
) -> Result<UploadFile, BriefProblem> {
    let source = typst_source(&title, markdown);
    let mut child = Command::new(TYPST_PROGRAM)
        .args(["compile", "--ignore-system-fonts", "-", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(BriefProblem::Start)?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(source.as_bytes())
            .await
            .map_err(BriefProblem::Start)?;
    }
    let output = child
        .wait_with_output()
        .await
        .map_err(BriefProblem::Start)?;
    if !output.status.success() {
        return Err(BriefProblem::Layout(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ));
    }
    Ok(UploadFile {
        name: UploadFileName::new(title, UploadKind::Pdf),
        bytes: output.stdout,
    })
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::{markdown_to_pdf, string_literal, typst_source};
    use crate::upload::DocumentTitle;

    fn title() -> DocumentTitle {
        DocumentTitle::try_from("Daily Brief".to_owned()).unwrap()
    }

    proptest! {
        #[test]
        fn a_string_literal_never_ends_early(text in any::<String>()) {
            let literal = string_literal(&text);
            let inner = literal.strip_prefix('"').unwrap().strip_suffix('"').unwrap();
            let mut escaped = false;
            for character in inner.chars() {
                prop_assert!(escaped || character != '"');
                escaped = !escaped && character == '\\';
            }
            prop_assert!(!escaped);
        }
    }

    #[test]
    fn markdown_text_reaches_typst_only_as_string_literals() {
        let source = typst_source(
            &title(),
            "Hello #import \"x\" **bold** [link](https://example.com)",
        );

        assert!(source.contains(r##"#"Hello #import \"x\" ""##), "{source}");
        assert!(source.contains(r##"#strong[#"bold"]"##), "{source}");
        assert!(
            source.contains(r##"#link("https://example.com")[#"link"]"##),
            "{source}"
        );
    }

    #[test]
    fn lists_tasks_and_tables_become_typst_functions() {
        let source = typst_source(
            &title(),
            "- [ ] Call Dana\n- [x] Send quote\n\n1. First\n2. Second\n\n| A | B |\n|---|---|\n| 1 | 2 |",
        );

        assert!(
            source.contains(
                r##"#list([#unchecked#h(4pt)#"Call Dana"], [#checked#h(4pt)#"Send quote"])"##
            ),
            "{source}"
        );
        assert!(
            source.contains(r##"#enum(start: 1, [#"First"], [#"Second"])"##),
            "{source}"
        );
        assert!(source.contains(r##"#table(columns: 2"##), "{source}");
        assert!(
            source.contains(r##"[#"A"], [#"B"], [#"1"], [#"2"]"##),
            "{source}"
        );
    }

    #[test]
    fn code_blocks_keep_their_text_verbatim() {
        let source = typst_source(&title(), "```\nlet a = \"b\";\n```");

        assert!(
            source.contains(r##"#raw(block: true, "let a = \"b\";")"##),
            "{source}"
        );
    }

    #[tokio::test]
    async fn typst_lays_out_a_brief_as_a_pdf() {
        let markdown = "# Today\n\n- [ ] Call Dana about the *quote*\n- [x] Book the van\n\n## Kemset\n\n| Item | Owner |\n|---|---|\n| Stock check | Aydin |\n\n> Quote: \"#set\" [x] $5\n\n```\ncode \\ here\n```";
        let pdf = markdown_to_pdf(title(), markdown).await.unwrap();

        assert!(pdf.bytes.starts_with(b"%PDF-"));
        assert_eq!(pdf.name.to_string(), "Daily Brief.pdf");
    }
}
