use crate::lsb::ParseError;

const MAX_ITEMS: usize = 2_000_000;
const MAX_STRING: usize = 64 * 1024 * 1024;

type Result<T> = std::result::Result<T, ParseError>;

#[derive(Debug, Clone)]
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn read(&mut self, len: usize) -> Result<&'a [u8]> {
        if len > self.data.len().saturating_sub(self.pos) {
            return Err(ParseError::UnexpectedEof {
                offset: self.pos,
                needed: len,
                remaining: self.data.len().saturating_sub(self.pos),
            });
        }
        let start = self.pos;
        self.pos += len;
        Ok(&self.data[start..self.pos])
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.read(1)?[0])
    }

    fn u16(&mut self) -> Result<u16> {
        let b = self.read(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32> {
        let b = self.read(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn i32(&mut self) -> Result<i32> {
        let b = self.read(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn string(&mut self) -> Result<Vec<u8>> {
        let len = self.u32()? as usize;
        if len > MAX_STRING {
            return Err(ParseError::LimitExceeded {
                what: "TpWord string length",
                value: len,
                limit: MAX_STRING,
            });
        }
        Ok(self.read(len)?.to_vec())
    }

    fn count(&mut self, what: &'static str) -> Result<usize> {
        let n = self.u32()? as usize;
        if n > MAX_ITEMS {
            return Err(ParseError::LimitExceeded {
                what,
                value: n,
                limit: MAX_ITEMS,
            });
        }
        Ok(n)
    }
}

#[derive(Debug, Clone)]
pub struct Decorator {
    pub count: u32,
    pub unk2: u32,
    pub unk3: u32,
    pub unk4: u32,
    pub unk5: u8,
    pub unk6: u8,
    pub unk7: u32,
    pub unk8: Vec<u8>,
    pub ruby: Vec<u8>,
    pub unk10: u32,
    pub unk11: u32,
}

impl Decorator {
    fn parse(r: &mut Reader<'_>, version: u32) -> Result<Self> {
        Ok(Self {
            count: r.u32()?,
            unk2: r.u32()?,
            unk3: r.u32()?,
            unk4: r.u32()?,
            unk5: r.u8()?,
            unk6: r.u8()?,
            unk7: if version < 100 {
                r.u8()? as u32
            } else {
                r.u32()?
            },
            unk8: r.string()?,
            ruby: r.string()?,
            unk10: if version >= 100 { r.u32()? } else { 0 },
            unk11: if version >= 100 { r.u32()? } else { 0 },
        })
    }
}

#[derive(Debug, Clone)]
pub enum Node {
    Char {
        condition: Option<i32>,
        link_name: Option<Vec<u8>>,
        link: Option<i32>,
        text_speed: u32,
        ch: u16,
        decorator: i32,
    },
    Event {
        condition: Option<i32>,
        event: Vec<u8>,
    },
    Return {
        condition: Option<i32>,
        break_type: u8,
    },
    Var {
        type_id: u8,
        condition: Option<i32>,
        decorator: i32,
        unk3: Option<u32>,
        link_name: Option<Vec<u8>>,
        link: Option<i32>,
        var_name: Option<Vec<u8>>,
        var_name_params: Option<Vec<()>>,
    },
    Unknown(u8),
}

impl Node {
    fn parse(r: &mut Reader<'_>, version: u32) -> Result<Self> {
        let type_id = r.u8()?;

        match type_id {
            // TWdChar
            0x01 => {
                let condition = if version >= 104 { Some(r.i32()?) } else { None };

                let link_name = if version < 105 {
                    Some(r.string()?)
                } else {
                    None
                };

                let link = if version >= 105 { Some(r.i32()?) } else { None };

                let text_speed = r.u32()?;
                let ch = r.u16()?;
                let decorator = r.i32()?;

                Ok(Self::Char {
                    condition,
                    link_name,
                    link,
                    text_speed,
                    ch,
                    decorator,
                })
            }

            // TWdOpeEvent
            0x06 => {
                let condition = if version >= 104 { Some(r.i32()?) } else { None };
                Ok(Self::Event {
                    condition,
                    event: r.string()?,
                })
            }

            // TWdOpeReturn
            0x03 => {
                let condition = if version >= 104 { Some(r.i32()?) } else { None };
                Ok(Self::Return {
                    condition,
                    break_type: r.u8()?,
                })
            }

            // TWdOpeVar
            0x07 | 0x0A => {
                let condition = if version >= 104 { Some(r.i32()?) } else { None };

                let decorator = r.i32()?;

                let unk3 = if version > 100 { Some(r.u32()?) } else { None };

                let link_name = if version > 100 && version < 105 {
                    Some(r.string()?)
                } else {
                    None
                };

                let link = if version >= 105 { Some(r.i32()?) } else { None };

                // v102 and later stores var_name as a CP932 Pascal string.
                let (var_name_params, var_name) = if version < 102 {
                    // The v102 corpus does not use this branch.
                    // Keep the field explicit rather than interpreting it as text.
                    (Some(Vec::new()), None)
                } else {
                    (None, Some(r.string()?))
                };

                Ok(Self::Var {
                    type_id,
                    condition,
                    decorator,
                    unk3,
                    link_name,
                    link,
                    var_name,
                    var_name_params,
                })
            }

            // Python's Construct Select(..., Byte) fallback consumes one byte.
            other => Ok(Self::Unknown(other)),
        }
    }
}

#[derive(Debug, Clone)]
pub struct TpWord {
    pub version: u32,
    pub decorators: Vec<Decorator>,
    pub conditions: Option<Vec<()>>,
    pub links: Option<Vec<()>>,
    pub body: Vec<Node>,
}

impl TpWord {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut r = Reader::new(data);

        if r.read(6)? != b"TpWord" {
            return Err(ParseError::InvalidValue(
                "invalid TpWord signature".to_string(),
            ));
        }

        let version_bytes = r.read(3)?;
        if !version_bytes.iter().all(|b| b.is_ascii_digit()) {
            return Err(ParseError::InvalidValue(
                "TpWord version is not three ASCII digits".to_string(),
            ));
        }

        let version = ((version_bytes[0] - b'0') as u32) * 100
            + ((version_bytes[1] - b'0') as u32) * 10
            + (version_bytes[2] - b'0') as u32;

        let decorator_count = r.count("TpWord decorators")?;
        let mut decorators = Vec::with_capacity(decorator_count);
        for _ in 0..decorator_count {
            decorators.push(Decorator::parse(&mut r, version)?);
        }

        let conditions = if version >= 104 {
            let n = r.count("TpWord conditions")?;
            let mut values = Vec::with_capacity(n);
            for _ in 0..n {
                let _count = r.u32()?;
                let _target = r.string()?;
                values.push(());
            }
            Some(values)
        } else {
            None
        };

        let links = if version >= 105 {
            let n = r.count("TpWord links")?;
            let mut values = Vec::with_capacity(n);
            for _ in 0..n {
                let _count = r.u32()?;
                let _event = r.string()?;
                let _unk3 = r.string()?;
                values.push(());
            }
            Some(values)
        } else {
            None
        };

        let body_count = r.count("TpWord body")?;
        let mut body = Vec::with_capacity(body_count);
        for _ in 0..body_count {
            body.push(Node::parse(&mut r, version)?);
        }

        if !r.data.is_empty() && r.pos != r.data.len() {
            return Err(ParseError::InvalidValue(format!(
                "TpWord has {} trailing bytes",
                r.data.len() - r.pos
            )));
        }

        Ok(Self {
            version,
            decorators,
            conditions,
            links,
            body,
        })
    }
}
