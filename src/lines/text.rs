use std::collections::HashMap;

use super::order::{SequenceLink, ordered};
use super::reader::{CrdtId, LinesProblem};

pub const PARAGRAPH_STYLE_MARKER: u8 = 17;

pub struct TextItem {
    pub item_id: CrdtId,
    pub left_id: CrdtId,
    pub right_id: CrdtId,
    pub deleted_length: u32,
    pub value: TextValue,
}

pub enum TextValue {
    Text(String),
    Format,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParagraphStyle {
    Basic,
    Plain,
    Heading,
    Bold,
    Bullet,
    NestedBullet,
    Checkbox,
    CheckedCheckbox,
}

impl ParagraphStyle {
    pub fn from_code(code: u8) -> Result<Self, LinesProblem> {
        match code {
            0 => Ok(Self::Basic),
            1 => Ok(Self::Plain),
            2 => Ok(Self::Heading),
            3 => Ok(Self::Bold),
            4 => Ok(Self::Bullet),
            5 => Ok(Self::NestedBullet),
            6 => Ok(Self::Checkbox),
            7 => Ok(Self::CheckedCheckbox),
            other => Err(LinesProblem::UnknownParagraphStyle(other)),
        }
    }

    fn markdown(self, text: &str) -> String {
        match self {
            Self::Basic | Self::Plain => text.to_owned(),
            Self::Heading => format!("# {text}"),
            Self::Bold => format!("**{text}**"),
            Self::Bullet => format!("- {text}"),
            Self::NestedBullet => format!("  - {text}"),
            Self::Checkbox => format!("- [ ] {text}"),
            Self::CheckedCheckbox => format!("- [x] {text}"),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Paragraph {
    pub style: ParagraphStyle,
    pub text: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct TypedText {
    pub paragraphs: Vec<Paragraph>,
}

enum Character {
    Visible(char),
    Deleted,
    Format,
}

struct ExpandedCharacter {
    link: SequenceLink,
    character: Character,
}

impl TypedText {
    pub fn assemble(
        items: &[TextItem],
        paragraph_styles: &HashMap<CrdtId, ParagraphStyle>,
    ) -> Result<Self, LinesProblem> {
        let mut characters = Vec::new();
        for item in items {
            expand(item, &mut characters)?;
        }
        let links: Vec<SequenceLink> = characters
            .iter()
            .map(|expanded| SequenceLink {
                item_id: expanded.link.item_id,
                left_id: expanded.link.left_id,
                right_id: expanded.link.right_id,
            })
            .collect();
        let by_id: HashMap<CrdtId, &Character> = characters
            .iter()
            .map(|expanded| (expanded.link.item_id, &expanded.character))
            .collect();

        let style_of = |start: CrdtId| {
            paragraph_styles
                .get(&start)
                .copied()
                .unwrap_or(ParagraphStyle::Plain)
        };
        let mut paragraphs = Vec::new();
        let mut start = CrdtId::END_MARKER;
        let mut text = String::new();
        let mut is_first_character = true;
        for id in ordered(&links)? {
            let Some(character) = by_id.get(&id) else {
                continue;
            };
            match character {
                Character::Visible('\n') if is_first_character => start = id,
                Character::Visible('\n') => {
                    paragraphs.push(Paragraph {
                        style: style_of(start),
                        text: std::mem::take(&mut text),
                    });
                    start = id;
                }
                Character::Visible(visible) => text.push(*visible),
                Character::Deleted | Character::Format => {}
            }
            is_first_character = false;
        }
        if !text.is_empty() || start != CrdtId::END_MARKER {
            paragraphs.push(Paragraph {
                style: style_of(start),
                text,
            });
        }
        Ok(Self { paragraphs })
    }

    pub fn markdown(&self) -> String {
        self.paragraphs
            .iter()
            .map(|paragraph| paragraph.style.markdown(&paragraph.text))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn expand(item: &TextItem, characters: &mut Vec<ExpandedCharacter>) -> Result<(), LinesProblem> {
    let values: Vec<Character> = match &item.value {
        _ if item.deleted_length > 0 => (0..item.deleted_length)
            .map(|_| Character::Deleted)
            .collect(),
        TextValue::Format => vec![Character::Format],
        TextValue::Text(text) => text.chars().map(Character::Visible).collect(),
    };
    let last_index = values.len().saturating_sub(1);
    let mut item_id = item.item_id;
    let mut left_id = item.left_id;
    for (index, character) in values.into_iter().enumerate() {
        let right_id = if index == last_index {
            item.right_id
        } else {
            item_id.following()?
        };
        characters.push(ExpandedCharacter {
            link: SequenceLink {
                item_id,
                left_id,
                right_id,
            },
            character,
        });
        left_id = item_id;
        item_id = right_id;
    }
    Ok(())
}
