use super::forms::{Forms, M0, SCALARS, VCC, scalar_index};
use crate::environment::Environment;
use shader_ir::instruction::{Attributes, Instruction, Operand, Select, Value, WaveSize};
use shader_ir::isa::{Encoding, Traits, op};
use shader_ir::{Program, Terminator};
use std::ops::Range;

pub(super) const SCC: usize = SCALARS;
pub(super) const EXEC: usize = SCC + 1;
pub(super) const VECTORS: usize = EXEC + 1;
pub(super) const OUTPUTS: usize = VECTORS + 256;
pub(super) const CHANNELS: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Set(Vec<u64>);

impl Set {
    fn new(size: usize) -> Self {
        Self(vec![0; size.div_ceil(64)])
    }

    pub(super) fn has(&self, index: usize) -> bool {
        self.0[index / 64] >> (index % 64) & 1 != 0
    }

    fn insert(&mut self, index: usize) {
        self.0[index / 64] |= 1 << (index % 64);
    }

    fn remove(&mut self, index: usize) {
        self.0[index / 64] &= !(1 << (index % 64));
    }

    fn extend(&mut self, other: &Self) -> bool {
        let mut changed = false;
        for (word, &other) in self.0.iter_mut().zip(&other.0) {
            changed |= other & !*word != 0;
            *word |= other;
        }
        changed
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.0.iter().enumerate().flat_map(|(index, &word)| {
            (0..64)
                .filter(move |bit| word >> bit & 1 != 0)
                .map(move |bit| index * 64 + bit)
        })
    }
}

pub(super) struct Flow {
    pub(super) order: Vec<usize>,
    pub(super) predecessors: Vec<Vec<usize>>,
    pub(super) successors: Vec<Vec<usize>>,
    pub(super) dominators: Vec<usize>,
    pub(super) forms: Vec<Forms>,
    pub(super) live: Vec<Set>,
    pub(super) phis: Vec<Vec<usize>>,
}

pub(super) fn registers(operand: &Operand) -> Range<usize> {
    let count = usize::from(operand.ty.registers());
    if let Some(index) = scalar_index(operand.value) {
        return index..(index + count).min(SCALARS);
    }
    match operand.value {
        Value::Vector(index) => {
            let first = VECTORS + usize::from(index);
            first..(first + count).min(OUTPUTS)
        }
        Value::Exec | Value::ExecHigh | Value::ExecZero => EXEC..EXEC + 1,
        Value::Scc => SCC..SCC + 1,
        Value::VccZero => VCC..VCC + 2,
        _ => 0..0,
    }
}

pub(super) const fn is_vector(instruction: &Instruction) -> bool {
    !matches!(
        instruction.encoding,
        Encoding::Sop1
            | Encoding::Sop2
            | Encoding::Sopk
            | Encoding::Sopc
            | Encoding::Sopp
            | Encoding::Smem
    )
}

fn is_partial(destination: &Operand) -> bool {
    destination.ty.registers() == 1
        && (destination.ty.bits * destination.ty.lanes < 32
            || destination.modifiers.select != Select::Full)
}

struct Access<'a> {
    environment: &'a Environment,
    program: &'a Program,
}

impl Access<'_> {
    fn backwards(&self, instruction: &Instruction, all_lanes: bool, live: &mut Set) {
        let vector = is_vector(instruction);
        let traits = instruction.traits;
        for destination in instruction.destinations.iter() {
            let kept = matches!(destination.value, Value::Vector(_))
                && (!all_lanes || is_partial(destination))
                || matches!(destination.value, Value::Exec | Value::ExecHigh)
                    && self.program.wave() == WaveSize::Wave64
                    && destination.ty.registers() == 1
                || traits.has(Traits::DST_IN);
            if !kept {
                registers(destination).for_each(|index| live.remove(index));
            }
        }
        if traits.has(Traits::SCC_OUT) {
            live.remove(SCC);
        }
        for operand in instruction.sources.iter() {
            registers(operand).for_each(|index| live.insert(index));
        }
        if traits.has(Traits::DST_IN) {
            for destination in instruction.destinations.iter() {
                registers(destination).for_each(|index| live.insert(index));
            }
        }
        for (flag, range) in [
            (Traits::SCC_IN, SCC..SCC + 1),
            (Traits::VCC_IN, VCC..VCC + 2),
            (Traits::M0_IN, M0..M0 + 1),
        ] {
            if traits.has(flag) {
                range.for_each(|index| live.insert(index));
            }
        }
        if vector || traits.any(Traits::EXEC_IN.with(Traits::EXEC_OUT)) {
            live.insert(EXEC);
        }
        if let Attributes::Image(image) = instruction.attributes {
            for address in image.addresses.iter() {
                live.insert(VECTORS + usize::from(address.register));
            }
        }
    }

    fn definitions(&self, instruction: &Instruction, defined: &mut Set) {
        for destination in instruction.destinations.iter() {
            registers(destination).for_each(|index| defined.insert(index));
        }
        if instruction.traits.has(Traits::SCC_OUT) {
            defined.insert(SCC);
        }
        if instruction.traits.has(Traits::EXEC_OUT) {
            defined.insert(EXEC);
        }
        if let Attributes::Export { target, .. } = instruction.attributes {
            for (index, output) in self.environment.outputs.iter().enumerate() {
                if output.slot.target() == target {
                    let first = OUTPUTS + index * CHANNELS;
                    (first..first + CHANNELS).for_each(|index| defined.insert(index));
                }
            }
        }
    }
}

impl Flow {
    pub(super) fn new(program: &Program, environment: &Environment) -> Self {
        let blocks = program.blocks();
        let mut successors = vec![vec![1]];
        let mut predecessors = vec![Vec::new(); blocks.len() + 1];
        predecessors[1].push(0);
        for (index, block) in blocks.iter().enumerate() {
            let mut targets: Vec<usize> = block
                .terminator
                .successors()
                .map(|id| id.0 as usize + 1)
                .collect();
            targets.dedup();
            for &target in &targets {
                predecessors[target].push(index + 1);
            }
            successors.push(targets);
        }
        let order = order(&successors);
        let dominators = dominators(&order, &predecessors);
        let mut flow = Self {
            order,
            predecessors,
            successors,
            dominators,
            forms: vec![Forms::default(); blocks.len() + 1],
            live: Vec::new(),
            phis: Vec::new(),
        };
        flow.solve_forms(program, environment);
        flow.solve_live(program, environment);
        flow.place(program, environment);
        flow
    }

    fn solve_forms(&mut self, program: &Program, environment: &Environment) {
        let mut exits: Vec<Option<Forms>> = vec![None; self.forms.len()];
        exits[0] = Some(Forms::initial(environment));
        loop {
            let mut changed = false;
            for &node in &self.order[1..] {
                let mut entries = self.predecessors[node]
                    .iter()
                    .filter_map(|&predecessor| exits[predecessor]);
                let Some(first) = entries.next() else {
                    continue;
                };
                let mut entry = entries.fold(first, |forms, exit| forms.join(&exit));
                if exits[node].is_some() {
                    entry = self.forms[node].join(&entry);
                    if entry == self.forms[node] {
                        continue;
                    }
                }
                self.forms[node] = entry;
                let block = &program.blocks()[node - 1];
                let exit = program
                    .body(block)
                    .iter()
                    .fold(entry, |forms, instruction| {
                        forms.step(instruction, environment, program.wave())
                    });
                exits[node] = Some(exit);
                changed = true;
            }
            if !changed {
                return;
            }
        }
    }

    fn solve_live(&mut self, program: &Program, environment: &Environment) {
        let size = OUTPUTS + environment.outputs.len() * CHANNELS;
        let access = Access {
            environment,
            program,
        };
        let coverage: Vec<Vec<bool>> = program
            .blocks()
            .iter()
            .enumerate()
            .map(|(index, block)| {
                let mut forms = self.forms[index + 1];
                program
                    .body(block)
                    .iter()
                    .map(|instruction| {
                        let all_lanes = forms.all_lanes();
                        forms = forms.step(instruction, environment, program.wave());
                        all_lanes
                    })
                    .collect()
            })
            .collect();
        self.live = vec![Set::new(size); self.forms.len()];
        loop {
            let mut changed = false;
            for &node in self.order.iter().rev() {
                let mut live = Set::new(size);
                for &successor in &self.successors[node] {
                    live.extend(&self.live[successor]);
                }
                if node > 0 {
                    let block = &program.blocks()[node - 1];
                    if block.terminator == Terminator::End {
                        (OUTPUTS..size).for_each(|index| live.insert(index));
                    }
                    if let Some(control) = block.control {
                        access.backwards(&program.instructions()[control], true, &mut live);
                    }
                    let body = program.body(block).iter().zip(&coverage[node - 1]);
                    for (instruction, &all_lanes) in body.rev() {
                        access.backwards(instruction, all_lanes, &mut live);
                    }
                }
                changed |= self.live[node].extend(&live);
            }
            if !changed {
                return;
            }
        }
    }

    fn place(&mut self, program: &Program, environment: &Environment) {
        let size = OUTPUTS + environment.outputs.len() * CHANNELS;
        let access = Access {
            environment,
            program,
        };
        let mut defined = vec![Set::new(size); self.forms.len()];
        for index in 0..environment.scalars.len() {
            defined[0].insert(index);
        }
        for index in 0..environment.vectors.len() {
            defined[0].insert(VECTORS + index);
        }
        defined[0].insert(EXEC);
        for (index, block) in program.blocks().iter().enumerate() {
            for instruction in program.body(block) {
                access.definitions(instruction, &mut defined[index + 1]);
            }
        }
        let frontiers = self.frontiers();
        let mut phis = vec![Set::new(size); self.forms.len()];
        let mut pending: Vec<usize> = self.order.clone();
        while let Some(node) = pending.pop() {
            for &join in &frontiers[node] {
                let mut incoming = defined[node].clone();
                for index in 0..incoming.0.len() {
                    incoming.0[index] &= self.live[join].0[index];
                }
                if phis[join].extend(&incoming) {
                    let placed = phis[join].clone();
                    defined[join].extend(&placed);
                    pending.push(join);
                }
            }
        }
        self.phis = phis.iter().map(|set| set.iter().collect()).collect();
    }

    fn frontiers(&self) -> Vec<Vec<usize>> {
        let mut frontiers = vec![Vec::new(); self.forms.len()];
        for &node in &self.order {
            if self.predecessors[node].len() < 2 {
                continue;
            }
            for &predecessor in &self.predecessors[node] {
                let mut runner = predecessor;
                while runner != self.dominators[node] {
                    if !frontiers[runner].contains(&node) {
                        frontiers[runner].push(node);
                    }
                    runner = self.dominators[runner];
                }
            }
        }
        frontiers
    }
}

fn order(successors: &[Vec<usize>]) -> Vec<usize> {
    let mut visited = vec![false; successors.len()];
    let mut stack = vec![(0, 0)];
    let mut order = Vec::with_capacity(successors.len());
    visited[0] = true;
    while let Some((node, next)) = stack.last_mut() {
        match successors[*node].get(*next) {
            Some(&target) => {
                *next += 1;
                if !visited[target] {
                    visited[target] = true;
                    stack.push((target, 0));
                }
            }
            None => {
                order.push(*node);
                stack.pop();
            }
        }
    }
    order.reverse();
    order
}

fn dominators(order: &[usize], predecessors: &[Vec<usize>]) -> Vec<usize> {
    let mut position = vec![usize::MAX; predecessors.len()];
    for (index, &node) in order.iter().enumerate() {
        position[node] = index;
    }
    let mut dominators = vec![usize::MAX; predecessors.len()];
    dominators[0] = 0;
    loop {
        let mut changed = false;
        for &node in &order[1..] {
            let mut known = predecessors[node]
                .iter()
                .copied()
                .filter(|&predecessor| dominators[predecessor] != usize::MAX);
            let Some(first) = known.next() else {
                continue;
            };
            let meet = known.fold(first, |mut a, mut b| {
                while a != b {
                    while position[a] > position[b] {
                        a = dominators[a];
                    }
                    while position[b] > position[a] {
                        b = dominators[b];
                    }
                }
                a
            });
            if dominators[node] != meet {
                dominators[node] = meet;
                changed = true;
            }
        }
        if !changed {
            return dominators;
        }
    }
}

pub(super) fn is_ignored(instruction: &Instruction) -> bool {
    matches!(
        instruction.opcode,
        op::S_NOP
            | op::S_WAKEUP
            | op::S_WAITCNT
            | op::S_WAITCNT_VMCNT
            | op::S_WAITCNT_EXPCNT
            | op::S_WAITCNT_LGKMCNT
            | op::S_WAITCNT_DEPCTR
            | op::S_VERSION
            | op::S_SLEEP
            | op::S_SETPRIO
            | op::S_ICACHE_INV
            | op::S_INCPERFLEVEL
            | op::S_DECPERFLEVEL
            | op::S_TTRACEDATA
            | op::S_TTRACEDATA_IMM
            | op::S_INST_PREFETCH
            | op::S_CLAUSE
            | op::S_DENORM_MODE
            | op::S_GL1_INV
            | op::S_DCACHE_INV
            | op::BUFFER_GL0_INV
            | op::BUFFER_GL1_INV
            | op::V_NOP
            | op::V_PIPEFLUSH
            | op::V_CLREXCP
    )
}
