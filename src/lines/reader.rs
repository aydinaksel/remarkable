use std::num::TryFromIntError;

const HEADER_V6: &[u8] = b"reMarkable .lines file, version=6          ";
const HEADER_PREFIX: &[u8] = b"reMarkable .lines file, version=";
const VARUINT_PAYLOAD_MASK: u8 = 0x7F;
const VARUINT_CONTINUATION: u8 = 0x80;
const VARUINT_PAYLOAD_BITS: u32 = 7;
const TAG_TYPE_BITS: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CrdtId {
    pub author: u8,
    pub sequence: u64,
}

impl CrdtId {
    pub const END_MARKER: Self = Self {
        author: 0,
        sequence: 0,
    };
    pub const ROOT_GROUP: Self = Self {
        author: 0,
        sequence: 1,
    };

    pub fn following(self) -> Result<Self, LinesProblem> {
        let sequence = self
            .sequence
            .checked_add(1)
            .ok_or(LinesProblem::IdentifierOverflow(self))?;
        Ok(Self {
            author: self.author,
            sequence,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagType {
    Identifier,
    Length4,
    Byte8,
    Byte4,
    Byte1,
}

impl TagType {
    fn code(self) -> u64 {
        match self {
            Self::Identifier => 0xF,
            Self::Length4 => 0xC,
            Self::Byte8 => 0x8,
            Self::Byte4 => 0x4,
            Self::Byte1 => 0x1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum LinesProblem {
    #[error(
        "the page is in .rm format version {0}, written before reMarkable 3.0, which is not supported"
    )]
    UnsupportedFormatVersion(String),
    #[error("the page does not start with a reMarkable .lines header")]
    NotLinesFile,
    #[error("the page ends early: {needed} more bytes were needed at offset {offset}")]
    UnexpectedEnd { offset: usize, needed: usize },
    #[error("expected field {expected_index} of type {expected_type:?} at offset {offset}")]
    UnexpectedTag {
        offset: usize,
        expected_index: u64,
        expected_type: TagType,
    },
    #[error("a variable-length number at offset {0} does not fit in 64 bits")]
    NumberTooLong(usize),
    #[error("a length does not fit in memory: {0}")]
    LengthTooLarge(#[from] TryFromIntError),
    #[error("text at offset {offset} is not UTF-8: {error}")]
    TextNotUtf8 {
        offset: usize,
        error: std::str::Utf8Error,
    },
    #[error("{length} bytes of points are not a whole number of {point_size}-byte points")]
    PartialPoint { length: usize, point_size: usize },
    #[error("stroke points in version {0} are not supported")]
    UnsupportedPointVersion(u8),
    #[error("a scene item of type {found} sits in a block that holds type {expected}")]
    ItemTypeMismatch { expected: u8, found: u8 },
    #[error("the identifier after {0:?} does not fit in 64 bits")]
    IdentifierOverflow(CrdtId),
    #[error("the order of the page's items forms a cycle")]
    CyclicOrder,
    #[error("paragraph style {0} is not one the reader knows")]
    UnknownParagraphStyle(u8),
    #[error("a paragraph style entry starts with byte {0}, not the style marker")]
    MalformedParagraphStyle(u8),
}

#[derive(Clone, Copy)]
pub struct Reader<'a> {
    data: &'a [u8],
    position: usize,
    base_offset: usize,
}

pub struct Block<'a> {
    pub block_type: u8,
    pub current_version: u8,
    pub body: Reader<'a>,
}

pub fn blocks(file: &[u8]) -> Result<Vec<Block<'_>>, LinesProblem> {
    let mut reader = Reader::new(file);
    let header = reader.take(HEADER_V6.len())?;
    if header != HEADER_V6 {
        return Err(header_problem(header));
    }
    let mut blocks = Vec::new();
    while reader.remaining() > 0 {
        let length = usize::try_from(reader.u32()?)?;
        reader.skip(1)?;
        reader.skip(1)?;
        let current_version = reader.u8()?;
        let block_type = reader.u8()?;
        let body = reader.sub_reader(length)?;
        blocks.push(Block {
            block_type,
            current_version,
            body,
        });
    }
    Ok(blocks)
}

fn header_problem(header: &[u8]) -> LinesProblem {
    match header.strip_prefix(HEADER_PREFIX) {
        Some(version) => LinesProblem::UnsupportedFormatVersion(
            String::from_utf8_lossy(version).trim().to_owned(),
        ),
        None => LinesProblem::NotLinesFile,
    }
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            position: 0,
            base_offset: 0,
        }
    }

    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.position)
    }

    fn offset(&self) -> usize {
        self.base_offset.saturating_add(self.position)
    }

    pub fn take(&mut self, count: usize) -> Result<&'a [u8], LinesProblem> {
        let unavailable = LinesProblem::UnexpectedEnd {
            offset: self.offset(),
            needed: count,
        };
        let end = self
            .position
            .checked_add(count)
            .ok_or_else(|| unavailable.clone())?;
        let bytes = self.data.get(self.position..end).ok_or(unavailable)?;
        self.position = end;
        Ok(bytes)
    }

    pub fn skip(&mut self, count: usize) -> Result<(), LinesProblem> {
        self.take(count).map(drop)
    }

    fn sub_reader(&mut self, length: usize) -> Result<Self, LinesProblem> {
        let base_offset = self.offset();
        let data = self.take(length)?;
        Ok(Self {
            data,
            position: 0,
            base_offset,
        })
    }

    fn array<const LENGTH: usize>(&mut self) -> Result<[u8; LENGTH], LinesProblem> {
        let offset = self.offset();
        self.take(LENGTH)?
            .first_chunk::<LENGTH>()
            .copied()
            .ok_or(LinesProblem::UnexpectedEnd {
                offset,
                needed: LENGTH,
            })
    }

    pub fn u8(&mut self) -> Result<u8, LinesProblem> {
        self.array::<1>().map(u8::from_le_bytes)
    }

    pub fn u16(&mut self) -> Result<u16, LinesProblem> {
        self.array::<2>().map(u16::from_le_bytes)
    }

    pub fn u32(&mut self) -> Result<u32, LinesProblem> {
        self.array::<4>().map(u32::from_le_bytes)
    }

    pub fn f32(&mut self) -> Result<f32, LinesProblem> {
        self.array::<4>().map(f32::from_le_bytes)
    }

    pub fn f64(&mut self) -> Result<f64, LinesProblem> {
        self.array::<8>().map(f64::from_le_bytes)
    }

    pub fn varuint(&mut self) -> Result<u64, LinesProblem> {
        let offset = self.offset();
        let mut result: u64 = 0;
        let mut shift: u32 = 0;
        loop {
            let byte = self.u8()?;
            let payload = u64::from(byte & VARUINT_PAYLOAD_MASK);
            let shifted = payload
                .checked_shl(shift)
                .filter(|shifted| shifted.checked_shr(shift) == Some(payload))
                .ok_or(LinesProblem::NumberTooLong(offset))?;
            result |= shifted;
            if byte & VARUINT_CONTINUATION == 0 {
                return Ok(result);
            }
            shift = shift
                .checked_add(VARUINT_PAYLOAD_BITS)
                .filter(|next_shift| *next_shift < u64::BITS)
                .ok_or(LinesProblem::NumberTooLong(offset))?;
        }
    }

    pub fn crdt_id(&mut self) -> Result<CrdtId, LinesProblem> {
        let author = self.u8()?;
        let sequence = self.varuint()?;
        Ok(CrdtId { author, sequence })
    }

    fn tag_code(index: u64, tag_type: TagType) -> Option<u64> {
        index
            .checked_shl(TAG_TYPE_BITS)
            .map(|shifted| shifted | tag_type.code())
    }

    fn expect_tag(&mut self, index: u64, tag_type: TagType) -> Result<(), LinesProblem> {
        let offset = self.offset();
        let found = self.varuint()?;
        if Some(found) == Self::tag_code(index, tag_type) {
            Ok(())
        } else {
            Err(LinesProblem::UnexpectedTag {
                offset,
                expected_index: index,
                expected_type: tag_type,
            })
        }
    }

    pub fn check_tag(&self, index: u64, tag_type: TagType) -> bool {
        let mut lookahead = *self;
        match (lookahead.varuint(), Self::tag_code(index, tag_type)) {
            (Ok(found), Some(expected)) => found == expected,
            _ => false,
        }
    }

    pub fn id(&mut self, index: u64) -> Result<CrdtId, LinesProblem> {
        self.expect_tag(index, TagType::Identifier)?;
        self.crdt_id()
    }

    pub fn bool(&mut self, index: u64) -> Result<bool, LinesProblem> {
        self.expect_tag(index, TagType::Byte1)?;
        Ok(self.u8()? != 0)
    }

    pub fn int(&mut self, index: u64) -> Result<u32, LinesProblem> {
        self.expect_tag(index, TagType::Byte4)?;
        self.u32()
    }

    pub fn optional_int(&mut self, index: u64) -> Result<Option<u32>, LinesProblem> {
        if self.remaining() > 0 && self.check_tag(index, TagType::Byte4) {
            self.int(index).map(Some)
        } else {
            Ok(None)
        }
    }

    pub fn optional_id(&mut self, index: u64) -> Result<Option<CrdtId>, LinesProblem> {
        if self.remaining() > 0 && self.check_tag(index, TagType::Identifier) {
            self.id(index).map(Some)
        } else {
            Ok(None)
        }
    }

    pub fn float(&mut self, index: u64) -> Result<f32, LinesProblem> {
        self.expect_tag(index, TagType::Byte4)?;
        self.f32()
    }

    pub fn double(&mut self, index: u64) -> Result<f64, LinesProblem> {
        self.expect_tag(index, TagType::Byte8)?;
        self.f64()
    }

    pub fn subblock(&mut self, index: u64) -> Result<Self, LinesProblem> {
        self.expect_tag(index, TagType::Length4)?;
        let length = usize::try_from(self.u32()?)?;
        self.sub_reader(length)
    }

    pub fn has_subblock(&self, index: u64) -> bool {
        self.remaining() > 0 && self.check_tag(index, TagType::Length4)
    }

    pub fn string(&mut self, index: u64) -> Result<String, LinesProblem> {
        let mut block = self.subblock(index)?;
        block.raw_string()
    }

    pub fn string_with_format(
        &mut self,
        index: u64,
    ) -> Result<(String, Option<u32>), LinesProblem> {
        let mut block = self.subblock(index)?;
        let text = block.raw_string()?;
        let format = block.optional_int(2)?;
        Ok((text, format))
    }

    fn raw_string(&mut self) -> Result<String, LinesProblem> {
        let length = usize::try_from(self.varuint()?)?;
        self.skip(1)?;
        let offset = self.offset();
        let bytes = self.take(length)?;
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|error| LinesProblem::TextNotUtf8 { offset, error })
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::{CrdtId, LinesProblem, Reader, blocks};

    fn encode_varuint(mut value: u64) -> Vec<u8> {
        let mut bytes = Vec::new();
        loop {
            let low = u8::try_from(value & 0x7F).unwrap();
            value >>= 7;
            if value == 0 {
                bytes.push(low);
                return bytes;
            }
            bytes.push(low | 0x80);
        }
    }

    proptest! {
        #[test]
        fn every_varuint_reads_back_as_written(value in any::<u64>()) {
            let bytes = encode_varuint(value);
            prop_assert_eq!(Reader::new(&bytes).varuint(), Ok(value));
        }

        #[test]
        fn every_identifier_reads_back_as_written(author in any::<u8>(), sequence in any::<u64>()) {
            let mut bytes = vec![author];
            bytes.extend(encode_varuint(sequence));
            prop_assert_eq!(Reader::new(&bytes).crdt_id(), Ok(CrdtId { author, sequence }));
        }

        #[test]
        fn arbitrary_bytes_never_panic_the_block_reader(bytes in proptest::collection::vec(any::<u8>(), 0..256)) {
            let mut file = b"reMarkable .lines file, version=6          ".to_vec();
            file.extend(bytes);
            let _outcome = blocks(&file).map(|blocks| blocks.len());
        }
    }

    #[test]
    fn a_varuint_longer_than_64_bits_is_refused() {
        let bytes = [0xFF; 11];
        assert_eq!(
            Reader::new(&bytes).varuint(),
            Err(LinesProblem::NumberTooLong(0))
        );
    }

    #[test]
    fn a_version_5_page_is_refused_by_name() {
        let file = b"reMarkable .lines file, version=5          ";
        assert_eq!(
            blocks(file).err(),
            Some(LinesProblem::UnsupportedFormatVersion("5".to_owned()))
        );
    }

    #[test]
    fn a_file_that_is_not_a_page_is_refused() {
        let file = [0_u8; 64];
        assert_eq!(blocks(&file).err(), Some(LinesProblem::NotLinesFile));
    }
}
