use crate::lsb::{Command, CommandField, CommandHeader, CommandType};
use std::fmt;

/// VM 指令位置。索引从 0 开始。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VmPc(pub usize);

impl VmPc {
    pub fn index(self) -> usize {
        self.0
    }

    pub fn next(self) -> Option<Self> {
        self.0.checked_add(1).map(Self)
    }
}

/// Opcode 的初步分类。
///
/// 这里只描述命令类别，不代表已经实现对应的执行语义。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpcodeGroup {
    Conditional,
    Branch,
    Call,
    Loop,
    Wait,
    Text,
    StopLike,
    Other,
}

impl OpcodeGroup {
    pub fn from_type(command_type: &CommandType) -> Self {
        match command_type {
            CommandType::If | CommandType::Elseif | CommandType::Else => Self::Conditional,

            CommandType::Jump => Self::Branch,

            CommandType::Call | CommandType::CallHist => Self::Call,

            CommandType::While
            | CommandType::WhileInit
            | CommandType::WhileLoop
            | CommandType::Break
            | CommandType::Continue => Self::Loop,

            CommandType::Wait => Self::Wait,

            CommandType::TextIns => Self::Text,

            CommandType::Exit | CommandType::Terminate => Self::StopLike,

            _ => Self::Other,
        }
    }
}

/// 一条无损 VM 指令。
#[derive(Debug, Clone)]
pub struct VmInstruction {
    /// VM 内部执行位置。
    pub pc: VmPc,

    /// 原始命令数组中的索引。
    pub source_index: usize,

    /// 原始命令头，完整保留。
    pub header: CommandHeader,

    /// Opcode 分类。
    pub group: OpcodeGroup,

    /// 原始命令字段，完整保留。
    pub fields: Vec<CommandField>,

    /// 相对于 LSB command_data 的原始字节范围。
    pub source_start: usize,
    pub source_end: usize,
}

impl VmInstruction {
    fn from_command(pc: usize, command: &Command) -> Self {
        Self {
            pc: VmPc(pc),
            source_index: pc,
            header: command.header.clone(),
            group: OpcodeGroup::from_type(&command.header.command_type),
            fields: command.fields.clone(),
            source_start: command.start_offset,
            source_end: command.end_offset,
        }
    }
}

/// 一份完整的 VM 程序。
#[derive(Debug, Clone)]
pub struct VmProgram {
    pub version: u32,
    pub flags: u8,
    pub instructions: Vec<VmInstruction>,
}

impl VmProgram {
    /// 将已经解析的命令转换为 VM IR。
    ///
    /// 不修改原始命令，不丢弃任何字段。
    pub fn from_commands(version: u32, flags: u8, commands: &[Command]) -> Result<Self, VmIrError> {
        let instructions = commands
            .iter()
            .enumerate()
            .map(|(index, command)| VmInstruction::from_command(index, command))
            .collect();

        let program = Self {
            version,
            flags,
            instructions,
        };

        program.validate()?;
        Ok(program)
    }

    pub fn instruction_count(&self) -> usize {
        self.instructions.len()
    }

    pub fn entry_pc(&self) -> Option<VmPc> {
        if self.instructions.is_empty() {
            None
        } else {
            Some(VmPc(0))
        }
    }

    pub fn instruction(&self, pc: VmPc) -> Option<&VmInstruction> {
        self.instructions.get(pc.0)
    }

    /// 验证 IR 索引、命令类型和原始字节范围。
    pub fn validate(&self) -> Result<(), VmIrError> {
        for (index, instruction) in self.instructions.iter().enumerate() {
            if instruction.pc.0 != index {
                return Err(VmIrError(format!(
                    "PC mismatch at instruction {index}: got {}",
                    instruction.pc.0
                )));
            }

            if instruction.source_index != index {
                return Err(VmIrError(format!(
                    "source index mismatch at instruction {index}: got {}",
                    instruction.source_index
                )));
            }

            if instruction.header.type_id != instruction.header.command_type.clone() as u8 {
                return Err(VmIrError(format!(
                    "command type mismatch at instruction {index}"
                )));
            }

            if instruction.source_start > instruction.source_end {
                return Err(VmIrError(format!(
                    "invalid source range at instruction {index}: {}..{}",
                    instruction.source_start, instruction.source_end
                )));
            }

            if index > 0 {
                let previous = &self.instructions[index - 1];

                if previous.source_end != instruction.source_start {
                    return Err(VmIrError(format!(
                        "source offset discontinuity between instructions {} and {}: {} != {}",
                        index - 1,
                        index,
                        previous.source_end,
                        instruction.source_start
                    )));
                }
            }
        }

        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct VmIrError(pub String);

impl fmt::Display for VmIrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "VM IR error: {}", self.0)
    }
}

impl std::error::Error for VmIrError {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lsb::CommandHeader;

    fn command(command_type: CommandType, start: usize, end: usize) -> Command {
        Command {
            header: CommandHeader {
                type_id: command_type.clone() as u8,
                command_type,
                indent: 0,
                mute: 0,
                not_update: 0,
                line_no: 1,
            },
            fields: Vec::new(),
            start_offset: start,
            end_offset: end,
        }
    }

    #[test]
    fn converts_commands_to_sequential_ir() {
        let commands = vec![
            command(CommandType::Label, 0, 11),
            command(CommandType::Jump, 11, 22),
            command(CommandType::Wait, 22, 33),
        ];

        let program = VmProgram::from_commands(117, 1, &commands).unwrap();

        assert_eq!(program.version, 117);
        assert_eq!(program.flags, 1);
        assert_eq!(program.instruction_count(), 3);

        assert_eq!(program.entry_pc(), Some(VmPc(0)));

        assert_eq!(program.instructions[0].group, OpcodeGroup::Other);
        assert_eq!(program.instructions[1].group, OpcodeGroup::Branch);
        assert_eq!(program.instructions[2].group, OpcodeGroup::Wait);

        assert_eq!(program.instructions[0].source_start, 0);
        assert_eq!(program.instructions[2].source_end, 33);

        program.validate().unwrap();
    }

    #[test]
    fn classifies_text_and_control_opcodes() {
        assert_eq!(
            OpcodeGroup::from_type(&CommandType::TextIns),
            OpcodeGroup::Text
        );

        assert_eq!(
            OpcodeGroup::from_type(&CommandType::If),
            OpcodeGroup::Conditional
        );

        assert_eq!(
            OpcodeGroup::from_type(&CommandType::Call),
            OpcodeGroup::Call
        );

        assert_eq!(
            OpcodeGroup::from_type(&CommandType::WhileLoop),
            OpcodeGroup::Loop
        );
    }

    #[test]
    fn rejects_discontinuous_source_offsets() {
        let commands = vec![
            command(CommandType::Label, 0, 11),
            command(CommandType::Jump, 12, 23),
        ];

        assert!(VmProgram::from_commands(117, 0, &commands).is_err());
    }

    #[test]
    fn supports_empty_program() {
        let program = VmProgram::from_commands(117, 0, &[]).unwrap();

        assert_eq!(program.instruction_count(), 0);
        assert_eq!(program.entry_pc(), None);
    }

    #[test]
    fn pc_advances_without_overflow() {
        assert_eq!(VmPc(0).next(), Some(VmPc(1)));
        assert_eq!(VmPc(usize::MAX).next(), None);
    }
}
