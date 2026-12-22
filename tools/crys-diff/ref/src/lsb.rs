//! Compiled LiveMaker chart (`*.lsb`, `TLiveCommandList`) reader.
//!
//! Layout source: pylivemaker `lsb/lmscript.py`, `lsb/command.py`,
//! `lsb/core.py` (commit
//! ceeb12911c571fe6da77107bb0eaf7eb29594612), which records the RE of the
//! Delphi `TCom*` serializers. Profiles are the LSB versions 103..=117
//! (LiveMaker 2: 103..=116, LiveMaker 3: 117). Version gates are kept exactly
//! as the reference states them (`> 0x64`, `> 0x6A`, ...).
use crate::tpword::TpWord;
use anyhow::{bail, ensure, Context, Result};

pub const MIN_VERSION: u32 = 103;
pub const MAX_VERSION: u32 = 117;
/// Command types `0x00..=0x3F`.
pub const COMMAND_TYPES: usize = 0x40;
/// Hard bounds for untrusted script data.
const MAX_COMMANDS: usize = 1 << 20;
const MAX_STRING: usize = 16 << 20;
const MAX_LIST: usize = 1 << 16;

/// Little-endian reader over one script buffer.
pub struct Reader<'a> {
    pub data: &'a [u8],
    pub at: usize,
}
impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }
    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(n).context("LiveMaker read overflow")?;
        let out = self.data.get(self.at..end).with_context(|| format!("LiveMaker data truncated at {:#x}", self.at))?;
        self.at = end;
        Ok(out)
    }
    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    pub fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into()?))
    }
    pub fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into()?))
    }
    pub fn i32(&mut self) -> Result<i32> {
        Ok(self.u32()? as i32)
    }
    pub fn count(&mut self, limit: usize) -> Result<usize> {
        let n = self.u32()? as usize;
        ensure!(n <= limit, "LiveMaker list length {n} exceeds {limit}");
        Ok(n)
    }
    /// `u32` length-prefixed CP932 string (Delphi `AnsiString` stream).
    pub fn string(&mut self) -> Result<String> {
        let n = self.count(MAX_STRING)?;
        cp932(self.take(n)?)
    }
    /// 80-bit x87 extended (`TParamFloat`), returned as `f64`.
    pub fn extended(&mut self) -> Result<f64> {
        let b = self.take(10)?;
        Ok(extended_to_f64(b.try_into()?))
    }
}

pub fn cp932(bytes: &[u8]) -> Result<String> {
    let (text, _, errors) = encoding_rs::SHIFT_JIS.decode(bytes);
    ensure!(!errors, "LiveMaker string is not valid CP932");
    Ok(text.into_owned())
}

pub fn extended_to_f64(b: [u8; 10]) -> f64 {
    let mantissa = u64::from_le_bytes(b[0..8].try_into().unwrap());
    let se = u16::from_le_bytes([b[8], b[9]]);
    let sign = if se & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from(se & 0x7FFF);
    if exp == 0 && mantissa == 0 {
        return 0.0 * sign;
    }
    if exp == 0x7FFF {
        return if mantissa << 1 == 0 { sign * f64::INFINITY } else { f64::NAN };
    }
    // Explicit integer bit: value = mantissa / 2^63 * 2^(exp - 16383).
    sign * (mantissa as f64) * 2f64.powi(exp - 16383 - 63)
}

/// `TParam` value (`ParamType`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Param {
    /// 0: variable reference (also `____` temporaries of one parser).
    Var(String),
    Int(i32),
    Float(f64),
    Flag(u8),
    Str(String),
}
impl Param {
    fn read(r: &mut Reader) -> Result<Self> {
        Ok(match r.u8()? {
            0 => Self::Var(r.string()?),
            1 => Self::Int(r.i32()?),
            2 => Self::Float(r.extended()?),
            3 => Self::Flag(r.u8()?),
            4 => Self::Str(r.string()?),
            other => bail!("LiveMaker parameter type {other}"),
        })
    }
}

/// `TOpeData` operator (`OpeDataType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum Op {
    None = 0x00,
    To = 0x01,
    Plus = 0x02,
    Minus = 0x03,
    Mul = 0x04,
    Div = 0x05,
    Mod = 0x06,
    Or = 0x07,
    And = 0x08,
    Xor = 0x09,
    DimTo = 0x0A,
    Func = 0x0B,
    Equal = 0x0C,
    Big = 0x0D,
    Small = 0x0E,
    EBig = 0x0F,
    ESmall = 0x10,
    ShiftL = 0x11,
    ShiftR = 0x12,
    ComboStr = 0x13,
    NEqual = 0x14,
}
impl Op {
    pub fn from_u8(v: u8) -> Result<Self> {
        use Op::*;
        Ok(match v {
            0x00 => None,
            0x01 => To,
            0x02 => Plus,
            0x03 => Minus,
            0x04 => Mul,
            0x05 => Div,
            0x06 => Mod,
            0x07 => Or,
            0x08 => And,
            0x09 => Xor,
            0x0A => DimTo,
            0x0B => Func,
            0x0C => Equal,
            0x0D => Big,
            0x0E => Small,
            0x0F => EBig,
            0x10 => ESmall,
            0x11 => ShiftL,
            0x12 => ShiftR,
            0x13 => ComboStr,
            0x14 => NEqual,
            other => bail!("LiveMaker operator {other:#x}"),
        })
    }
}

/// One `TOpeData`: `name = op(operands)`, or `name = func(operands)`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct OpeData {
    pub op: Op,
    pub name: String,
    pub func: Option<u8>,
    pub operands: Vec<Param>,
}

/// `TLiveParser`: a list of three-address entries; the last is normally the
/// `To` that stores the result (`____arg` for a value-only expression).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Expr {
    pub entries: Vec<OpeData>,
}
impl Expr {
    pub fn read(r: &mut Reader) -> Result<Self> {
        let n = r.count(MAX_LIST)?;
        let mut entries = Vec::with_capacity(n);
        for _ in 0..n {
            let op = Op::from_u8(r.u8()?)?;
            let name = r.string()?;
            let count = r.count(MAX_LIST)?;
            let func = if op == Op::Func { Some(r.u8()?) } else { None };
            let operands = (0..count).map(|_| Param::read(r)).collect::<Result<_>>()?;
            entries.push(OpeData { op, name, func, operands });
        }
        Ok(Self { entries })
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    fn list(r: &mut Reader) -> Result<Vec<Self>> {
        let n = r.count(MAX_LIST)?;
        (0..n).map(|_| Self::read(r)).collect()
    }
}

/// `Page` + label (command index in the target page; 0 is its start).
#[derive(Clone, Debug, PartialEq)]
pub struct LabelRef {
    pub page: String,
    pub label: u32,
}
impl LabelRef {
    fn read(r: &mut Reader) -> Result<Self> {
        Ok(Self { page: r.string()?, label: r.u32()? })
    }
}

/// `CommandType` 0x00..=0x3F.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum Kind {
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
    PcReset = 0x28,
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
    CgCaption = 0x36,
    MediaPlay = 0x37,
    PrevMenuNew = 0x38,
    PropMotion = 0x39,
    FormatHist = 0x3A,
    SaveCabinet = 0x3B,
    LoadCabinet = 0x3C,
    IfDef = 0x3D,
    IfNDef = 0x3E,
    EndIf = 0x3F,
}
pub const KINDS: [Kind; COMMAND_TYPES] = {
    use Kind::*;
    [
        If, Elseif, Else, Label, Jump, Call, Exit, Wait, BoxNew, ImgNew, MesNew, Timer, Movie, Flip, Calc, VarNew,
        VarDel, GetProp, SetProp, ObjDel, TextIns, MovieStop, ClrHist, Cinema, Caption, Menu, MenuClose, Comment,
        TextClr, CallHist, Button, While, WhileInit, WhileLoop, Break, Continue, ParticleNew, FireNew, GameSave,
        GameLoad, PcReset, Reset, Sound, EditNew, MemoNew, Terminate, DoEvent, ClrRead, MapImgNew, WaveNew, TileNew,
        SliderNew, ScrollbarNew, GaugeNew, CgCaption, MediaPlay, PrevMenuNew, PropMotion, FormatHist, SaveCabinet,
        LoadCabinet, IfDef, IfNDef, EndIf,
    ]
};
impl Kind {
    pub fn from_u8(v: u8) -> Result<Self> {
        KINDS.get(v as usize).copied().with_context(|| format!("LiveMaker command type {v:#x}"))
    }
    /// Component commands take one expression per enabled property flag.
    pub fn is_component(self) -> bool {
        use Kind::*;
        matches!(
            self,
            BoxNew | ImgNew | MesNew | Timer | Movie | Cinema | Caption | Menu | Button | ParticleNew | FireNew
                | Sound | EditNew | MemoNew | MapImgNew | WaveNew | TileNew | SliderNew | ScrollbarNew | GaugeNew
                | CgCaption | PrevMenuNew | SaveCabinet | LoadCabinet
        )
    }
    pub fn name(self) -> &'static str {
        NAMES[self as usize]
    }
}
pub const NAMES: [&str; COMMAND_TYPES] = [
    "If", "Elseif", "Else", "Label", "Jump", "Call", "Exit", "Wait", "BoxNew", "ImgNew", "MesNew", "Timer", "Movie",
    "Flip", "Calc", "VarNew", "VarDel", "GetProp", "SetProp", "ObjDel", "TextIns", "MovieStop", "ClrHist", "Cinema",
    "Caption", "Menu", "MenuClose", "Comment", "TextClr", "CallHist", "Button", "While", "WhileInit", "WhileLoop",
    "Break", "Continue", "ParticleNew", "FireNew", "GameSave", "GameLoad", "PCReset", "Reset", "Sound", "EditNew",
    "MemoNew", "Terminate", "DoEvent", "ClrRead", "MapImgNew", "WaveNew", "TileNew", "SliderNew", "ScrollbarNew",
    "GaugeNew", "CGCaption", "MediaPlay", "PrevMenuNew", "PropMotion", "FormatHist", "SaveCabinet", "LoadCabinet",
    "IFDEF", "IFNDEF", "ENDIF",
];

/// Command operands, one variant per serialized layout.
#[derive(Clone, Debug, PartialEq)]
pub enum Args {
    /// Else, ClrHist, Terminate, DoEvent, ClrRead, IFDEF, IFNDEF, ENDIF.
    None,
    /// If, Elseif, Calc, Exit, WhileInit.
    Calc(Expr),
    /// Label, Comment.
    Name(String),
    Jump { page: LabelRef, calc: Expr },
    Call { page: LabelRef, result: String, calc: Expr, params: Vec<Expr> },
    Wait { calc: Expr, time: Expr, stop: Option<Expr> },
    /// `(0-based property index, expression)`.
    Component(Vec<(u8, Expr)>),
    Flip {
        wipe: Expr,
        time: Expr,
        reverse: Expr,
        act: Expr,
        targets: Vec<Expr>,
        delete: Expr,
        param: [Expr; 2],
        source: Option<Expr>,
        stop: Option<Expr>,
        difference: Option<Expr>,
    },
    VarNew { name: String, ty: u8, init: Expr, scope: u8 },
    VarDel { name: String },
    GetProp { obj: Expr, prop: Expr, var: String },
    SetProp { obj: Expr, prop: Expr, value: Expr },
    /// ObjDel, MenuClose, TextClr, MediaPlay.
    Target(Expr),
    TextIns { text: Box<TpWord>, target: Expr, hist: Expr, wait: Expr, stop: Option<Expr> },
    MovieStop { target: Expr, time: Expr, wait: Expr, stop: Option<Expr> },
    CallHist { target: Expr, index: Expr, count: Expr, cut_break: Expr, format: Option<Expr> },
    While { calc: Expr, end: u32 },
    WhileLoop { calc: Expr, start: u32 },
    Break { calc: Expr, end: u32 },
    Continue { calc: Expr, start: u32 },
    GameSave { no: Expr, page: String, label: Option<u32>, caption: Expr },
    GameLoad { no: Expr },
    PcReset { page: LabelRef, all_clear: u8 },
    PropMotion { name: Expr, obj: Expr, prop: Expr, value: Expr, time: Expr, move_type: Expr, paused: Option<Expr> },
    FormatHist { name: Expr, target: Option<Expr> },
    Cabinet { components: Vec<(u8, Expr)>, act: Expr, targets: Vec<Expr> },
}

impl Args {
pub fn expressions(&self) -> Vec<&Expr> {
    match self {
        Args::None | Args::Name(_) | Args::VarDel { .. } => vec![],
        Args::Calc(e) | Args::Target(e) | Args::GameLoad { no: e } => vec![e],
        Args::Jump { calc, .. } => vec![calc],
        Args::Call { calc, params, .. } => std::iter::once(calc).chain(params).collect(),
        Args::Wait { calc, time, stop } => [Some(calc), Some(time), stop.as_ref()].into_iter().flatten().collect(),
        Args::Component(c) => c.iter().map(|(_, e)| e).collect(),
        Args::Flip { wipe, time, reverse, act, targets, delete, param, source, stop, difference } => {
            let mut v = vec![wipe, time, reverse, act, delete, &param[0], &param[1]];
            v.extend(targets);
            v.extend([source, stop, difference].into_iter().flatten());
            v
        }
        Args::VarNew { init, .. } => vec![init],
        Args::GetProp { obj, prop, .. } => vec![obj, prop],
        Args::SetProp { obj, prop, value } => vec![obj, prop, value],
        Args::TextIns { text,target, hist, wait, stop } => {
            let parsers=[Some(target),Some(hist),Some(wait),stop.as_ref()].into_iter().flatten();
            parsers.chain(text.body.iter().filter_map(|wd|if let crate::tpword::Wd::Var{name:crate::tpword::VarName::Expr(e),..}=wd{Some(e)}else{None})).collect()
        }
        Args::MovieStop { target, time, wait, stop } => [Some(target), Some(time), Some(wait), stop.as_ref()].into_iter().flatten().collect(),
        Args::CallHist { target, index, count, cut_break, format } => [Some(target), Some(index), Some(count), Some(cut_break), format.as_ref()].into_iter().flatten().collect(),
        Args::While { calc, .. } | Args::WhileLoop { calc, .. } | Args::Break { calc, .. } | Args::Continue { calc, .. } => vec![calc],
        Args::GameSave { no, caption, .. } => vec![no, caption],
        Args::PcReset { .. } => vec![],
        Args::PropMotion { name, obj, prop, value, time, move_type, paused } => {
            [Some(name), Some(obj), Some(prop), Some(value), Some(time), Some(move_type), paused.as_ref()].into_iter().flatten().collect()
        }
        Args::FormatHist { name, target } => [Some(name), target.as_ref()].into_iter().flatten().collect(),
        Args::Cabinet { components, act, targets } => components.iter().map(|(_, e)| e).chain([act]).chain(targets).collect(),
    }
}
}

#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub kind: Kind,
    pub indent: u32,
    pub mute: bool,
    pub not_update: bool,
    pub line_no: u32,
    pub args: Args,
}

/// One compiled chart.
#[derive(Clone, Debug)]
pub struct Script {
    pub version: u32,
    pub flags: u8,
    /// Per command type: enabled 0-based property indices in stream order.
    pub component_props: Vec<Vec<u8>>,
    pub commands: Vec<Command>,
}

impl Script {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut r = Reader::new(data);
        let version = r.u32()?;
        ensure!(
            (MIN_VERSION..=MAX_VERSION).contains(&version),
            "LSB version {version} is not a supported profile ({MIN_VERSION}..={MAX_VERSION})"
        );
        let flags = r.u8()?;
        let type_count = r.count(256)?;
        let stream = r.count(64)?;
        let mut component_props = Vec::with_capacity(type_count);
        for _ in 0..type_count {
            let bits = r.take(stream)?;
            let mut props = Vec::new();
            for (byte_index, byte) in bits.iter().enumerate() {
                for bit in 0..8 {
                    if byte & (1 << bit) != 0 {
                        let index = byte_index * 8 + bit;
                        ensure!(index < 0xAD, "LiveMaker property flag index {index}");
                        props.push(index as u8);
                    }
                }
            }
            component_props.push(props);
        }
        let count = r.count(MAX_COMMANDS)?;
        let mut commands = Vec::with_capacity(count.min(4096));
        for i in 0..count {
            let at = r.at;
            let command = read_command(&mut r, version, &component_props)
                .with_context(|| format!("LSB command #{i} at byte {at:#x}"))?;
            commands.push(command);
        }
        ensure!(r.at == data.len(), "LSB has {} trailing bytes", data.len() - r.at);
        Ok(Self { version, flags, component_props, commands })
    }
}

fn components(r: &mut Reader, kind: Kind, props: &[Vec<u8>]) -> Result<Vec<(u8, Expr)>> {
    let enabled = props
        .get(kind as usize)
        .with_context(|| format!("LSB has no property flags for {}", kind.name()))?;
    enabled.iter().map(|p| Ok((*p, Expr::read(r)?))).collect()
}

fn read_command(r: &mut Reader, version: u32, props: &[Vec<u8>]) -> Result<Command> {
    let kind = Kind::from_u8(r.u8()?)?;
    let indent = r.u32()?;
    let mute = r.u8()? != 0;
    let not_update = r.u8()? != 0;
    let line_no = r.u32()?;
    let after = |r: &mut Reader, gate: u32| -> Result<Option<Expr>> {
        if version > gate { Ok(Some(Expr::read(r)?)) } else { Ok(None) }
    };
    use Kind::*;
    let args = match kind {
        Else | ClrHist | Terminate | DoEvent | ClrRead | IfDef | IfNDef | EndIf => Args::None,
        If | Elseif | Calc | Exit | WhileInit => Args::Calc(Expr::read(r)?),
        Label | Comment => Args::Name(r.string()?),
        Jump => Args::Jump { page: LabelRef::read(r)?, calc: Expr::read(r)? },
        Call => Args::Call {
            page: LabelRef::read(r)?,
            result: r.string()?,
            calc: Expr::read(r)?,
            params: Expr::list(r)?,
        },
        Wait => Args::Wait { calc: Expr::read(r)?, time: Expr::read(r)?, stop: after(r, 0x6A)? },
        Flip => {
            let wipe = Expr::read(r)?;
            let time = Expr::read(r)?;
            let reverse = Expr::read(r)?;
            let act = Expr::read(r)?;
            let targets = Expr::list(r)?;
            let delete = Expr::read(r)?;
            let param = [Expr::read(r)?, Expr::read(r)?];
            Args::Flip {
                wipe,
                time,
                reverse,
                act,
                targets,
                delete,
                param,
                source: after(r, 0x64)?,
                stop: after(r, 0x6A)?,
                difference: after(r, 0x74)?,
            }
        }
        VarNew => Args::VarNew { name: r.string()?, ty: r.u8()?, init: Expr::read(r)?, scope: r.u8()? },
        VarDel => Args::VarDel { name: r.string()? },
        GetProp => Args::GetProp { obj: Expr::read(r)?, prop: Expr::read(r)?, var: r.string()? },
        SetProp => Args::SetProp { obj: Expr::read(r)?, prop: Expr::read(r)?, value: Expr::read(r)? },
        ObjDel | MenuClose | TextClr | MediaPlay => Args::Target(Expr::read(r)?),
        TextIns => {
            let n = r.count(MAX_STRING)?;
            let text = TpWord::parse(r.take(n)?)?;
            Args::TextIns {
                text: Box::new(text),
                target: Expr::read(r)?,
                hist: Expr::read(r)?,
                wait: Expr::read(r)?,
                stop: after(r, 0x6A)?,
            }
        }
        MovieStop => Args::MovieStop {
            target: Expr::read(r)?,
            time: Expr::read(r)?,
            wait: Expr::read(r)?,
            stop: after(r, 0x6A)?,
        },
        CallHist => Args::CallHist {
            target: Expr::read(r)?,
            index: Expr::read(r)?,
            count: Expr::read(r)?,
            cut_break: Expr::read(r)?,
            format: after(r, 0x6E)?,
        },
        While => Args::While { calc: Expr::read(r)?, end: r.u32()? },
        WhileLoop => Args::WhileLoop { calc: Expr::read(r)?, start: r.u32()? },
        Break => Args::Break { calc: Expr::read(r)?, end: r.u32()? },
        Continue => Args::Continue { calc: Expr::read(r)?, start: r.u32()? },
        GameSave => Args::GameSave {
            no: Expr::read(r)?,
            page: r.string()?,
            label: if version > 0x68 { Some(r.u32()?) } else { None },
            caption: Expr::read(r)?,
        },
        GameLoad => Args::GameLoad { no: Expr::read(r)? },
        PcReset | Reset => Args::PcReset { page: LabelRef::read(r)?, all_clear: r.u8()? },
        PropMotion => Args::PropMotion {
            name: Expr::read(r)?,
            obj: Expr::read(r)?,
            prop: Expr::read(r)?,
            value: Expr::read(r)?,
            time: Expr::read(r)?,
            move_type: Expr::read(r)?,
            paused: after(r, 0x6B)?,
        },
        FormatHist => Args::FormatHist { name: Expr::read(r)?, target: after(r, 0x6E)? },
        SaveCabinet | LoadCabinet => Args::Cabinet {
            components: components(r, kind, props)?,
            act: Expr::read(r)?,
            targets: Expr::list(r)?,
        },
        _ => {
            ensure!(kind.is_component(), "LSB command {} has no reader", kind.name());
            Args::Component(components(r, kind, props)?)
        }
    };
    Ok(Command { kind, indent, mute, not_update, line_no, args })
}

/// `LMProject` (`*.lpb`): project name, first and exit charts, system values.
#[derive(Clone, Debug)]
pub struct Project {
    pub version: u32,
    pub name: String,
    /// First `(i32, i32)` pair after the name: the game screen size
    /// (1280×720 in 102 Processing; pylivemaker leaves it unnamed).
    pub screen: [i32; 2],
    /// Second pair (1024×768 in 102 Processing); meaning not recovered.
    pub second_size: [i32; 2],
    pub init_lsb: String,
    pub exit_lsb: Option<String>,
    pub project_dir: String,
    pub audio_formats: Option<String>,
    pub insert_disk_prompt: String,
    pub exit_prompt: String,
    pub system_settings: Vec<(String, Param)>,
}
impl Project {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut r = Reader::new(data);
        let version = r.u32()?;
        ensure!((MIN_VERSION..=MAX_VERSION).contains(&version), "LPB version {version} is not a supported profile");
        let name = r.string()?;
        let screen = [r.i32()?, r.i32()?];
        let second_size = [r.i32()?, r.i32()?];
        let init_lsb = r.string()?;
        let exit_lsb = if version > 0x6D { Some(r.string()?) } else { None };
        let project_dir = r.string()?;
        r.u32()?;
        r.u8()?;
        if version >= 0x6A {
            r.u8()?;
        }
        let audio_formats = if version >= 0x6D { Some(r.string()?) } else { None };
        for gate in [0x71, 0x72, 0x74] {
            if version >= gate {
                r.u8()?;
            }
        }
        let insert_disk_prompt = r.string()?;
        let exit_prompt = r.string()?;
        let n = r.count(MAX_LIST)?;
        let mut system_settings = Vec::with_capacity(n);
        for _ in 0..n {
            let ty = r.u8()?;
            let name = r.string()?;
            let value = match ty {
                1 => Param::Int(r.i32()?),
                2 => Param::Float(r.extended()?),
                3 => Param::Flag(r.u8()?),
                4 => Param::Str(r.string()?),
                other => bail!("LPB setting {name} has value type {other}"),
            };
            system_settings.push((name, value));
        }
        Ok(Self { version, name, screen, second_size, init_lsb, exit_lsb, project_dir, audio_formats, insert_disk_prompt, exit_prompt, system_settings })
    }
}

#[cfg(test)]
pub(crate) mod build {
    //! Test-only LSB writer mirroring the reader layout.
    use super::*;
    pub fn s(out: &mut Vec<u8>, text: &str) {
        let b = encoding_rs::SHIFT_JIS.encode(text).0;
        out.extend((b.len() as u32).to_le_bytes());
        out.extend(b.as_ref());
    }
    pub fn param(out: &mut Vec<u8>, p: &Param) {
        match p {
            Param::Var(v) => {
                out.push(0);
                s(out, v)
            }
            Param::Int(v) => {
                out.push(1);
                out.extend(v.to_le_bytes())
            }
            Param::Float(_) => unimplemented!(),
            Param::Flag(v) => {
                out.push(3);
                out.push(*v)
            }
            Param::Str(v) => {
                out.push(4);
                s(out, v)
            }
        }
    }
    pub fn expr(out: &mut Vec<u8>, e: &Expr) {
        out.extend((e.entries.len() as u32).to_le_bytes());
        for d in &e.entries {
            out.push(d.op as u8);
            s(out, &d.name);
            out.extend((d.operands.len() as u32).to_le_bytes());
            if let Some(f) = d.func {
                out.push(f);
            }
            for p in &d.operands {
                param(out, p);
            }
        }
    }
    /// `name = value` / `____arg = value` single-entry expression.
    pub fn to(name: &str, p: Param) -> Expr {
        Expr { entries: vec![OpeData { op: Op::To, name: name.into(), func: None, operands: vec![p] }] }
    }
    pub fn header(out: &mut Vec<u8>, props: &[(Kind, &[u8])]) {
        out.extend(117u32.to_le_bytes());
        out.push(0);
        out.extend((COMMAND_TYPES as u32).to_le_bytes());
        out.extend(32u32.to_le_bytes());
        for k in KINDS {
            let mut bits = [0u8; 32];
            if let Some((_, list)) = props.iter().find(|(kind, _)| *kind == k) {
                for p in list.iter() {
                    let i = *p as usize;
                    bits[i / 8] |= 1 << (i % 8);
                }
            }
            out.extend(bits);
        }
    }
    pub fn command(out: &mut Vec<u8>, kind: Kind, indent: u32, line: u32) {
        out.push(kind as u8);
        out.extend(indent.to_le_bytes());
        out.push(0);
        out.push(0);
        out.extend(line.to_le_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::build::*;
    use super::*;

    #[test]
    fn extended_float_decodes() {
        // 1.5 = 0x3FFF exponent, mantissa 0xC000..
        let mut b = [0u8; 10];
        b[0..8].copy_from_slice(&0xC000_0000_0000_0000u64.to_le_bytes());
        b[8..10].copy_from_slice(&0x3FFFu16.to_le_bytes());
        assert_eq!(extended_to_f64(b), 1.5);
        b[9] |= 0x80;
        assert_eq!(extended_to_f64(b), -1.5);
    }

    #[test]
    fn parses_control_and_component_commands() {
        let mut out = Vec::new();
        header(&mut out, &[(Kind::ImgNew, &[0, 2, 3])]);
        out.extend(4u32.to_le_bytes());
        command(&mut out, Kind::Label, 0, 1);
        s(&mut out, "start");
        command(&mut out, Kind::Calc, 0, 2);
        expr(&mut out, &to("x", Param::Int(5)));
        command(&mut out, Kind::ImgNew, 0, 3);
        expr(&mut out, &to("____arg", Param::Str("bg".into())));
        expr(&mut out, &to("____arg", Param::Str("bg.gal".into())));
        expr(&mut out, &to("____arg", Param::Int(10)));
        command(&mut out, Kind::Jump, 0, 4);
        s(&mut out, "00000002.lsb");
        out.extend(0u32.to_le_bytes());
        expr(&mut out, &Expr::default());
        let script = Script::parse(&out).unwrap();
        assert_eq!(script.commands.len(), 4);
        assert_eq!(script.component_props[Kind::ImgNew as usize], vec![0, 2, 3]);
        match &script.commands[2].args {
            Args::Component(c) => assert_eq!(c.iter().map(|(p, _)| *p).collect::<Vec<_>>(), vec![0, 2, 3]),
            other => panic!("{other:?}"),
        }
        assert!(matches!(&script.commands[3].args, Args::Jump { page, .. } if page.page == "00000002.lsb"));
    }

    #[test]
    fn rejects_unknown_versions_and_trailing_bytes() {
        let mut out = Vec::new();
        header(&mut out, &[]);
        out[0..4].copy_from_slice(&118u32.to_le_bytes());
        out.extend(0u32.to_le_bytes());
        assert!(Script::parse(&out).is_err());
        out[0..4].copy_from_slice(&117u32.to_le_bytes());
        assert!(Script::parse(&out).is_ok());
        out.push(0);
        assert!(Script::parse(&out).is_err());
    }
}

impl std::fmt::Display for Param {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Param::Var(v) => write!(f, "{v}"),
            Param::Int(v) => write!(f, "{v}"),
            Param::Float(v) => write!(f, "{v}"),
            Param::Flag(v) => write!(f, "{}", if *v != 0 { "TRUE" } else { "FALSE" }),
            Param::Str(s) => write!(f, "{s:?}"),
        }
    }
}

/// Infix rendering with `____` temporaries substituted (diagnostics only).
impl std::fmt::Display for Expr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use std::collections::BTreeMap;
        let mut temps: BTreeMap<&str, String> = BTreeMap::new();
        let mut last = String::new();
        for e in &self.entries {
            let ops: Vec<String> = e
                .operands
                .iter()
                .map(|p| match p {
                    Param::Var(v) if temps.contains_key(v.as_str()) => temps[v.as_str()].clone(),
                    other => other.to_string(),
                })
                .collect();
            let sym = |s: &str| format!("({} {s} {})", ops.first().cloned().unwrap_or_default(), ops.get(1).cloned().unwrap_or_default());
            let text = match e.op {
                Op::None | Op::To => ops.last().cloned().unwrap_or_default(),
                Op::Plus => sym("+"),
                Op::Minus => sym("-"),
                Op::Mul => sym("*"),
                Op::Div => sym("/"),
                Op::Mod => sym("%"),
                Op::Or => sym("|"),
                Op::And => sym("&"),
                Op::Xor => sym("^"),
                Op::Equal => sym("=="),
                Op::NEqual => sym("!="),
                Op::Big => sym(">"),
                Op::Small => sym("<"),
                Op::EBig => sym(">="),
                Op::ESmall => sym("<="),
                Op::ShiftL => sym("<<"),
                Op::ShiftR => sym(">>"),
                Op::ComboStr => sym("++"),
                Op::DimTo => format!("{}[{}]", ops.first().cloned().unwrap_or_default(), ops[1..].join("][")),
                Op::Func => {
                    let name = e.func.and_then(|id| crate::expr::Func::from_u8(id).ok()).map_or("?", |f| f.name());
                    format!("{name}({})", ops.join(", "))
                }
            };
            if e.name.starts_with("____") {
                temps.insert(e.name.as_str(), text.clone());
                last = text;
            } else {
                last = format!("{} = {text}", e.name);
            }
        }
        write!(f, "{last}")
    }
}
