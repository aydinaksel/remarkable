use super::text::{Paragraph, ParagraphStyle};
use super::{Page, parse_page};

struct Expected {
    file: &'static str,
    strokes: usize,
    points: usize,
    highlights: usize,
    paragraphs: &'static [(ParagraphStyle, &'static str)],
}

const PLAIN: ParagraphStyle = ParagraphStyle::Plain;

const EXPECTED_BY_RMSCENE: &[Expected] = &[
    Expected {
        file: "Bold_Heading_Bullet_Normal.rm",
        strokes: 0,
        points: 0,
        highlights: 0,
        paragraphs: &[
            (ParagraphStyle::Bold, "A"),
            (ParagraphStyle::Heading, "new line"),
            (ParagraphStyle::Bullet, "B is a letter of the alphabet"),
            (PLAIN, "C"),
        ],
    },
    Expected {
        file: "Color_and_tool_v3.14.4.rm",
        strokes: 25,
        points: 1370,
        highlights: 6,
        paragraphs: &[],
    },
    Expected {
        file: "Lines_v2.rm",
        strokes: 10,
        points: 469,
        highlights: 0,
        paragraphs: &[],
    },
    Expected {
        file: "Lines_v2_updated.rm",
        strokes: 10,
        points: 469,
        highlights: 0,
        paragraphs: &[],
    },
    Expected {
        file: "More_color_highlight_shader_v3.15.4.2.rm",
        strokes: 23,
        points: 753,
        highlights: 0,
        paragraphs: &[],
    },
    Expected {
        file: "Normal_AB.rm",
        strokes: 0,
        points: 0,
        highlights: 0,
        paragraphs: &[(PLAIN, "AB")],
    },
    Expected {
        file: "Normal_A_stroke_2_layers.rm",
        strokes: 2,
        points: 14,
        highlights: 0,
        paragraphs: &[(PLAIN, "A")],
    },
    Expected {
        file: "Normal_A_stroke_2_layers_v3.2.2.rm",
        strokes: 3,
        points: 55,
        highlights: 0,
        paragraphs: &[(PLAIN, "A"), (PLAIN, "v3.2.2")],
    },
    Expected {
        file: "Normal_A_stroke_2_layers_v3.3.2.rm",
        strokes: 9,
        points: 223,
        highlights: 0,
        paragraphs: &[
            (PLAIN, "A"),
            (PLAIN, "v3.2.2"),
            (PLAIN, "Normal bold italic"),
            (PLAIN, "Bold italic normal"),
            (ParagraphStyle::Bold, "Bold line"),
            (PLAIN, "Normal line"),
            (ParagraphStyle::Heading, "Heading line"),
        ],
    },
    Expected {
        file: "Wikipedia_highlighted_p1.rm",
        strokes: 0,
        points: 0,
        highlights: 4,
        paragraphs: &[],
    },
    Expected {
        file: "Wikipedia_highlighted_p2.rm",
        strokes: 0,
        points: 0,
        highlights: 2,
        paragraphs: &[],
    },
    Expected {
        file: "With_SceneInfo_Block.rm",
        strokes: 13,
        points: 400,
        highlights: 0,
        paragraphs: &[(PLAIN, "TEST TEXT"), (PLAIN, "Test text from keyboard")],
    },
    Expected {
        file: "test-crdt-ordering.rm",
        strokes: 0,
        points: 0,
        highlights: 0,
        paragraphs: &[(ParagraphStyle::Heading, "A12_Z")],
    },
];

fn fixture(file: &str) -> Page {
    let path = format!(
        "{}/tests/fixtures/rmscene/{file}",
        env!("CARGO_MANIFEST_DIR")
    );
    let bytes = std::fs::read(&path).unwrap();
    parse_page(&bytes).unwrap_or_else(|problem| panic!("{file}: {problem}"))
}

#[test]
fn every_fixture_reads_as_rmscene_reads_it() {
    for expected in EXPECTED_BY_RMSCENE {
        let page = fixture(expected.file);
        let points: usize = page.strokes.iter().map(|stroke| stroke.points.len()).sum();
        let paragraphs: Vec<Paragraph> = expected
            .paragraphs
            .iter()
            .map(|(style, text)| Paragraph {
                style: *style,
                text: (*text).to_owned(),
            })
            .collect();

        assert_eq!(page.strokes.len(), expected.strokes, "{}", expected.file);
        assert_eq!(points, expected.points, "{}", expected.file);
        assert_eq!(
            page.highlights.len(),
            expected.highlights,
            "{}",
            expected.file
        );
        assert_eq!(
            page.typed_text
                .map(|text| text.paragraphs)
                .unwrap_or_default(),
            paragraphs,
            "{}",
            expected.file
        );
    }
}

#[test]
fn highlighted_pdf_text_is_read_in_order() {
    let page = fixture("Wikipedia_highlighted_p1.rm");
    let texts: Vec<&str> = page
        .highlights
        .iter()
        .map(|highlight| highlight.text.as_str())
        .collect();

    assert_eq!(
        texts,
        [
            "The reMarkable uses electronic paper",
            "ReMarkable uses its own operating system, named Codex.",
            "Codex is based on Linux and optimized for electronic paper",
            "display technology.[13]",
        ]
    );
}

#[test]
fn styled_paragraphs_become_markdown() {
    let page = fixture("Bold_Heading_Bullet_Normal.rm");

    assert_eq!(
        page.typed_text.unwrap().markdown(),
        "**A**\n# new line\n- B is a letter of the alphabet\nC"
    );
}
