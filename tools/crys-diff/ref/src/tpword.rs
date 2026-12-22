//! Compiled LiveNovel scenario text (`TpWord`, embedded in `TextIns`).
//!
//! Layout source: pylivemaker `lsb/novel.py` (commit
//! ceeb12911c571fe6da77107bb0eaf7eb29594612). The TpWord version (three
//! ASCII digits) is independent of the LSB version; gates are 100..=105.
//! Decorator fields other than `count` and `ruby` are unnamed in the
//! reference and stay opaque here.
use crate::lsb::{cp932, Expr, Reader};
use anyhow::{ensure, Context, Result};

const MAX_LIST: usize = 1 << 20;

/// `TDecorate`.
#[derive(Clone, Debug, PartialEq)]
pub struct Decorator {
    pub count: u32,
    /// Unnamed style words and bytes, in stream order.
    pub words: [u32; 3],
    pub bytes: [u8; 2],
    pub unk7: u32,
    pub unk8: String,
    pub ruby: String,
    pub unk10: Option<u32>,
    pub unk11: Option<u32>,
}

/// `TWdCondition`.
#[derive(Clone, Debug, PartialEq)]
pub struct Condition {
    pub count: u32,
    pub target: String,
}

/// `TWdLink`.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub count: u32,
    pub event: String,
    pub unk3: String,
}

/// Fields shared by glyph-like entries (`TWdReal`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Real {
    pub condition: Option<i32>,
    pub link_name: Option<String>,
    pub link: Option<i32>,
    pub text_speed: u32,
}

/// `TWdType` entries.
#[derive(Clone, Debug, PartialEq)]
pub enum Wd {
    /// 0x01: one CP932 character (stored big-endian in a `u16`).
    Char { real: Real, ch: char, decorator: i32 },
    /// 0x02: `<DIV>` alignment block.
    Div { condition: Option<i32>, align: u8, pad: Option<[i32; 2]>, no_height: Option<u8> },
    /// 0x03: `<BR>` (0), `<PG>` (1), pause (2), `<CLR>` (3).
    Return { condition: Option<i32>, break_type: u8 },
    Indent { condition: Option<i32> },
    Undent { condition: Option<i32> },
    /// 0x06: event name and arguments separated by CR LF; a leading 0x01
    /// marks a system event.
    Event { condition: Option<i32>, event: String },
    /// 0x07 `<VAR>` and 0x0A history character.
    Var { history: bool, condition: Option<i32>, decorator: i32, unk3: Option<u32>, link_name: Option<String>, link: Option<i32>, name: VarName },
    /// 0x09 inline image.
    Img { real: Real, src: String, align: u8, hover: Option<String>, margins: Option<[i32; 4]>, down: Option<String> },
    /// A type byte the original parser skips silently.
    Skipped(u8),
}

#[derive(Clone, Debug, PartialEq)]
pub enum VarName {
    Expr(Expr),
    Name(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct TpWord {
    pub version: u32,
    pub decorators: Vec<Decorator>,
    pub conditions: Vec<Condition>,
    pub links: Vec<Link>,
    pub body: Vec<Wd>,
}

impl TpWord {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut r = Reader::new(data);
        ensure!(r.take(6)? == b"TpWord", "TpWord signature");
        let digits = r.take(3)?;
        ensure!(digits.iter().all(u8::is_ascii_digit), "TpWord version digits");
        let version: u32 = std::str::from_utf8(digits)?.parse()?;
        ensure!((100..=105).contains(&version), "TpWord version {version} is not a supported profile");
        let n = r.count(MAX_LIST)?;
        let mut decorators = Vec::with_capacity(n.min(4096));
        for _ in 0..n {
            decorators.push(Decorator {
                count: r.u32()?,
                words: [r.u32()?, r.u32()?, r.u32()?],
                bytes: [r.u8()?, r.u8()?],
                unk7: if version < 100 { u32::from(r.u8()?) } else { r.u32()? },
                unk8: r.string()?,
                ruby: r.string()?,
                unk10: if version >= 100 { Some(r.u32()?) } else { None },
                unk11: if version >= 100 { Some(r.u32()?) } else { None },
            });
        }
        let conditions = if version >= 104 {
            let n = r.count(MAX_LIST)?;
            (0..n).map(|_| Ok(Condition { count: r.u32()?, target: r.string()? })).collect::<Result<_>>()?
        } else {
            Vec::new()
        };
        let links = if version >= 105 {
            let n = r.count(MAX_LIST)?;
            (0..n)
                .map(|_| Ok(Link { count: r.u32()?, event: r.string()?, unk3: r.string()? }))
                .collect::<Result<_>>()?
        } else {
            Vec::new()
        };
        let n = r.count(MAX_LIST)?;
        let mut body = Vec::with_capacity(n.min(65536));
        for i in 0..n {
            body.push(read_wd(&mut r, version).with_context(|| format!("TpWord entry #{i}"))?);
        }
        ensure!(r.at == data.len(), "TpWord has trailing bytes");
        Ok(Self { version, decorators, conditions, links, body })
    }

    /// Visible text of the body (characters and line breaks only).
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for wd in &self.body {
            match wd {
                Wd::Char { ch, .. } => out.push(*ch),
                Wd::Return { break_type: 0, .. } => out.push('\n'),
                _ => {}
            }
        }
        out
    }
}

fn condition(r: &mut Reader, version: u32) -> Result<Option<i32>> {
    Ok(if version >= 104 { Some(r.i32()?) } else { None })
}

fn real(r: &mut Reader, version: u32) -> Result<Real> {
    Ok(Real {
        condition: condition(r, version)?,
        link_name: if version < 105 { Some(r.string()?) } else { None },
        link: if version >= 105 { Some(r.i32()?) } else { None },
        text_speed: r.u32()?,
    })
}

fn read_wd(r: &mut Reader, v: u32) -> Result<Wd> {
    let ty = r.u8()?;
    Ok(match ty {
        0x01 => {
            let real = real(r, v)?;
            let code = r.u16()?;
            let bytes = code.to_be_bytes();
            let text = if bytes[0] == 0 { cp932(&bytes[1..])? } else { cp932(&bytes)? };
            let ch = text.chars().next().context("TpWord empty character")?;
            Wd::Char { real, ch, decorator: r.i32()? }
        }
        0x02 => {
            let condition = condition(r, v)?;
            let align = r.u8()?;
            let (pad, no_height) = if v >= 105 { (Some([r.i32()?, r.i32()?]), Some(r.u8()?)) } else { (None, None) };
            Wd::Div { condition, align, pad, no_height }
        }
        0x03 => Wd::Return { condition: condition(r, v)?, break_type: r.u8()? },
        0x04 => Wd::Indent { condition: condition(r, v)? },
        0x05 => Wd::Undent { condition: condition(r, v)? },
        0x06 => Wd::Event { condition: condition(r, v)?, event: r.string()? },
        0x07 | 0x0A => {
            let condition = condition(r, v)?;
            let decorator = r.i32()?;
            let unk3 = if v > 100 { Some(r.u32()?) } else { None };
            let link_name = if 100 < v && v < 105 { Some(r.string()?) } else { None };
            let link = if v >= 105 { Some(r.i32()?) } else { None };
            let name = if v < 102 { VarName::Expr(Expr::read(r)?) } else { VarName::Name(r.string()?) };
            Wd::Var { history: ty == 0x0A, condition, decorator, unk3, link_name, link, name }
        }
        0x09 => {
            let real = real(r, v)?;
            let src = r.string()?;
            let align = r.u8()?;
            let hover = if v >= 103 { Some(r.string()?) } else { None };
            let margins = if v >= 105 { Some([r.i32()?, r.i32()?, r.i32()?, r.i32()?]) } else { None };
            let down = if v >= 105 { Some(r.string()?) } else { None };
            Wd::Img { real, src, align, hover, margins, down }
        }
        other => Wd::Skipped(other),
    })
}

#[cfg(test)]
pub(crate) mod build {
    use crate::lsb::build::s;
    /// TpWord105 with one decorator and the given characters, then `<PG>`.
    pub fn text(chars: &str, event: Option<&str>) -> Vec<u8> {
        let mut out = b"TpWord105".to_vec();
        out.extend(1u32.to_le_bytes());
        out.extend((chars.chars().count() as u32).to_le_bytes());
        out.extend([0u8; 12]);
        out.extend([0u8; 2]);
        out.extend(0u32.to_le_bytes());
        s(&mut out, "");
        s(&mut out, "");
        out.extend([0u8; 8]);
        out.extend(0u32.to_le_bytes()); // conditions
        out.extend(0u32.to_le_bytes()); // links
        let mut body = Vec::new();
        let mut n = 0u32;
        for ch in chars.chars() {
            body.push(1);
            body.extend((-1i32).to_le_bytes());
            body.extend((-1i32).to_le_bytes());
            body.extend(0u32.to_le_bytes());
            let enc = encoding_rs::SHIFT_JIS.encode(&ch.to_string()).0.into_owned();
            let code = if enc.len() == 1 { u16::from(enc[0]) } else { u16::from_be_bytes([enc[0], enc[1]]) };
            body.extend(code.to_le_bytes());
            body.extend(0i32.to_le_bytes());
            n += 1;
        }
        if let Some(e) = event {
            body.push(6);
            body.extend((-1i32).to_le_bytes());
            s(&mut body, e);
            n += 1;
        }
        body.push(3);
        body.extend((-1i32).to_le_bytes());
        body.push(1);
        n += 1;
        out.extend(n.to_le_bytes());
        out.extend(body);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_characters_events_and_page_break() {
        let data = build::text("あいA", Some("\u{1}NAME\r\n太郎"));
        let tp = TpWord::parse(&data).unwrap();
        assert_eq!(tp.version, 105);
        assert_eq!(tp.plain_text(), "あいA");
        assert!(matches!(&tp.body[3], Wd::Event { event, .. } if event == "\u{1}NAME\r\n太郎"));
        assert!(matches!(tp.body[4], Wd::Return { break_type: 1, .. }));
    }
}
