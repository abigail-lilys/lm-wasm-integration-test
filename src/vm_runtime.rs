use crate::lsb::CommandType;
use crate::vm_ir::{VmIrError, VmPc, VmProgram};

/// VM 生命周期状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VmStatus {
    Ready,
    Running,
    Halted,
}

/// 单步执行结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepOutcome {
    Executed { pc: VmPc, command_type: CommandType },
    Halted,
}

/// 一次批量执行的统计结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunReport {
    pub executed: usize,
    pub status: VmStatus,
    pub next_pc: Option<VmPc>,
}

/// 第一版 VM Runtime。
///
/// 当前只负责顺序推进 PC。
/// Jump、Call、Wait 等命令暂时不执行具体语义。
#[derive(Debug, Clone)]
pub struct VmRuntime {
    program: VmProgram,
    pc: VmPc,
    status: VmStatus,
    total_executed: u64,
}

impl VmRuntime {
    pub fn new(program: VmProgram) -> Result<Self, VmIrError> {
        program.validate()?;

        let status = if program.instruction_count() == 0 {
            VmStatus::Halted
        } else {
            VmStatus::Ready
        };

        Ok(Self {
            program,
            pc: VmPc(0),
            status,
            total_executed: 0,
        })
    }

    pub fn status(&self) -> VmStatus {
        self.status
    }

    pub fn pc(&self) -> Option<VmPc> {
        if self.status == VmStatus::Halted {
            None
        } else {
            Some(self.pc)
        }
    }

    pub fn total_executed(&self) -> u64 {
        self.total_executed
    }

    pub fn program(&self) -> &VmProgram {
        &self.program
    }

    /// 执行一条指令。
    ///
    /// 当前版本只记录指令并推进 PC，不解释命令字段。
    pub fn step(&mut self) -> StepOutcome {
        if self.status == VmStatus::Halted {
            return StepOutcome::Halted;
        }

        let instruction = match self.program.instruction(self.pc) {
            Some(instruction) => instruction,
            None => {
                self.status = VmStatus::Halted;
                return StepOutcome::Halted;
            }
        };

        let executed_pc = instruction.pc;
        let command_type = instruction.header.command_type.clone();

        self.total_executed = self.total_executed.saturating_add(1);

        let next_index = self.pc.0 + 1;

        if next_index >= self.program.instruction_count() {
            self.status = VmStatus::Halted;
        } else {
            self.pc = VmPc(next_index);
            self.status = VmStatus::Running;
        }

        StepOutcome::Executed {
            pc: executed_pc,
            command_type,
        }
    }

    /// 最多执行 max_steps 条指令。
    ///
    /// 不会因为脚本很长而无限执行。
    pub fn run_steps(&mut self, max_steps: usize) -> RunReport {
        let mut executed = 0usize;

        while executed < max_steps && self.status != VmStatus::Halted {
            match self.step() {
                StepOutcome::Executed { .. } => {
                    executed += 1;
                }
                StepOutcome::Halted => break,
            }
        }

        RunReport {
            executed,
            status: self.status,
            next_pc: self.pc(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lsb::CommandHeader;
    use crate::vm_ir::VmProgram;

    fn make_program(types: &[CommandType]) -> VmProgram {
        let commands = types
            .iter()
            .enumerate()
            .map(|(index, command_type)| {
                let start = index * 11;

                crate::lsb::Command {
                    header: CommandHeader {
                        type_id: *command_type as u8,
                        command_type: command_type.clone(),
                        indent: 0,
                        mute: 0,
                        not_update: 0,
                        line_no: index as u32 + 1,
                    },
                    fields: Vec::new(),
                    start_offset: start,
                    end_offset: start + 11,
                }
            })
            .collect::<Vec<_>>();

        VmProgram::from_commands(117, 0, &commands).unwrap()
    }

    #[test]
    fn starts_at_pc_zero() {
        let program = make_program(&[CommandType::Label, CommandType::Jump]);

        let runtime = VmRuntime::new(program).unwrap();

        assert_eq!(runtime.status(), VmStatus::Ready);
        assert_eq!(runtime.pc(), Some(VmPc(0)));
        assert_eq!(runtime.total_executed(), 0);
    }

    #[test]
    fn step_advances_pc_sequentially() {
        let program = make_program(&[CommandType::Label, CommandType::Jump, CommandType::Wait]);

        let mut runtime = VmRuntime::new(program).unwrap();

        assert_eq!(
            runtime.step(),
            StepOutcome::Executed {
                pc: VmPc(0),
                command_type: CommandType::Label,
            }
        );

        assert_eq!(runtime.pc(), Some(VmPc(1)));
        assert_eq!(runtime.status(), VmStatus::Running);

        assert_eq!(
            runtime.step(),
            StepOutcome::Executed {
                pc: VmPc(1),
                command_type: CommandType::Jump,
            }
        );

        assert_eq!(runtime.pc(), Some(VmPc(2)));

        assert_eq!(
            runtime.step(),
            StepOutcome::Executed {
                pc: VmPc(2),
                command_type: CommandType::Wait,
            }
        );

        assert_eq!(runtime.status(), VmStatus::Halted);
        assert_eq!(runtime.pc(), None);
        assert_eq!(runtime.total_executed(), 3);
    }

    #[test]
    fn halted_runtime_does_not_execute_again() {
        let program = make_program(&[CommandType::Exit]);
        let mut runtime = VmRuntime::new(program).unwrap();

        assert!(matches!(runtime.step(), StepOutcome::Executed { .. }));

        assert_eq!(runtime.step(), StepOutcome::Halted);
        assert_eq!(runtime.total_executed(), 1);
    }

    #[test]
    fn run_steps_respects_execution_limit() {
        let program = make_program(&[
            CommandType::Label,
            CommandType::Label,
            CommandType::Label,
            CommandType::Label,
            CommandType::Label,
        ]);

        let mut runtime = VmRuntime::new(program).unwrap();

        let first = runtime.run_steps(2);

        assert_eq!(first.executed, 2);
        assert_eq!(first.status, VmStatus::Running);
        assert_eq!(first.next_pc, Some(VmPc(2)));

        let second = runtime.run_steps(2);

        assert_eq!(second.executed, 2);
        assert_eq!(second.status, VmStatus::Running);
        assert_eq!(second.next_pc, Some(VmPc(4)));

        let third = runtime.run_steps(2);

        assert_eq!(third.executed, 1);
        assert_eq!(third.status, VmStatus::Halted);
        assert_eq!(third.next_pc, None);

        assert_eq!(runtime.total_executed(), 5);
    }

    #[test]
    fn empty_program_starts_halted() {
        let program = make_program(&[]);
        let mut runtime = VmRuntime::new(program).unwrap();

        assert_eq!(runtime.status(), VmStatus::Halted);
        assert_eq!(runtime.pc(), None);

        let report = runtime.run_steps(100);

        assert_eq!(report.executed, 0);
        assert_eq!(report.status, VmStatus::Halted);
    }

    #[test]
    fn zero_step_budget_does_not_advance() {
        let program = make_program(&[CommandType::Label, CommandType::Exit]);

        let mut runtime = VmRuntime::new(program).unwrap();

        let report = runtime.run_steps(0);

        assert_eq!(report.executed, 0);
        assert_eq!(report.next_pc, Some(VmPc(0)));
        assert_eq!(runtime.total_executed(), 0);
    }
}
