use super::{
    Access, Block, BlockId, BufferLayout, Definition, Element, Interpolation, Operation,
    ResourceId, ResourceKind, Semantic, Shader, Stage, Terminator, Type, Value, rules,
};
use crate::error::{Error, ErrorKind, Location};

const MAXIMUM_REGISTERS: u8 = 32;
const MAXIMUM_CONSTANT_ROWS: u32 = 4096;
const MAXIMUM_STRIDE: u32 = 2048;
const MAXIMUM_SHARED_WORDS: u32 = 8192;
const MAXIMUM_GROUP_THREADS: u32 = 1024;
const MAXIMUM_TARGETS: u32 = 8;
const RESERVED_SPACES: u32 = 0xffff_fff0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Site {
    Phi { block: u32, index: u32 },
    Instruction { block: u32, index: u32 },
}

impl Site {
    const fn block(self) -> u32 {
        match self {
            Self::Phi { block, .. } | Self::Instruction { block, .. } => block,
        }
    }
}

#[derive(Debug)]
pub(crate) struct Analysis {
    order: Vec<BlockId>,
    position: Vec<Option<u32>>,
    predecessors: Vec<Vec<BlockId>>,
    dominators: Vec<u32>,
    sites: Vec<Option<Site>>,
    live: Vec<bool>,
}

impl Analysis {
    pub(crate) fn new(shader: &Shader) -> Result<Self, Error> {
        interface(shader)?;
        let mut analysis = Self {
            order: Vec::new(),
            position: vec![None; shader.blocks.len()],
            predecessors: vec![Vec::new(); shader.blocks.len()],
            dominators: Vec::new(),
            sites: vec![None; shader.values.len()],
            live: vec![false; shader.values.len()],
        };
        analysis.connect(shader)?;
        analysis.dominate()?;
        analysis.locate(shader)?;
        analysis.check(shader)?;
        analysis.trace(shader);
        Ok(analysis)
    }

    pub(crate) fn order(&self) -> &[BlockId] {
        &self.order
    }

    pub(crate) fn position(&self, block: BlockId) -> Option<u32> {
        self.position[block.0 as usize]
    }

    pub(crate) fn is_live(&self, value: Value) -> bool {
        self.live[value.0 as usize]
    }

    pub(crate) fn operations<'s>(
        &'s self,
        shader: &'s Shader,
    ) -> impl Iterator<Item = &'s Operation> {
        self.order
            .iter()
            .flat_map(|&block| &shader.blocks[block.0 as usize].instructions)
            .filter(|instruction| self.is_needed(instruction))
            .map(|instruction| &instruction.operation)
    }

    pub(crate) fn is_needed(&self, instruction: &super::Instruction) -> bool {
        instruction.operation.has_effect()
            || instruction.results().any(|result| self.is_live(result))
    }

    fn connect(&mut self, shader: &Shader) -> Result<(), Error> {
        let mut postorder = Vec::with_capacity(shader.blocks.len());
        let mut visited = vec![false; shader.blocks.len()];
        let mut stack = Vec::new();
        let successors = |block: BlockId| -> Result<Vec<BlockId>, Error> {
            let terminator = shader.blocks[block.0 as usize]
                .terminator
                .ok_or(Error::new(
                    Location::Block(block),
                    ErrorKind::MissingTerminator,
                ))?;
            for target in terminator.successors() {
                let kind = if target == Shader::ENTRY {
                    ErrorKind::EntryPredecessor
                } else if target.0 as usize >= shader.blocks.len() {
                    ErrorKind::UnknownBlock(target)
                } else {
                    continue;
                };
                return Err(Error::new(Location::Block(block), kind));
            }
            Ok(terminator.successors().collect())
        };
        if shader.blocks.is_empty() {
            return Err(Error::new(
                Location::Shader,
                ErrorKind::UnknownBlock(Shader::ENTRY),
            ));
        }
        visited[0] = true;
        stack.push((Shader::ENTRY, successors(Shader::ENTRY)?));
        while let Some((block, pending)) = stack.last_mut() {
            let block = *block;
            match pending.pop() {
                Some(next) => {
                    self.predecessors[next.0 as usize].push(block);
                    if !std::mem::replace(&mut visited[next.0 as usize], true) {
                        stack.push((next, successors(next)?));
                    }
                }
                None => {
                    postorder.push(block);
                    stack.pop();
                }
            }
        }
        postorder.reverse();
        for (position, block) in postorder.iter().enumerate() {
            self.position[block.0 as usize] = Some(position as u32);
        }
        self.order = postorder;
        Ok(())
    }

    fn dominate(&mut self) -> Result<(), Error> {
        const UNKNOWN: u32 = u32::MAX;
        let predecessors: Vec<Vec<u32>> = self
            .order
            .iter()
            .map(|block| {
                self.predecessors[block.0 as usize]
                    .iter()
                    .filter_map(|&from| self.position(from))
                    .collect()
            })
            .collect();
        self.dominators = vec![UNKNOWN; self.order.len()];
        self.dominators[0] = 0;
        let mut changed = true;
        while changed {
            changed = false;
            for (position, sources) in predecessors.iter().enumerate().skip(1) {
                let mut dominator = UNKNOWN;
                for &from in sources {
                    if self.dominators[from as usize] == UNKNOWN {
                        continue;
                    }
                    dominator = if dominator == UNKNOWN {
                        from
                    } else {
                        self.common(dominator, from)
                    };
                }
                if self.dominators[position] != dominator {
                    self.dominators[position] = dominator;
                    changed = true;
                }
            }
        }
        for (position, sources) in predecessors.iter().enumerate() {
            let position = position as u32;
            for &from in sources {
                if from >= position && !self.dominates(position, from) {
                    return Err(Error::new(
                        Location::Block(self.order[position as usize]),
                        ErrorKind::IrreducibleControlFlow,
                    ));
                }
            }
        }
        Ok(())
    }

    fn common(&self, mut left: u32, mut right: u32) -> u32 {
        while left != right {
            while left > right {
                left = self.dominators[left as usize];
            }
            while right > left {
                right = self.dominators[right as usize];
            }
        }
        left
    }

    fn dominates(&self, above: u32, mut below: u32) -> bool {
        while below > above {
            below = self.dominators[below as usize];
        }
        below == above
    }

    fn locate(&mut self, shader: &Shader) -> Result<(), Error> {
        for &id in &self.order {
            let block = &shader.blocks[id.0 as usize];
            let mut define = |value: Value, site: Site, location: Location| {
                let slot = self
                    .sites
                    .get_mut(value.0 as usize)
                    .ok_or(Error::new(location, ErrorKind::UnknownValue(value)))?;
                if slot.is_some()
                    || shader.values[value.0 as usize].definition != Definition::Computed
                {
                    return Err(Error::new(location, ErrorKind::ResultMismatch));
                }
                *slot = Some(site);
                Ok(())
            };
            for (index, phi) in block.phis.iter().enumerate() {
                let site = Site::Phi {
                    block: id.0,
                    index: index as u32,
                };
                define(phi.result, site, Location::Block(id))?;
            }
            for (index, instruction) in block.instructions.iter().enumerate() {
                let index = index as u32;
                let site = Site::Instruction { block: id.0, index };
                for result in instruction.results() {
                    define(result, site, Location::Instruction { block: id, index })?;
                }
            }
        }
        Ok(())
    }

    fn check(&self, shader: &Shader) -> Result<(), Error> {
        for &id in &self.order {
            let block = &shader.blocks[id.0 as usize];
            self.check_phis(shader, id, block)?;
            for (index, instruction) in block.instructions.iter().enumerate() {
                let index = index as u32;
                let fail = |kind| Error::new(Location::Instruction { block: id, index }, kind);
                let types = rules::results(shader, &instruction.operation).map_err(fail)?;
                if !types
                    .iter()
                    .copied()
                    .eq(instruction.results().map(|result| shader.ty(result)))
                {
                    return Err(fail(ErrorKind::ResultMismatch));
                }
                let mut outcome = Ok(());
                instruction.operation.operands(|value| {
                    if outcome.is_ok() {
                        outcome = self.check_use(shader, value, id, index);
                    }
                });
                outcome.map_err(fail)?;
            }
            if let Some(Terminator::Branch { condition, .. }) = block.terminator {
                let fail = |kind| Error::new(Location::Block(id), kind);
                self.check_use(shader, condition, id, u32::MAX)
                    .map_err(fail)?;
                let found = shader.ty(condition);
                if found != Type::Bool {
                    return Err(fail(ErrorKind::TypeMismatch {
                        expected: Type::Bool,
                        found,
                    }));
                }
            }
        }
        Ok(())
    }

    fn check_phis(&self, shader: &Shader, id: BlockId, block: &Block) -> Result<(), Error> {
        let fail = |kind| Error::new(Location::Block(id), kind);
        for phi in &block.phis {
            let reachable = |from: &BlockId| {
                self.position
                    .get(from.0 as usize)
                    .is_some_and(Option::is_some)
            };
            let mut sources: Vec<BlockId> = phi
                .incoming
                .iter()
                .map(|&(from, _)| from)
                .filter(reachable)
                .collect();
            let mut expected = self.predecessors[id.0 as usize].clone();
            sources.sort_unstable();
            expected.sort_unstable();
            if sources != expected {
                return Err(fail(ErrorKind::PhiMismatch(phi.result)));
            }
            let expected = shader.ty(phi.result);
            for &(from, value) in phi.incoming.iter().filter(|(from, _)| reachable(from)) {
                self.check_use(shader, value, from, u32::MAX)
                    .map_err(fail)?;
                let found = shader.ty(value);
                if found != expected {
                    return Err(fail(ErrorKind::TypeMismatch { expected, found }));
                }
            }
        }
        Ok(())
    }

    fn check_use(
        &self,
        shader: &Shader,
        value: Value,
        block: BlockId,
        index: u32,
    ) -> Result<(), ErrorKind> {
        let info = shader
            .values
            .get(value.0 as usize)
            .ok_or(ErrorKind::UnknownValue(value))?;
        if info.definition != Definition::Computed {
            return Ok(());
        }
        let undominated = ErrorKind::UndominatedUse(value);
        let site = self.sites[value.0 as usize].ok_or(undominated)?;
        let dominated = match site {
            Site::Instruction {
                block: owner,
                index: defined,
            } if owner == block.0 => defined < index,
            _ => {
                let above = self.position[site.block() as usize].ok_or(undominated)?;
                let below = self.position(block).ok_or(undominated)?;
                self.dominates(above, below)
            }
        };
        if dominated { Ok(()) } else { Err(undominated) }
    }

    fn trace(&mut self, shader: &Shader) {
        let mut pending = Vec::new();
        for &id in &self.order {
            let block = &shader.blocks[id.0 as usize];
            for instruction in &block.instructions {
                if instruction.operation.has_effect() {
                    instruction.operation.operands(|value| pending.push(value));
                }
            }
            if let Some(Terminator::Branch { condition, .. }) = block.terminator {
                pending.push(condition);
            }
        }
        while let Some(value) = pending.pop() {
            if std::mem::replace(&mut self.live[value.0 as usize], true) {
                continue;
            }
            match self.sites[value.0 as usize] {
                Some(Site::Phi { block, index }) => {
                    let phi = &shader.blocks[block as usize].phis[index as usize];
                    pending.extend(
                        phi.incoming
                            .iter()
                            .filter(|(from, _)| self.position(*from).is_some())
                            .map(|&(_, value)| value),
                    );
                }
                Some(Site::Instruction { block, index }) => {
                    let instruction = &shader.blocks[block as usize].instructions[index as usize];
                    instruction.operation.operands(|value| pending.push(value));
                }
                None => {}
            }
        }
    }
}

fn interface(shader: &Shader) -> Result<(), Error> {
    let fail = |kind| Error::new(Location::Shader, kind);
    if let Stage::Compute { thread_group } = shader.stage {
        let threads = thread_group
            .iter()
            .try_fold(1_u32, |total, &size| total.checked_mul(size));
        if !threads.is_some_and(|threads| (1..=MAXIMUM_GROUP_THREADS).contains(&threads))
            || thread_group[2] > 128
        {
            return Err(fail(ErrorKind::InvalidThreadGroup));
        }
        if !shader.inputs.is_empty() || !shader.outputs.is_empty() {
            return Err(fail(ErrorKind::StageMismatch));
        }
    } else if shader.shared_words != 0 {
        return Err(fail(ErrorKind::InvalidSharedMemory));
    }
    if shader.shared_words > MAXIMUM_SHARED_WORDS {
        return Err(fail(ErrorKind::InvalidSharedMemory));
    }
    elements(shader.stage, &shader.inputs, true)?;
    elements(shader.stage, &shader.outputs, false)?;
    resources(shader)
}

fn elements(stage: Stage, elements: &[Element], input: bool) -> Result<(), Error> {
    let mut occupied = [0_u8; MAXIMUM_REGISTERS as usize];
    for (index, element) in elements.iter().enumerate() {
        let location = if input {
            Location::Input(index as u32)
        } else {
            Location::Output(index as u32)
        };
        let fail = |kind| Err(Error::new(location, kind));
        if !semantic(stage, element, input) {
            return fail(ErrorKind::InvalidSemantic);
        }
        if elements[..index].iter().any(|other| {
            other.index == element.index
                && other.semantic == element.semantic
                && (element.semantic != Semantic::Arbitrary
                    || other.name.eq_ignore_ascii_case(&element.name))
        }) {
            return fail(ErrorKind::InvalidSemantic);
        }
        let unallocated = matches!(
            element.semantic,
            Semantic::Depth
                | Semantic::DepthLessEqual
                | Semantic::DepthGreaterEqual
                | Semantic::StencilReference
                | Semantic::Coverage
        );
        let Some(register) = element.register else {
            if unallocated {
                continue;
            }
            return fail(ErrorKind::InvalidRegister);
        };
        if unallocated
            || register.row >= MAXIMUM_REGISTERS
            || !(1..=4).contains(&element.columns)
            || register.column + element.columns > 4
            || element.semantic == Semantic::Target
                && (u32::from(register.row) != element.index || register.column != 0)
        {
            return fail(ErrorKind::InvalidRegister);
        }
        let mask = ((1 << element.columns) - 1) << register.column;
        let row = &mut occupied[usize::from(register.row)];
        if *row & mask != 0 {
            return fail(ErrorKind::InvalidRegister);
        }
        *row |= mask;
    }
    Ok(())
}

fn semantic(stage: Stage, element: &Element, input: bool) -> bool {
    let single = element.columns == 1;
    let integral = element.component.ty() == Type::I32;
    let pixel = matches!(stage, Stage::Pixel { .. });
    let interpolated = pixel && input;
    let shape = match element.semantic {
        Semantic::Arbitrary => {
            !element.name.is_empty()
                && !element
                    .name
                    .get(..3)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("SV_"))
        }
        Semantic::VertexId | Semantic::InstanceId => {
            single && integral && input && stage == Stage::Vertex
        }
        Semantic::Position => !integral && element.columns == 4 && pixel == input,
        Semantic::RenderTargetArrayIndex | Semantic::ViewportArrayIndex => {
            single && integral && pixel == input
        }
        Semantic::ClipDistance | Semantic::CullDistance => !integral && pixel == input,
        Semantic::PrimitiveId | Semantic::IsFrontFace => single && integral && interpolated,
        Semantic::Target => pixel && !input && element.index < MAXIMUM_TARGETS,
        Semantic::Depth | Semantic::DepthLessEqual | Semantic::DepthGreaterEqual => {
            single && !integral && pixel && !input
        }
        Semantic::StencilReference | Semantic::Coverage => single && integral && pixel && !input,
    };
    let mode = element.interpolation;
    let constant = mode == Interpolation::Constant;
    let varying = if interpolated {
        mode != Interpolation::Undefined && (!integral || constant)
    } else {
        pixel || input || mode != Interpolation::Undefined
    };
    shape && varying && element.name.is_ascii() && !element.name.contains('\0')
}

fn resources(shader: &Shader) -> Result<(), Error> {
    for (index, resource) in shader.resources.iter().enumerate() {
        let location = Location::Resource(ResourceId(index as u32));
        let fail = |kind| Err(Error::new(location, kind));
        let last = match resource.count {
            Some(0) => None,
            Some(count) => resource.register.checked_add(count - 1),
            None => Some(u32::MAX),
        };
        let Some(last) = last else {
            return fail(ErrorKind::InvalidBinding);
        };
        if resource.space >= RESERVED_SPACES {
            return fail(ErrorKind::InvalidBinding);
        }
        let overlaps = shader.resources[..index].iter().any(|other| {
            let end = other
                .count
                .map_or(u32::MAX, |count| other.register + (count - 1));
            other.space == resource.space
                && other.kind.class() == resource.kind.class()
                && other.register <= last
                && resource.register <= end
        });
        if overlaps {
            return fail(ErrorKind::InvalidBinding);
        }
        let layout = match resource.kind {
            ResourceKind::ConstantBuffer { rows } => (1..=MAXIMUM_CONSTANT_ROWS).contains(&rows),
            ResourceKind::Buffer {
                layout: BufferLayout::Structured { stride },
                ..
            } => stride.is_multiple_of(4) && (4..=MAXIMUM_STRIDE).contains(&stride),
            ResourceKind::Buffer {
                layout: BufferLayout::Typed(texel),
                ..
            } => (1..=4).contains(&texel.count),
            ResourceKind::Texture {
                dimension,
                texel,
                access,
            } => {
                (1..=4).contains(&texel.count)
                    && (access == Access::Read
                        || !(dimension.is_cube() || dimension.is_multisample()))
            }
            _ => true,
        };
        if !layout {
            return fail(ErrorKind::InvalidLayout);
        }
    }
    Ok(())
}
