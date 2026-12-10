//! Reader for compiled challenge files (`Scripts/Quests/challenge.chl`).
//!
//! The layout follows openblack's LHVM documentation for version 7, the
//! format shipped with Black & White 1.x: global variable names, a flat
//! instruction array, the auto-start script list, the script table, and a
//! data section holding the string constants that scripts refer to by offset.

use std::{fmt, io, path::Path};

pub const VERSION: u32 = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opcode {
    End,
    Jz,
    Push,
    Pop,
    Add,
    Sys,
    Sub,
    Neg,
    Mul,
    Div,
    Mod,
    Not,
    And,
    Or,
    Eq,
    Neq,
    Geq,
    Leq,
    Gt,
    Lt,
    Jmp,
    Sleep,
    Except,
    Cast,
    Call,
    EndExcept,
    RetExcept,
    IterExcept,
    BrkExcept,
    Swap,
    Line,
}

impl Opcode {
    const ALL: [Self; 31] = [
        Self::End,
        Self::Jz,
        Self::Push,
        Self::Pop,
        Self::Add,
        Self::Sys,
        Self::Sub,
        Self::Neg,
        Self::Mul,
        Self::Div,
        Self::Mod,
        Self::Not,
        Self::And,
        Self::Or,
        Self::Eq,
        Self::Neq,
        Self::Geq,
        Self::Leq,
        Self::Gt,
        Self::Lt,
        Self::Jmp,
        Self::Sleep,
        Self::Except,
        Self::Cast,
        Self::Call,
        Self::EndExcept,
        Self::RetExcept,
        Self::IterExcept,
        Self::BrkExcept,
        Self::Swap,
        Self::Line,
    ];
}

/// The data type tag carried by instructions and stack cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataType {
    None,
    Int,
    Float,
    Vector,
    Object,
    Unknown5,
    Bool,
    Unknown7,
}

impl DataType {
    fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            0 => Self::None,
            1 => Self::Int,
            2 => Self::Float,
            3 => Self::Vector,
            4 => Self::Object,
            5 => Self::Unknown5,
            6 => Self::Bool,
            7 => Self::Unknown7,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Instruction {
    pub opcode: Opcode,
    /// Access or variant flag: reference access, forward jump, background
    /// call, zeroing cast, yield, or copy direction depending on the opcode.
    pub mode: u32,
    pub kind: DataType,
    /// Raw operand bits. Float immediates are stored as IEEE bits.
    pub data: u32,
    pub line: u32,
}

impl Instruction {
    pub fn float(&self) -> f32 {
        f32::from_bits(self.data)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScriptKind(pub u32);

impl ScriptKind {
    pub const SCRIPT: u32 = 1;
    pub const HELP: u32 = 2;
    pub const CHALLENGE_HELP: u32 = 4;
    pub const TEMPLE_HELP: u32 = 8;
    pub const TEMPLE_SPECIAL: u32 = 16;
    pub const MULTIPLAYER_HELP: u32 = 64;
}

#[derive(Clone, Debug)]
pub struct Script {
    pub name: String,
    pub file: String,
    pub kind: ScriptKind,
    /// Variable ids above this value refer to the script's locals.
    pub variables_offset: u32,
    pub locals: Vec<String>,
    pub entry: u32,
    pub parameters: u32,
    pub id: u32,
}

#[derive(Clone, Debug)]
pub struct Chl {
    pub globals: Vec<String>,
    pub code: Vec<Instruction>,
    pub auto_start: Vec<u32>,
    pub scripts: Vec<Script>,
    pub data: Vec<u8>,
}

#[derive(Debug)]
pub struct ChlError(String);

impl fmt::Display for ChlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ChlError {}

impl From<ChlError> for io::Error {
    fn from(error: ChlError) -> Self {
        io::Error::new(io::ErrorKind::InvalidData, error)
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn u32(&mut self) -> Result<u32, ChlError> {
        let bytes = self
            .bytes
            .get(self.offset..self.offset + 4)
            .ok_or_else(|| ChlError(format!("truncated at byte {}", self.offset)))?;
        self.offset += 4;
        Ok(u32::from_le_bytes(bytes.try_into().unwrap()))
    }

    fn count(&mut self, what: &str, limit: u32) -> Result<usize, ChlError> {
        let count = self.u32()?;
        if count > limit {
            return Err(ChlError(format!("implausible {what} count {count}")));
        }
        Ok(count as usize)
    }

    fn string(&mut self) -> Result<String, ChlError> {
        let rest = &self.bytes[self.offset.min(self.bytes.len())..];
        let end = rest
            .iter()
            .position(|&byte| byte == 0)
            .ok_or_else(|| ChlError(format!("unterminated string at byte {}", self.offset)))?;
        self.offset += end + 1;
        Ok(rest[..end].iter().map(|&byte| byte as char).collect())
    }

    fn bytes(&mut self, length: usize) -> Result<&'a [u8], ChlError> {
        let bytes = self
            .bytes
            .get(self.offset..self.offset + length)
            .ok_or_else(|| ChlError(format!("truncated data at byte {}", self.offset)))?;
        self.offset += length;
        Ok(bytes)
    }
}

impl Chl {
    pub fn read(path: &Path) -> io::Result<Self> {
        Ok(Self::parse(&std::fs::read(path)?)?)
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, ChlError> {
        if bytes.get(..4) != Some(b"LHVM") {
            return Err(ChlError("missing LHVM magic".into()));
        }
        let mut reader = Reader { bytes, offset: 4 };
        let version = reader.u32()?;
        if version != VERSION {
            return Err(ChlError(format!(
                "unsupported LHVM version {version}; expected {VERSION}"
            )));
        }
        let globals = (0..reader.count("global", 100_000)?)
            .map(|_| reader.string())
            .collect::<Result<_, _>>()?;
        let instructions = reader.count("instruction", 10_000_000)?;
        let mut code = Vec::with_capacity(instructions);
        for index in 0..instructions {
            let opcode = reader.u32()?;
            let mode = reader.u32()?;
            let kind = reader.u32()?;
            let data = reader.u32()?;
            let line = reader.u32()?;
            let opcode = Opcode::ALL.get(opcode as usize).copied().ok_or_else(|| {
                ChlError(format!("instruction {index} has unknown opcode {opcode}"))
            })?;
            let kind = DataType::from_raw(kind)
                .ok_or_else(|| ChlError(format!("instruction {index} has unknown type {kind}")))?;
            code.push(Instruction {
                opcode,
                mode,
                kind,
                data,
                line,
            });
        }
        let auto_start = (0..reader.count("auto-start", 100_000)?)
            .map(|_| reader.u32())
            .collect::<Result<_, _>>()?;
        let script_count = reader.count("script", 100_000)?;
        let mut scripts = Vec::with_capacity(script_count);
        for _ in 0..script_count {
            let name = reader.string()?;
            let file = reader.string()?;
            let kind = ScriptKind(reader.u32()?);
            let variables_offset = reader.u32()?;
            let locals = (0..reader.count("local", 10_000)?)
                .map(|_| reader.string())
                .collect::<Result<_, _>>()?;
            let entry = reader.u32()?;
            let parameters = reader.u32()?;
            let id = reader.u32()?;
            if entry as usize >= code.len() {
                return Err(ChlError(format!("script {name} starts outside the code")));
            }
            scripts.push(Script {
                name,
                file,
                kind,
                variables_offset,
                locals,
                entry,
                parameters,
                id,
            });
        }
        let data_length = reader.count("data byte", 100_000_000)?;
        let data = reader.bytes(data_length)?.to_vec();
        Ok(Self {
            globals,
            code,
            auto_start,
            scripts,
            data,
        })
    }

    pub fn script_by_id(&self, id: u32) -> Option<&Script> {
        self.scripts
            .get(id.checked_sub(1)? as usize)
            .filter(|script| script.id == id)
            .or_else(|| self.scripts.iter().find(|script| script.id == id))
    }

    pub fn script_by_name(&self, name: &str) -> Option<&Script> {
        self.scripts.iter().find(|script| script.name == name)
    }

    /// Reads a zero-terminated string constant from the data section.
    pub fn string_at(&self, offset: u32) -> Option<String> {
        let rest = self.data.get(offset as usize..)?;
        let end = rest.iter().position(|&byte| byte == 0)?;
        Some(rest[..end].iter().map(|&byte| byte as char).collect())
    }

    /// The string constant that starts at `offset`, if one does. Natives
    /// such as `GAME_DRAW_TEXT` take either a text id or a string constant
    /// in the same argument; a text id rarely lands on the start of one.
    pub fn string_starting_at(&self, offset: u32) -> Option<String> {
        let offset = offset as usize;
        if offset > 0 && *self.data.get(offset - 1)? != 0 {
            return None;
        }
        self.string_at(offset as u32)
            .filter(|text| !text.is_empty())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Assembles a minimal challenge file for tests.
    pub(crate) struct Builder {
        pub globals: Vec<&'static str>,
        pub code: Vec<[u32; 5]>,
        pub scripts: Vec<(&'static str, &'static str, Vec<&'static str>, u32, u32)>,
        pub auto_start: Vec<u32>,
        pub data: Vec<u8>,
    }

    impl Builder {
        pub(crate) fn build(&self) -> Vec<u8> {
            let mut out = b"LHVM".to_vec();
            let word = |out: &mut Vec<u8>, value: u32| out.extend_from_slice(&value.to_le_bytes());
            let text = |out: &mut Vec<u8>, value: &str| {
                out.extend_from_slice(value.as_bytes());
                out.push(0);
            };
            word(&mut out, VERSION);
            word(&mut out, self.globals.len() as u32);
            for global in &self.globals {
                text(&mut out, global);
            }
            word(&mut out, self.code.len() as u32);
            for instruction in &self.code {
                for value in instruction {
                    word(&mut out, *value);
                }
            }
            word(&mut out, self.auto_start.len() as u32);
            for id in &self.auto_start {
                word(&mut out, *id);
            }
            word(&mut out, self.scripts.len() as u32);
            for (index, (name, file, locals, entry, parameters)) in self.scripts.iter().enumerate()
            {
                text(&mut out, name);
                text(&mut out, file);
                word(&mut out, ScriptKind::SCRIPT);
                word(&mut out, self.globals.len() as u32);
                word(&mut out, locals.len() as u32);
                for local in locals {
                    text(&mut out, local);
                }
                word(&mut out, *entry);
                word(&mut out, *parameters);
                word(&mut out, index as u32 + 1);
            }
            word(&mut out, self.data.len() as u32);
            out.extend_from_slice(&self.data);
            out
        }
    }

    #[test]
    fn parses_a_minimal_file() {
        let bytes = Builder {
            globals: vec!["Counter"],
            code: vec![[2, 0, 1, 7, 1], [0, 0, 0, 0, 2]],
            scripts: vec![("Main", "main.txt", vec!["Local"], 0, 0)],
            auto_start: vec![1],
            data: b"Land1\0".to_vec(),
        }
        .build();
        let chl = Chl::parse(&bytes).unwrap();
        assert_eq!(chl.globals, ["Counter"]);
        assert_eq!(chl.code[0].opcode, Opcode::Push);
        assert_eq!(chl.code[0].kind, DataType::Int);
        assert_eq!(chl.script_by_name("Main").unwrap().locals, ["Local"]);
        assert_eq!(chl.string_at(0).as_deref(), Some("Land1"));
    }

    #[test]
    fn rejects_other_versions() {
        let mut bytes = b"LHVM".to_vec();
        bytes.extend_from_slice(&8u32.to_le_bytes());
        assert!(Chl::parse(&bytes).is_err());
    }

    #[test]
    #[ignore = "needs RUST_BW1_INSTALL pointing at a retail installation"]
    fn reads_the_retail_campaign() {
        let install = std::env::var_os("RUST_BW1_INSTALL").expect("RUST_BW1_INSTALL");
        let chl = Chl::read(&Path::new(&install).join("Scripts/Quests/challenge.chl")).unwrap();
        assert!(chl.script_by_name("LandControlAll").is_some());
        assert_eq!(chl.scripts.len(), 514);
        for instruction in &chl.code {
            if instruction.opcode == Opcode::Sys {
                assert!((instruction.data as usize) < super::super::natives::NATIVES.len());
            }
        }
    }
}
