// LiveMaker LSB binary parser - stage 1
// No external dependencies.
// Strings are preserved as raw CP932 bytes.

use std::fmt;

const MAX_ITEMS: usize = 2_000_000;
const MAX_STRING: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone)]
pub enum ParseError {
    UnexpectedEof {
        offset: usize,
        needed: usize,
        remaining: usize,
    },
    InvalidValue(String),
    LimitExceeded {
        what: &'static str,
        value: usize,
        limit: usize,
    },
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedEof {
                offset,
                needed,
                remaining,
            } => write!(
                f,
                "unexpected EOF at 0x{offset:X}: need {needed} bytes, have {remaining}"
            ),
            Self::InvalidValue(s) => write!(f, "invalid value: {s}"),
            Self::LimitExceeded { what, value, limit } => {
                write!(f, "{what} {value} exceeds limit {limit}")
            }
        }
    }
}

impl std::error::Error for ParseError {}

pub type ParseResult<T> = Result<T, ParseError>;

#[derive(Debug, Clone)]
pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn position(&self) -> usize {
        self.pos
    }

    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    pub fn is_empty(&self) -> bool {
        self.remaining() == 0
    }

    pub fn read_bytes(&mut self, len: usize) -> ParseResult<&'a [u8]> {
        if len > self.remaining() {
            return Err(ParseError::UnexpectedEof {
                offset: self.pos,
                needed: len,
                remaining: self.remaining(),
            });
        }

        let start = self.pos;
        self.pos += len;
        Ok(&self.data[start..self.pos])
    }

    pub fn read_u8(&mut self) -> ParseResult<u8> {
        Ok(self.read_bytes(1)?[0])
    }

    pub fn read_u32(&mut self) -> ParseResult<u32> {
        let b = self.read_bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn read_i32(&mut self) -> ParseResult<i32> {
        let b = self.read_bytes(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn read_pascal_bytes(&mut self) -> ParseResult<Vec<u8>> {
        let len = self.read_u32()? as usize;

        if len > MAX_STRING {
            return Err(ParseError::LimitExceeded {
                what: "string length",
                value: len,
                limit: MAX_STRING,
            });
        }

        Ok(self.read_bytes(len)?.to_vec())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ParamType {
    Var = 0,
    Int = 1,
    Float = 2,
    Flag = 3,
    Str = 4,
}

impl ParamType {
    pub fn from_byte(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Var),
            1 => Some(Self::Int),
            2 => Some(Self::Float),
            3 => Some(Self::Flag),
            4 => Some(Self::Str),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum ParamValue {
    // Var and Str are both CP932 Pascal strings in the source format.
    StringBytes(Vec<u8>),
    Int(i32),
    // LiveMaker stores extended precision as 10 raw bytes.
    Float80([u8; 10]),
    Flag(u8),
}

#[derive(Debug, Clone)]
pub struct Param {
    pub type_id: u8,
    pub value: ParamValue,
}

impl Param {
    pub fn parse(r: &mut Reader<'_>) -> ParseResult<Self> {
        let type_id = r.read_u8()?;

        let value = match ParamType::from_byte(type_id) {
            Some(ParamType::Int) => ParamValue::Int(r.read_i32()?),

            Some(ParamType::Float) => {
                let b = r.read_bytes(10)?;
                let mut raw = [0u8; 10];
                raw.copy_from_slice(b);
                ParamValue::Float80(raw)
            }

            Some(ParamType::Flag) => ParamValue::Flag(r.read_u8()?),

            Some(ParamType::Var) | Some(ParamType::Str) | None => {
                ParamValue::StringBytes(r.read_pascal_bytes()?)
            }
        };

        Ok(Self { type_id, value })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum OpeDataType {
    None = 0,
    To = 1,
    Plus = 2,
    Minus = 3,
    Mul = 4,
    Div = 5,
    Mod = 6,
    Or = 7,
    And = 8,
    Xor = 9,
    DimTo = 10,
    Func = 11,
    Equal = 12,
    Big = 13,
    Small = 14,
    EBig = 15,
    ESmall = 16,
    ShiftL = 17,
    ShiftR = 18,
    ComboStr = 19,
    NEqual = 20,
}

impl OpeDataType {
    pub fn from_byte(value: u8) -> Option<Self> {
        Some(match value {
            0 => Self::None,
            1 => Self::To,
            2 => Self::Plus,
            3 => Self::Minus,
            4 => Self::Mul,
            5 => Self::Div,
            6 => Self::Mod,
            7 => Self::Or,
            8 => Self::And,
            9 => Self::Xor,
            10 => Self::DimTo,
            11 => Self::Func,
            12 => Self::Equal,
            13 => Self::Big,
            14 => Self::Small,
            15 => Self::EBig,
            16 => Self::ESmall,
            17 => Self::ShiftL,
            18 => Self::ShiftR,
            19 => Self::ComboStr,
            20 => Self::NEqual,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone)]
pub struct OpeData {
    pub type_id: u8,
    pub name: Vec<u8>,
    pub func: Option<u8>,
    pub operands: Vec<Param>,
}

impl OpeData {
    pub fn parse(r: &mut Reader<'_>) -> ParseResult<Self> {
        let type_id = r.read_u8()?;
        let name = r.read_pascal_bytes()?;
        let count = r.read_u32()? as usize;

        if count > MAX_ITEMS {
            return Err(ParseError::LimitExceeded {
                what: "OpeData operand count",
                value: count,
                limit: MAX_ITEMS,
            });
        }

        let func = if type_id == OpeDataType::Func as u8 {
            Some(r.read_u8()?)
        } else {
            None
        };

        let mut operands = Vec::with_capacity(count);
        for _ in 0..count {
            operands.push(Param::parse(r)?);
        }

        Ok(Self {
            type_id,
            name,
            func,
            operands,
        })
    }
}

#[derive(Debug, Clone)]
pub struct LiveParser {
    pub entries: Vec<OpeData>,
}

impl LiveParser {
    pub fn parse(r: &mut Reader<'_>) -> ParseResult<Self> {
        let count = r.read_u32()? as usize;

        if count > MAX_ITEMS {
            return Err(ParseError::LimitExceeded {
                what: "LiveParser entry count",
                value: count,
                limit: MAX_ITEMS,
            });
        }

        let mut entries = Vec::with_capacity(count);
        for _ in 0..count {
            entries.push(OpeData::parse(r)?);
        }

        Ok(Self { entries })
    }
}

#[derive(Debug, Clone)]
pub struct LsbScript {
    pub version: u32,
    pub flags: u8,
    pub command_count: u32,
    pub param_stream_size: u32,

    // One expanded bit row for each command type/slot.
    pub command_params: Vec<Vec<bool>>,

    // Construct's command array prefix.
    pub commands_count: u32,

    // Raw bytes after commands_count.
    // Stage 2 will parse these into typed commands.
    pub command_data: Vec<u8>,
}

impl LsbScript {
    pub fn parse(data: &[u8]) -> ParseResult<Self> {
        let mut r = Reader::new(data);

        let version = r.read_u32()?;
        if !(103..=117).contains(&version) {
            return Err(ParseError::InvalidValue(format!(
                "unsupported LSB version {version}"
            )));
        }

        let flags = r.read_u8()?;
        let command_count = r.read_u32()?;
        let param_stream_size = r.read_u32()?;

        let rows = command_count as usize;
        let row_size = param_stream_size as usize;

        if rows > MAX_ITEMS {
            return Err(ParseError::LimitExceeded {
                what: "command_params row count",
                value: rows,
                limit: MAX_ITEMS,
            });
        }

        let total = rows
            .checked_mul(row_size)
            .ok_or_else(|| ParseError::InvalidValue("command_params size overflow".into()))?;

        if total > r.remaining() {
            return Err(ParseError::UnexpectedEof {
                offset: r.position(),
                needed: total,
                remaining: r.remaining(),
            });
        }

        let mut command_params = Vec::with_capacity(rows);

        for _ in 0..rows {
            let raw = r.read_bytes(row_size)?;
            let mut bits = Vec::with_capacity(row_size * 8);

            for &byte in raw {
                for shift in 0..8 {
                    bits.push((byte & (1 << shift)) != 0);
                }
            }

            command_params.push(bits);
        }

        let commands_count = r.read_u32()?;
        let remaining = r.remaining();
        let command_data = r.read_bytes(remaining)?.to_vec();

        Ok(Self {
            version,
            flags,
            command_count,
            param_stream_size,
            command_params,
            commands_count,
            command_data,
        })
    }

    pub fn component_count(&self, command_type: usize) -> ParseResult<usize> {
        let row = self.command_params.get(command_type).ok_or_else(|| {
            ParseError::InvalidValue(format!(
                "command type {command_type} has no command_params row"
            ))
        })?;

        Ok(row.iter().filter(|&&enabled| enabled).count())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reader_reads_little_endian() {
        let data = [0x78, 0x56, 0x34, 0x12];
        let mut r = Reader::new(&data);
        assert_eq!(r.read_u32().unwrap(), 0x12345678);
        assert_eq!(r.remaining(), 0);
    }

    #[test]
    fn param_bits_are_lsb_first() {
        let byte = 0b0000_0101u8;
        let bits: Vec<bool> = (0..8).map(|shift| (byte & (1 << shift)) != 0).collect();

        assert_eq!(
            bits,
            vec![true, false, true, false, false, false, false, false]
        );
    }

    #[test]
    fn parses_int_param() {
        let data = [1u8, 0xFE, 0xFF, 0xFF, 0xFF];
        let mut r = Reader::new(&data);
        let p = Param::parse(&mut r).unwrap();

        assert_eq!(p.type_id, 1);
        assert!(matches!(p.value, ParamValue::Int(-2)));
    }

    #[test]
    fn parses_float80_without_conversion() {
        let data = [2u8, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
        let mut r = Reader::new(&data);
        let p = Param::parse(&mut r).unwrap();

        match p.value {
            ParamValue::Float80(raw) => {
                assert_eq!(raw, [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
            }
            _ => panic!("expected Float80"),
        }
    }
}

// ============================================================
// Stage 2: Command types and common command header
// ============================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum CommandType {
    If = 0x00,
    Elseif = 0x01,
    Else = 0x02,
    Label = 0x03,
    Jump = 0x04,
    Call = 0x05,
    Exit = 0x06,
    Wait = 0x07,
    BoxNew = 0x08,
    ImgNew = 0x09,
    MesNew = 0x0A,
    Timer = 0x0B,
    Movie = 0x0C,
    Flip = 0x0D,
    Calc = 0x0E,
    VarNew = 0x0F,
    VarDel = 0x10,
    GetProp = 0x11,
    SetProp = 0x12,
    ObjDel = 0x13,
    TextIns = 0x14,
    MovieStop = 0x15,
    ClrHist = 0x16,
    Cinema = 0x17,
    Caption = 0x18,
    Menu = 0x19,
    MenuClose = 0x1A,
    Comment = 0x1B,
    TextClr = 0x1C,
    CallHist = 0x1D,
    Button = 0x1E,
    While = 0x1F,
    WhileInit = 0x20,
    WhileLoop = 0x21,
    Break = 0x22,
    Continue = 0x23,
    ParticleNew = 0x24,
    FireNew = 0x25,
    GameSave = 0x26,
    GameLoad = 0x27,
    PCReset = 0x28,
    Reset = 0x29,
    Sound = 0x2A,
    EditNew = 0x2B,
    MemoNew = 0x2C,
    Terminate = 0x2D,
    DoEvent = 0x2E,
    ClrRead = 0x2F,
    MapImgNew = 0x30,
    WaveNew = 0x31,
    TileNew = 0x32,
    SliderNew = 0x33,
    ScrollbarNew = 0x34,
    GaugeNew = 0x35,
    CGCaption = 0x36,
    MediaPlay = 0x37,
    PrevMenuNew = 0x38,
    PropMotion = 0x39,
    FormatHist = 0x3A,
    SaveCabinet = 0x3B,
    LoadCabinet = 0x3C,
    IFDEF = 0x3D,
    IFNDEF = 0x3E,
    ENDIF = 0x3F,
}

impl CommandType {
    pub fn from_byte(value: u8) -> Option<Self> {
        Some(match value {
            0x00 => Self::If,
            0x01 => Self::Elseif,
            0x02 => Self::Else,
            0x03 => Self::Label,
            0x04 => Self::Jump,
            0x05 => Self::Call,
            0x06 => Self::Exit,
            0x07 => Self::Wait,
            0x08 => Self::BoxNew,
            0x09 => Self::ImgNew,
            0x0A => Self::MesNew,
            0x0B => Self::Timer,
            0x0C => Self::Movie,
            0x0D => Self::Flip,
            0x0E => Self::Calc,
            0x0F => Self::VarNew,
            0x10 => Self::VarDel,
            0x11 => Self::GetProp,
            0x12 => Self::SetProp,
            0x13 => Self::ObjDel,
            0x14 => Self::TextIns,
            0x15 => Self::MovieStop,
            0x16 => Self::ClrHist,
            0x17 => Self::Cinema,
            0x18 => Self::Caption,
            0x19 => Self::Menu,
            0x1A => Self::MenuClose,
            0x1B => Self::Comment,
            0x1C => Self::TextClr,
            0x1D => Self::CallHist,
            0x1E => Self::Button,
            0x1F => Self::While,
            0x20 => Self::WhileInit,
            0x21 => Self::WhileLoop,
            0x22 => Self::Break,
            0x23 => Self::Continue,
            0x24 => Self::ParticleNew,
            0x25 => Self::FireNew,
            0x26 => Self::GameSave,
            0x27 => Self::GameLoad,
            0x28 => Self::PCReset,
            0x29 => Self::Reset,
            0x2A => Self::Sound,
            0x2B => Self::EditNew,
            0x2C => Self::MemoNew,
            0x2D => Self::Terminate,
            0x2E => Self::DoEvent,
            0x2F => Self::ClrRead,
            0x30 => Self::MapImgNew,
            0x31 => Self::WaveNew,
            0x32 => Self::TileNew,
            0x33 => Self::SliderNew,
            0x34 => Self::ScrollbarNew,
            0x35 => Self::GaugeNew,
            0x36 => Self::CGCaption,
            0x37 => Self::MediaPlay,
            0x38 => Self::PrevMenuNew,
            0x39 => Self::PropMotion,
            0x3A => Self::FormatHist,
            0x3B => Self::SaveCabinet,
            0x3C => Self::LoadCabinet,
            0x3D => Self::IFDEF,
            0x3E => Self::IFNDEF,
            0x3F => Self::ENDIF,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::If => "If",
            Self::Elseif => "Elseif",
            Self::Else => "Else",
            Self::Label => "Label",
            Self::Jump => "Jump",
            Self::Call => "Call",
            Self::Exit => "Exit",
            Self::Wait => "Wait",
            Self::BoxNew => "BoxNew",
            Self::ImgNew => "ImgNew",
            Self::MesNew => "MesNew",
            Self::Timer => "Timer",
            Self::Movie => "Movie",
            Self::Flip => "Flip",
            Self::Calc => "Calc",
            Self::VarNew => "VarNew",
            Self::VarDel => "VarDel",
            Self::GetProp => "GetProp",
            Self::SetProp => "SetProp",
            Self::ObjDel => "ObjDel",
            Self::TextIns => "TextIns",
            Self::MovieStop => "MovieStop",
            Self::ClrHist => "ClrHist",
            Self::Cinema => "Cinema",
            Self::Caption => "Caption",
            Self::Menu => "Menu",
            Self::MenuClose => "MenuClose",
            Self::Comment => "Comment",
            Self::TextClr => "TextClr",
            Self::CallHist => "CallHist",
            Self::Button => "Button",
            Self::While => "While",
            Self::WhileInit => "WhileInit",
            Self::WhileLoop => "WhileLoop",
            Self::Break => "Break",
            Self::Continue => "Continue",
            Self::ParticleNew => "ParticleNew",
            Self::FireNew => "FireNew",
            Self::GameSave => "GameSave",
            Self::GameLoad => "GameLoad",
            Self::PCReset => "PCReset",
            Self::Reset => "Reset",
            Self::Sound => "Sound",
            Self::EditNew => "EditNew",
            Self::MemoNew => "MemoNew",
            Self::Terminate => "Terminate",
            Self::DoEvent => "DoEvent",
            Self::ClrRead => "ClrRead",
            Self::MapImgNew => "MapImgNew",
            Self::WaveNew => "WaveNew",
            Self::TileNew => "TileNew",
            Self::SliderNew => "SliderNew",
            Self::ScrollbarNew => "ScrollbarNew",
            Self::GaugeNew => "GaugeNew",
            Self::CGCaption => "CGCaption",
            Self::MediaPlay => "MediaPlay",
            Self::PrevMenuNew => "PrevMenuNew",
            Self::PropMotion => "PropMotion",
            Self::FormatHist => "FormatHist",
            Self::SaveCabinet => "SaveCabinet",
            Self::LoadCabinet => "LoadCabinet",
            Self::IFDEF => "IFDEF",
            Self::IFNDEF => "IFNDEF",
            Self::ENDIF => "ENDIF",
        }
    }
}

// The common binary header is exactly 11 bytes:
// type:u8, indent:u32, mute:u8, not_update:u8, line_no:u32.
#[derive(Debug, Clone)]
pub struct CommandHeader {
    pub type_id: u8,
    pub command_type: CommandType,
    pub indent: u32,
    pub mute: u8,
    pub not_update: u8,
    pub line_no: u32,
}

impl CommandHeader {
    pub fn parse(r: &mut Reader<'_>) -> ParseResult<Self> {
        let type_id = r.read_u8()?;

        let command_type = CommandType::from_byte(type_id).ok_or_else(|| {
            ParseError::InvalidValue(format!(
                "unknown command type 0x{type_id:02X} at header offset 0x{:X}",
                r.position().saturating_sub(1)
            ))
        })?;

        Ok(Self {
            type_id,
            command_type,
            indent: r.read_u32()?,
            mute: r.read_u8()?,
            not_update: r.read_u8()?,
            line_no: r.read_u32()?,
        })
    }
}

#[cfg(test)]
mod stage2_tests {
    use super::*;

    #[test]
    fn command_type_mapping_covers_all_64_values() {
        for value in 0u8..64 {
            let command = CommandType::from_byte(value).unwrap();
            assert_eq!(command as u8, value);
            assert!(!command.name().is_empty());
        }

        assert!(CommandType::from_byte(64).is_none());
        assert!(CommandType::from_byte(255).is_none());
    }

    #[test]
    fn parses_common_command_header() {
        let data = [
            0x04, // Jump
            0x78, 0x56, 0x34, 0x12, // indent
            0x01, // mute
            0x00, // not_update
            0xEF, 0xCD, 0xAB, 0x90, // line_no
        ];

        let mut r = Reader::new(&data);
        let header = CommandHeader::parse(&mut r).unwrap();

        assert_eq!(header.command_type, CommandType::Jump);
        assert_eq!(header.indent, 0x12345678);
        assert_eq!(header.mute, 1);
        assert_eq!(header.not_update, 0);
        assert_eq!(header.line_no, 0x90ABCDEF);
        assert_eq!(r.remaining(), 0);
    }
}

// ============================================================
// Stage 3: Expression parser tests
// ============================================================

#[cfg(test)]
mod expression_tests {
    use super::*;

    #[test]
    fn parses_ope_data_with_integer_operand() {
        let data = [
            0x01, // OpeDataType::To
            0x01, 0x00, 0x00, 0x00, // name length = 1
            b'x', // name
            0x01, 0x00, 0x00, 0x00, // operand count = 1
            0x01, // ParamType::Int
            0x2A, 0x00, 0x00, 0x00, // value = 42
        ];

        let mut r = Reader::new(&data);
        let ope = OpeData::parse(&mut r).unwrap();

        assert_eq!(ope.type_id, 1);
        assert_eq!(ope.name, b"x");
        assert_eq!(ope.func, None);
        assert_eq!(ope.operands.len(), 1);

        assert!(matches!(ope.operands[0].value, ParamValue::Int(42)));

        assert_eq!(r.remaining(), 0);
    }

    #[test]
    fn parses_function_ope_data() {
        let data = [
            0x0B, // Func
            0x00, 0x00, 0x00, 0x00, // empty name
            0x00, 0x00, 0x00, 0x00, // zero operands
            0xAA, // function ID 170
        ];

        let mut r = Reader::new(&data);
        let ope = OpeData::parse(&mut r).unwrap();

        assert_eq!(ope.type_id, 0x0B);
        assert_eq!(ope.func, Some(0xAA));
        assert!(ope.operands.is_empty());
        assert_eq!(r.remaining(), 0);
    }

    #[test]
    fn parses_live_parser() {
        let data = [
            0x01, 0x00, 0x00, 0x00, // one OpeData
            0x01, // To
            0x01, 0x00, 0x00, 0x00, // name length
            b'x', 0x01, 0x00, 0x00, 0x00, // one operand
            0x01, // Int
            0x2A, 0x00, 0x00, 0x00, // 42
        ];

        let mut r = Reader::new(&data);
        let parser = LiveParser::parse(&mut r).unwrap();

        assert_eq!(parser.entries.len(), 1);
        assert_eq!(parser.entries[0].name, b"x");
        assert_eq!(r.remaining(), 0);
    }

    #[test]
    fn unknown_param_type_uses_string_fallback() {
        let data = [
            0xFE, // unknown type
            0x01, 0x00, 0x00, 0x00, // length
            b'z',
        ];

        let mut r = Reader::new(&data);
        let param = Param::parse(&mut r).unwrap();

        assert_eq!(param.type_id, 0xFE);
        assert!(matches!(
            param.value,
            ParamValue::StringBytes(ref bytes) if bytes == b"z"
        ));
        assert_eq!(r.remaining(), 0);
    }
}

// ============================================================
// Stage 4: Complete command body parser
// ============================================================

#[derive(Debug, Clone)]
pub enum CommandFieldValue {
    LiveParser(LiveParser),
    Bytes(Vec<u8>),
    U32(u32),
    U8(u8),
    LiveParserArray(Vec<LiveParser>),
    TpWord(crate::tpword::TpWord),
}

#[derive(Debug, Clone)]
pub struct CommandField {
    pub name: &'static str,
    pub value: CommandFieldValue,
}

#[derive(Debug, Clone)]
pub struct Command {
    pub header: CommandHeader,
    pub fields: Vec<CommandField>,
    // Offsets relative to LsbScript.command_data.
    pub start_offset: usize,
    pub end_offset: usize,
}

fn push_lp(
    fields: &mut Vec<CommandField>,
    name: &'static str,
    r: &mut Reader<'_>,
) -> ParseResult<()> {
    fields.push(CommandField {
        name,
        value: CommandFieldValue::LiveParser(LiveParser::parse(r)?),
    });
    Ok(())
}

fn push_bytes(
    fields: &mut Vec<CommandField>,
    name: &'static str,
    r: &mut Reader<'_>,
) -> ParseResult<()> {
    fields.push(CommandField {
        name,
        value: CommandFieldValue::Bytes(r.read_pascal_bytes()?),
    });
    Ok(())
}

fn push_u32(
    fields: &mut Vec<CommandField>,
    name: &'static str,
    r: &mut Reader<'_>,
) -> ParseResult<()> {
    fields.push(CommandField {
        name,
        value: CommandFieldValue::U32(r.read_u32()?),
    });
    Ok(())
}

fn push_u8(
    fields: &mut Vec<CommandField>,
    name: &'static str,
    r: &mut Reader<'_>,
) -> ParseResult<()> {
    fields.push(CommandField {
        name,
        value: CommandFieldValue::U8(r.read_u8()?),
    });
    Ok(())
}

fn push_lp_array(
    fields: &mut Vec<CommandField>,
    name: &'static str,
    r: &mut Reader<'_>,
) -> ParseResult<()> {
    let count = r.read_u32()? as usize;

    if count > MAX_ITEMS {
        return Err(ParseError::LimitExceeded {
            what: "LiveParser array count",
            value: count,
            limit: MAX_ITEMS,
        });
    }

    let mut values = Vec::with_capacity(count);
    for _ in 0..count {
        values.push(LiveParser::parse(r)?);
    }

    fields.push(CommandField {
        name,
        value: CommandFieldValue::LiveParserArray(values),
    });
    Ok(())
}

fn push_fixed_lp_array(
    fields: &mut Vec<CommandField>,
    name: &'static str,
    count: usize,
    r: &mut Reader<'_>,
) -> ParseResult<()> {
    let mut values = Vec::with_capacity(count);

    for _ in 0..count {
        values.push(LiveParser::parse(r)?);
    }

    fields.push(CommandField {
        name,
        value: CommandFieldValue::LiveParserArray(values),
    });
    Ok(())
}

fn push_components(
    script: &LsbScript,
    type_id: usize,
    fields: &mut Vec<CommandField>,
    r: &mut Reader<'_>,
) -> ParseResult<()> {
    let count = script.component_count(type_id)?;

    if count > MAX_ITEMS {
        return Err(ParseError::LimitExceeded {
            what: "component count",
            value: count,
            limit: MAX_ITEMS,
        });
    }

    let mut values = Vec::with_capacity(count);
    for _ in 0..count {
        values.push(LiveParser::parse(r)?);
    }

    fields.push(CommandField {
        name: "components",
        value: CommandFieldValue::LiveParserArray(values),
    });
    Ok(())
}

fn is_component_command(command_type: CommandType) -> bool {
    matches!(
        command_type,
        CommandType::BoxNew
            | CommandType::ImgNew
            | CommandType::MesNew
            | CommandType::Timer
            | CommandType::Movie
            | CommandType::Cinema
            | CommandType::Caption
            | CommandType::Menu
            | CommandType::Button
            | CommandType::ParticleNew
            | CommandType::FireNew
            | CommandType::Sound
            | CommandType::EditNew
            | CommandType::MemoNew
            | CommandType::MapImgNew
            | CommandType::WaveNew
            | CommandType::TileNew
            | CommandType::SliderNew
            | CommandType::ScrollbarNew
            | CommandType::GaugeNew
            | CommandType::CGCaption
            | CommandType::PrevMenuNew
            | CommandType::SaveCabinet
            | CommandType::LoadCabinet
    )
}

fn parse_command_header(r: &mut Reader<'_>) -> ParseResult<CommandHeader> {
    let type_id = r.read_u8()?;

    let command_type = CommandType::from_byte(type_id).ok_or_else(|| {
        ParseError::InvalidValue(format!(
            "unknown command type 0x{type_id:02X} at command offset"
        ))
    })?;

    let indent = r.read_u32()?;
    let mute = r.read_u8()?;
    let not_update = r.read_u8()?;
    let line_no = r.read_u32()?;

    Ok(CommandHeader {
        type_id,
        command_type,
        indent,
        mute,
        not_update,
        line_no,
    })
}

fn parse_command_fields(
    script: &LsbScript,
    command_type: CommandType,
    fields: &mut Vec<CommandField>,
    r: &mut Reader<'_>,
) -> ParseResult<()> {
    // BaseComponentCommand fields come first, including for
    // SaveCabinet and LoadCabinet.
    if is_component_command(command_type) {
        push_components(script, command_type as usize, fields, r)?;
    }

    match command_type {
        // If-derived commands.
        CommandType::If
        | CommandType::Elseif
        | CommandType::Exit
        | CommandType::Calc
        | CommandType::WhileInit => {
            push_lp(fields, "Calc", r)?;
        }

        CommandType::Else
        | CommandType::ClrHist
        | CommandType::Terminate
        | CommandType::DoEvent
        | CommandType::ClrRead
        | CommandType::IFDEF
        | CommandType::IFNDEF
        | CommandType::ENDIF => {}

        CommandType::Label | CommandType::Comment => {
            push_bytes(fields, "Name", r)?;
        }

        CommandType::Jump => {
            push_bytes(fields, "Page", r)?;
            push_u32(fields, "Label", r)?;
            push_lp(fields, "Calc", r)?;
        }

        CommandType::Call => {
            push_bytes(fields, "Page", r)?;
            push_u32(fields, "Label", r)?;
            push_bytes(fields, "Result", r)?;
            push_lp(fields, "Calc", r)?;
            push_lp_array(fields, "Params", r)?;
        }

        CommandType::Wait => {
            push_lp(fields, "Calc", r)?;
            push_lp(fields, "Time", r)?;

            if script.version > 106 {
                push_lp(fields, "StopEvent", r)?;
            }
        }

        CommandType::Flip => {
            push_lp(fields, "Wipe", r)?;
            push_lp(fields, "Time", r)?;
            push_lp(fields, "Reverse", r)?;
            push_lp(fields, "Act", r)?;
            push_lp_array(fields, "Targets", r)?;
            push_lp(fields, "Delete", r)?;
            push_fixed_lp_array(fields, "Param", 2, r)?;

            if script.version > 100 {
                push_lp(fields, "Source", r)?;
            }

            if script.version > 106 {
                push_lp(fields, "StopEvent", r)?;
            }

            if script.version > 116 {
                push_lp(fields, "DifferenceOnly", r)?;
            }
        }

        CommandType::VarNew => {
            push_bytes(fields, "Name", r)?;
            push_u8(fields, "Type", r)?;
            push_lp(fields, "InitVal", r)?;
            push_u8(fields, "Scope", r)?;
        }

        CommandType::VarDel => {
            push_bytes(fields, "Name", r)?;
        }

        CommandType::GetProp => {
            push_lp(fields, "ObjName", r)?;
            push_lp(fields, "ObjProp", r)?;
            push_bytes(fields, "VarName", r)?;
        }

        CommandType::SetProp => {
            push_lp(fields, "ObjName", r)?;
            push_lp(fields, "ObjProp", r)?;
            push_lp(fields, "Value", r)?;
        }

        CommandType::ObjDel => {
            push_lp(fields, "Name", r)?;
        }

        CommandType::TextIns => {
            let len = r.read_u32()? as usize;

            if len > MAX_STRING {
                return Err(ParseError::LimitExceeded {
                    what: "TpWord payload length",
                    value: len,
                    limit: MAX_STRING,
                });
            }

            let payload = r.read_bytes(len)?;
            let tpword = crate::tpword::TpWord::parse(payload)?;

            fields.push(CommandField {
                name: "Text",
                value: CommandFieldValue::TpWord(tpword),
            });

            push_lp(fields, "Target", r)?;
            push_lp(fields, "Hist", r)?;
            push_lp(fields, "Wait", r)?;

            if script.version > 106 {
                push_lp(fields, "StopEvent", r)?;
            }
        }

        CommandType::MovieStop => {
            push_lp(fields, "Target", r)?;
            push_lp(fields, "Time", r)?;
            push_lp(fields, "Wait", r)?;

            if script.version > 106 {
                push_lp(fields, "StopEvent", r)?;
            }
        }

        CommandType::MenuClose | CommandType::TextClr | CommandType::MediaPlay => {
            push_lp(fields, "Target", r)?;
        }

        CommandType::CallHist => {
            push_lp(fields, "Target", r)?;
            push_lp(fields, "Index", r)?;
            push_lp(fields, "Count", r)?;
            push_lp(fields, "CutBreak", r)?;

            if script.version > 110 {
                push_lp(fields, "FormatName", r)?;
            }
        }

        CommandType::While => {
            push_lp(fields, "Calc", r)?;
            push_u32(fields, "End", r)?;
        }

        CommandType::WhileLoop => {
            push_lp(fields, "Calc", r)?;
            push_u32(fields, "Start", r)?;
        }

        CommandType::Break => {
            push_lp(fields, "Calc", r)?;
            push_u32(fields, "End", r)?;
        }

        CommandType::Continue => {
            push_lp(fields, "Calc", r)?;
            push_u32(fields, "Start", r)?;
        }

        CommandType::GameSave => {
            push_lp(fields, "No", r)?;
            push_bytes(fields, "Page", r)?;

            if script.version > 104 {
                push_u32(fields, "Label", r)?;
            }

            push_lp(fields, "Caption", r)?;
        }

        CommandType::GameLoad => {
            push_lp(fields, "No", r)?;
        }

        CommandType::PCReset | CommandType::Reset => {
            push_bytes(fields, "Page", r)?;
            push_u32(fields, "Label", r)?;
            push_u8(fields, "AllClear", r)?;
        }

        CommandType::PropMotion => {
            push_lp(fields, "Name", r)?;
            push_lp(fields, "ObjName", r)?;
            push_lp(fields, "ObjProp", r)?;
            push_lp(fields, "Value", r)?;
            push_lp(fields, "Time", r)?;
            push_lp(fields, "MoveType", r)?;

            if script.version > 107 {
                push_lp(fields, "Paused", r)?;
            }
        }

        CommandType::FormatHist => {
            push_lp(fields, "Name", r)?;

            if script.version > 110 {
                push_lp(fields, "Target", r)?;
            }
        }

        CommandType::SaveCabinet | CommandType::LoadCabinet => {
            push_lp(fields, "Act", r)?;
            push_lp_array(fields, "Targets", r)?;
        }

        // Component-only commands have no additional fields.
        CommandType::BoxNew
        | CommandType::ImgNew
        | CommandType::MesNew
        | CommandType::Timer
        | CommandType::Movie
        | CommandType::Cinema
        | CommandType::Caption
        | CommandType::Menu
        | CommandType::Button
        | CommandType::ParticleNew
        | CommandType::FireNew
        | CommandType::Sound
        | CommandType::EditNew
        | CommandType::MemoNew
        | CommandType::MapImgNew
        | CommandType::WaveNew
        | CommandType::TileNew
        | CommandType::SliderNew
        | CommandType::ScrollbarNew
        | CommandType::GaugeNew
        | CommandType::CGCaption
        | CommandType::PrevMenuNew => {}
    }

    Ok(())
}

impl LsbScript {
    pub fn parse_commands(&self) -> ParseResult<Vec<Command>> {
        let count = self.commands_count as usize;

        if count > MAX_ITEMS {
            return Err(ParseError::LimitExceeded {
                what: "command count",
                value: count,
                limit: MAX_ITEMS,
            });
        }

        let mut r = Reader::new(&self.command_data);
        let mut commands = Vec::with_capacity(count);

        for index in 0..count {
            let start_offset = r.position();

            let header = parse_command_header(&mut r).map_err(|e| {
                ParseError::InvalidValue(format!(
                    "command {index} header at 0x{start_offset:X}: {e}"
                ))
            })?;

            let mut fields = Vec::new();

            parse_command_fields(self, header.command_type, &mut fields, &mut r).map_err(|e| {
                ParseError::InvalidValue(format!(
                    "command {index} ({:?}) body at 0x{:X}: {e}",
                    header.command_type,
                    r.position()
                ))
            })?;

            commands.push(Command {
                header,
                fields,
                start_offset,
                end_offset: r.position(),
            });
        }

        if !r.is_empty() {
            return Err(ParseError::InvalidValue(format!(
                "{} trailing bytes after {} commands (offset 0x{:X})",
                r.remaining(),
                count,
                r.position()
            )));
        }

        Ok(commands)
    }
}
