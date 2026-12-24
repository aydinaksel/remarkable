use std::collections::{HashMap, HashSet};

use super::order::{SequenceLink, ordered};
use super::reader::{Block, CrdtId, LinesProblem, Reader, blocks};
use super::text::{TextItem, TextValue, TypedText};

const TREE_NODE_BLOCK: u8 = 0x02;
const GLYPH_ITEM_BLOCK: u8 = 0x03;
const GROUP_ITEM_BLOCK: u8 = 0x04;
const LINE_ITEM_BLOCK: u8 = 0x05;
const TEXT_ITEM_BLOCK: u8 = 0x06;
const ROOT_TEXT_BLOCK: u8 = 0x07;
const TOMBSTONE_ITEM_BLOCK: u8 = 0x08;

const GLYPH_ITEM_TYPE: u8 = 0x01;
const GROUP_ITEM_TYPE: u8 = 0x02;
const LINE_ITEM_TYPE: u8 = 0x03;
const TEXT_ITEM_TYPE: u8 = 0x05;

const COMPACT_POINT_BYTES: usize = 14;
const WIDE_POINT_BYTES: usize = 24;
const STORED_WIDTH_PER_PIXEL: f32 = 4.0;

#[derive(Debug, Default)]
pub struct Page {
    pub strokes: Vec<Stroke>,
    pub highlights: Vec<Highlight>,
    pub typed_text: Option<TypedText>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Pen,
    Highlighter,
    Eraser,
}

impl Tool {
    fn from_code(code: u32) -> Self {
        match code {
            5 | 18 | 23 => Self::Highlighter,
            6 | 8 => Self::Eraser,
            _ => Self::Pen,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

impl Rgba {
    fn from_packed(packed: u32) -> Self {
        let [blue, green, red, alpha] = packed.to_le_bytes();
        Self {
            red,
            green,
            blue,
            alpha,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colour {
    pub palette_index: u32,
    pub exact: Option<Rgba>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
    pub width_pixels: f32,
}

#[derive(Debug)]
pub struct Stroke {
    pub tool: Tool,
    pub colour: Colour,
    pub points: Vec<Point>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rectangle {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug)]
pub struct Highlight {
    pub text: String,
    pub colour: Colour,
    pub rectangles: Vec<Rectangle>,
}

enum ItemValue {
    Group(CrdtId),
    Line(Stroke),
    Glyph(Highlight),
    Unrendered,
}

struct SceneItem {
    link: SequenceLink,
    value: Option<ItemValue>,
}

#[derive(Default)]
struct SceneBuilder {
    hidden_groups: HashSet<CrdtId>,
    sequences: HashMap<CrdtId, HashMap<CrdtId, SceneItem>>,
    typed_text: Option<TypedText>,
}

pub fn parse_page(file: &[u8]) -> Result<Page, LinesProblem> {
    let mut builder = SceneBuilder::default();
    for block in blocks(file)? {
        builder.add(block)?;
    }
    builder.finish()
}

impl SceneBuilder {
    fn add(&mut self, block: Block<'_>) -> Result<(), LinesProblem> {
        let mut body = block.body;
        match block.block_type {
            TREE_NODE_BLOCK => self.add_tree_node(&mut body),
            GLYPH_ITEM_BLOCK => {
                self.add_item(&mut body, Some(GLYPH_ITEM_TYPE), block.current_version)
            }
            GROUP_ITEM_BLOCK => {
                self.add_item(&mut body, Some(GROUP_ITEM_TYPE), block.current_version)
            }
            LINE_ITEM_BLOCK => {
                self.add_item(&mut body, Some(LINE_ITEM_TYPE), block.current_version)
            }
            TEXT_ITEM_BLOCK => {
                self.add_item(&mut body, Some(TEXT_ITEM_TYPE), block.current_version)
            }
            TOMBSTONE_ITEM_BLOCK => self.add_item(&mut body, None, block.current_version),
            ROOT_TEXT_BLOCK => {
                self.typed_text = Some(read_root_text(&mut body)?);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn add_tree_node(&mut self, body: &mut Reader<'_>) -> Result<(), LinesProblem> {
        let node_id = body.id(1)?;
        body.subblock(2)?;
        let mut visibility = body.subblock(3)?;
        visibility.id(1)?;
        if visibility.bool(2)? {
            self.hidden_groups.remove(&node_id);
        } else {
            self.hidden_groups.insert(node_id);
        }
        Ok(())
    }

    fn add_item(
        &mut self,
        body: &mut Reader<'_>,
        expected_item_type: Option<u8>,
        version: u8,
    ) -> Result<(), LinesProblem> {
        let parent_id = body.id(1)?;
        let link = SequenceLink {
            item_id: body.id(2)?,
            left_id: body.id(3)?,
            right_id: body.id(4)?,
        };
        body.int(5)?;
        let value = if body.has_subblock(6) {
            let mut value_block = body.subblock(6)?;
            Some(read_item_value(
                &mut value_block,
                expected_item_type,
                version,
            )?)
        } else {
            None
        };
        self.sequences
            .entry(parent_id)
            .or_default()
            .insert(link.item_id, SceneItem { link, value });
        Ok(())
    }

    fn finish(mut self) -> Result<Page, LinesProblem> {
        let mut page = Page {
            strokes: Vec::new(),
            highlights: Vec::new(),
            typed_text: self.typed_text.take(),
        };
        let mut visited = HashSet::new();
        self.collect(CrdtId::ROOT_GROUP, &mut page, &mut visited)?;
        Ok(page)
    }

    fn collect(
        &mut self,
        group: CrdtId,
        page: &mut Page,
        visited: &mut HashSet<CrdtId>,
    ) -> Result<(), LinesProblem> {
        if !visited.insert(group) || self.hidden_groups.contains(&group) {
            return Ok(());
        }
        let Some(mut items) = self.sequences.remove(&group) else {
            return Ok(());
        };
        let links: Vec<SequenceLink> = items
            .values()
            .map(|item| SequenceLink {
                item_id: item.link.item_id,
                left_id: item.link.left_id,
                right_id: item.link.right_id,
            })
            .collect();
        for item_id in ordered(&links)? {
            match items.remove(&item_id).and_then(|item| item.value) {
                Some(ItemValue::Group(child)) => self.collect(child, page, visited)?,
                Some(ItemValue::Line(stroke)) => page.strokes.push(stroke),
                Some(ItemValue::Glyph(highlight)) => page.highlights.push(highlight),
                Some(ItemValue::Unrendered) | None => {}
            }
        }
        Ok(())
    }
}

fn read_item_value(
    block: &mut Reader<'_>,
    expected_item_type: Option<u8>,
    version: u8,
) -> Result<ItemValue, LinesProblem> {
    let item_type = block.u8()?;
    let Some(expected) = expected_item_type else {
        return Ok(ItemValue::Unrendered);
    };
    if item_type != expected {
        return Err(LinesProblem::ItemTypeMismatch {
            expected,
            found: item_type,
        });
    }
    match item_type {
        GROUP_ITEM_TYPE => Ok(ItemValue::Group(block.id(2)?)),
        LINE_ITEM_TYPE => read_line(block, version).map(ItemValue::Line),
        GLYPH_ITEM_TYPE => read_glyph(block).map(ItemValue::Glyph),
        _ => Ok(ItemValue::Unrendered),
    }
}

fn read_line(block: &mut Reader<'_>, version: u8) -> Result<Stroke, LinesProblem> {
    let tool = Tool::from_code(block.int(1)?);
    let palette_index = block.int(2)?;
    block.double(3)?;
    block.float(4)?;
    let points = read_points(&mut block.subblock(5)?, version)?;
    block.id(6)?;
    block.optional_id(7)?;
    let exact = block.optional_int(8)?.map(Rgba::from_packed);
    Ok(Stroke {
        tool,
        colour: Colour {
            palette_index,
            exact,
        },
        points,
    })
}

fn read_points(block: &mut Reader<'_>, version: u8) -> Result<Vec<Point>, LinesProblem> {
    let point_size = match version {
        1 => WIDE_POINT_BYTES,
        2 => COMPACT_POINT_BYTES,
        other => return Err(LinesProblem::UnsupportedPointVersion(other)),
    };
    let length = block.remaining();
    let count = match (
        length.checked_rem(point_size),
        length.checked_div(point_size),
    ) {
        (Some(0), Some(count)) => count,
        _ => return Err(LinesProblem::PartialPoint { length, point_size }),
    };
    let mut points = Vec::with_capacity(count);
    for _ in 0..count {
        let x = block.f32()?;
        let y = block.f32()?;
        let width_pixels = if version == 1 {
            block.f32()?;
            block.f32()?;
            let width = block.f32()?;
            block.f32()?;
            width
        } else {
            block.u16()?;
            let stored_width = block.u16()?;
            block.skip(2)?;
            f32::from(stored_width) / STORED_WIDTH_PER_PIXEL
        };
        points.push(Point { x, y, width_pixels });
    }
    Ok(points)
}

fn read_glyph(block: &mut Reader<'_>) -> Result<Highlight, LinesProblem> {
    block.optional_int(2)?;
    block.optional_int(3)?;
    let palette_index = block.int(4)?;
    let text = block.string(5)?;
    let mut rectangle_block = block.subblock(6)?;
    let count = rectangle_block.varuint()?;
    let mut rectangles = Vec::new();
    for _ in 0..count {
        rectangles.push(Rectangle {
            x: rectangle_block.f64()?,
            y: rectangle_block.f64()?,
            width: rectangle_block.f64()?,
            height: rectangle_block.f64()?,
        });
    }
    let exact = block.optional_int(10)?.map(Rgba::from_packed);
    Ok(Highlight {
        text,
        colour: Colour {
            palette_index,
            exact,
        },
        rectangles,
    })
}

fn read_root_text(body: &mut Reader<'_>) -> Result<TypedText, LinesProblem> {
    body.id(1)?;
    let mut text_block = body.subblock(2)?;
    let mut items_block = text_block.subblock(1)?.subblock(1)?;
    let item_count = items_block.varuint()?;
    let mut items = Vec::new();
    for _ in 0..item_count {
        items.push(read_text_item(&mut items_block.subblock(0)?)?);
    }
    let mut styles_block = text_block.subblock(2)?.subblock(1)?;
    let style_count = styles_block.varuint()?;
    let mut paragraph_styles = HashMap::new();
    for _ in 0..style_count {
        let character = styles_block.crdt_id()?;
        styles_block.id(1)?;
        let mut style = styles_block.subblock(2)?;
        let marker = style.u8()?;
        if marker != super::text::PARAGRAPH_STYLE_MARKER {
            return Err(LinesProblem::MalformedParagraphStyle(marker));
        }
        paragraph_styles.insert(
            character,
            super::text::ParagraphStyle::from_code(style.u8()?)?,
        );
    }
    TypedText::assemble(&items, &paragraph_styles)
}

fn read_text_item(block: &mut Reader<'_>) -> Result<TextItem, LinesProblem> {
    let item_id = block.id(2)?;
    let left_id = block.id(3)?;
    let right_id = block.id(4)?;
    let deleted_length = block.int(5)?;
    let value = if block.has_subblock(6) {
        match block.string_with_format(6)? {
            (_, Some(_)) => TextValue::Format,
            (text, None) => TextValue::Text(text),
        }
    } else {
        TextValue::Text(String::new())
    };
    Ok(TextItem {
        item_id,
        left_id,
        right_id,
        deleted_length,
        value,
    })
}
