use crate::decode::Decoder;
use crate::error::{Error, ErrorKind, Section};
use crate::instruction::{Attributes, Instruction, WaveSize};
use crate::isa::{Opcode, Traits, op};

const UNVISITED: u32 = 0;
const INTERIOR: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condition {
    SccClear,
    SccSet,
    VccZero,
    VccNonzero,
    ExecZero,
    ExecNonzero,
    SystemDebug,
    UserDebug,
    AnyDebug,
    AllDebug,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Terminator {
    End,
    Jump(BlockId),
    Branch {
        condition: Condition,
        taken: BlockId,
        otherwise: BlockId,
    },
}

impl Terminator {
    pub fn successors(self) -> impl Iterator<Item = BlockId> {
        let (first, second) = match self {
            Self::End => (None, None),
            Self::Jump(target) => (Some(target), None),
            Self::Branch {
                taken, otherwise, ..
            } => (Some(taken), Some(otherwise)),
        };
        first.into_iter().chain(second)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub offset: u32,
    pub instructions: std::ops::Range<usize>,
    pub control: Option<usize>,
    pub terminator: Terminator,
    pub predecessors: Vec<BlockId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    wave: WaveSize,
    instructions: Vec<Instruction>,
    blocks: Vec<Block>,
}

enum Flow {
    Next,
    End,
    Jump(usize),
    Branch(Condition, usize),
}

impl Program {
    pub fn decode(code: &[u8], wave: WaveSize) -> Result<Self, Error> {
        let instructions = Trace::new(code, wave)?.run()?;
        let blocks = blocks(&instructions, code.len() / 4)?;
        Ok(Self {
            wave,
            instructions,
            blocks,
        })
    }

    pub const fn wave(&self) -> WaveSize {
        self.wave
    }

    pub fn instructions(&self) -> &[Instruction] {
        &self.instructions
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub const fn entry(&self) -> BlockId {
        BlockId(0)
    }

    pub fn block(&self, id: BlockId) -> Option<&Block> {
        self.blocks.get(id.0 as usize)
    }

    pub fn body(&self, block: &Block) -> &[Instruction] {
        &self.instructions[block.instructions.clone()]
    }
}

struct Trace<'a> {
    code: &'a [u8],
    wave: WaveSize,
    state: Vec<u32>,
    pending: Vec<(usize, usize)>,
    instructions: Vec<Instruction>,
}

impl<'a> Trace<'a> {
    fn new(code: &'a [u8], wave: WaveSize) -> Result<Self, Error> {
        let words = code.len() / 4;
        if words == 0 || u32::try_from(code.len()).is_err() {
            return Err(error(0, ErrorKind::InvalidSize(code.len())));
        }
        Ok(Self {
            code,
            wave,
            state: vec![UNVISITED; words],
            pending: vec![(0, 0)],
            instructions: Vec::new(),
        })
    }

    fn run(mut self) -> Result<Vec<Instruction>, Error> {
        while let Some((start, origin)) = self.pending.pop() {
            self.follow(start, origin)?;
        }
        self.instructions
            .sort_unstable_by_key(|instruction| instruction.offset);
        Ok(self.instructions)
    }

    fn follow(&mut self, mut at: usize, mut origin: usize) -> Result<(), Error> {
        loop {
            match self.state.get(at) {
                None => return Err(error(origin, ErrorKind::MissingTerminator)),
                Some(&INTERIOR) => return Err(error(at, ErrorKind::OverlappingInstruction)),
                Some(&UNVISITED) => {}
                Some(_) => return Ok(()),
            }
            let instruction = Decoder::decode(self.code, at, self.wave)?;
            let next = at + usize::from(instruction.size) / 4;
            if self.state[at + 1..next]
                .iter()
                .any(|&state| state != UNVISITED)
            {
                return Err(error(at, ErrorKind::OverlappingInstruction));
            }
            self.instructions.push(instruction);
            self.state[at] = self.instructions.len() as u32;
            self.state[at + 1..next].fill(INTERIOR);
            match flow(&instruction, self.state.len())? {
                Flow::Next => {}
                Flow::End => return Ok(()),
                Flow::Jump(target) => {
                    self.pending.push((target, at));
                    return Ok(());
                }
                Flow::Branch(_, target) => {
                    self.pending.push((target, at));
                    self.pending.push((next, at));
                    return Ok(());
                }
            }
            origin = at;
            at = next;
        }
    }
}

fn error(word: usize, kind: ErrorKind) -> Error {
    Error::new(Section::Program, word * 4, kind)
}

fn condition(opcode: Opcode) -> Option<Condition> {
    Some(match opcode {
        op::S_CBRANCH_SCC0 => Condition::SccClear,
        op::S_CBRANCH_SCC1 => Condition::SccSet,
        op::S_CBRANCH_VCCZ => Condition::VccZero,
        op::S_CBRANCH_VCCNZ => Condition::VccNonzero,
        op::S_CBRANCH_EXECZ => Condition::ExecZero,
        op::S_CBRANCH_EXECNZ => Condition::ExecNonzero,
        op::S_CBRANCH_CDBGSYS => Condition::SystemDebug,
        op::S_CBRANCH_CDBGUSER => Condition::UserDebug,
        op::S_CBRANCH_CDBGSYS_OR_USER => Condition::AnyDebug,
        op::S_CBRANCH_CDBGSYS_AND_USER => Condition::AllDebug,
        _ => return None,
    })
}

fn flow(instruction: &Instruction, words: usize) -> Result<Flow, Error> {
    if !instruction.traits.has(Traits::CONTROL) {
        return Ok(Flow::Next);
    }
    let at = instruction.offset as usize / 4;
    let condition = condition(instruction.opcode);
    if condition.is_none() && instruction.opcode != op::S_BRANCH {
        return Ok(Flow::End);
    }
    let Attributes::Immediate(distance) = instruction.attributes else {
        return Err(error(
            at,
            ErrorKind::UnsupportedControlFlow(instruction.opcode),
        ));
    };
    let target = at as i64 + 1 + i64::from(distance as i16);
    let target = usize::try_from(target)
        .ok()
        .filter(|&target| target < words)
        .ok_or_else(|| error(at, ErrorKind::InvalidBranchTarget(target * 4)))?;
    Ok(match condition {
        Some(condition) => Flow::Branch(condition, target),
        None => Flow::Jump(target),
    })
}

fn blocks(instructions: &[Instruction], words: usize) -> Result<Vec<Block>, Error> {
    let mut leaders = vec![false; words + 1];
    leaders[0] = true;
    for instruction in instructions {
        let next = (instruction.offset as usize + usize::from(instruction.size)) / 4;
        match flow(instruction, words)? {
            Flow::Next => {}
            Flow::End => leaders[next] = true,
            Flow::Jump(target) | Flow::Branch(_, target) => {
                leaders[target] = true;
                leaders[next] = true;
            }
        }
    }

    let mut starts = Vec::new();
    let mut block_at = vec![0_u32; words + 1];
    for (index, instruction) in instructions.iter().enumerate() {
        let at = instruction.offset as usize / 4;
        if leaders[at] {
            block_at[at] = starts.len() as u32;
            starts.push(index);
        }
    }
    let mut blocks = Vec::with_capacity(starts.len());
    for (index, &start) in starts.iter().enumerate() {
        let end = starts.get(index + 1).copied().unwrap_or(instructions.len());
        let last = &instructions[end - 1];
        let next = (last.offset as usize + usize::from(last.size)) / 4;
        let id = |at: usize| BlockId(block_at[at]);
        let (control, terminator) = match flow(last, words)? {
            Flow::Next => (None, Terminator::Jump(id(next))),
            Flow::End => (Some(end - 1), Terminator::End),
            Flow::Jump(target) => (Some(end - 1), Terminator::Jump(id(target))),
            Flow::Branch(condition, target) => (
                Some(end - 1),
                Terminator::Branch {
                    condition,
                    taken: id(target),
                    otherwise: id(next),
                },
            ),
        };
        blocks.push(Block {
            offset: instructions[start].offset,
            instructions: start..control.unwrap_or(end),
            control,
            terminator,
            predecessors: Vec::new(),
        });
    }
    for index in 0..blocks.len() {
        for successor in blocks[index].terminator.successors() {
            let predecessors = &mut blocks[successor.0 as usize].predecessors;
            if predecessors.last() != Some(&BlockId(index as u32)) {
                predecessors.push(BlockId(index as u32));
            }
        }
    }
    Ok(blocks)
}
