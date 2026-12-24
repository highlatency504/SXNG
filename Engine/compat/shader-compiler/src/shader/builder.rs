use super::{
    Binary, Block, BlockId, Conversion, Definition, Element, FloatComparison, Instruction,
    IntegerComparison, Operation, Phi, Resource, ResourceId, Shader, Stage, Terminator, Ternary,
    Type, Unary, Value, ValueInfo, rules,
};
use crate::error::{Error, ErrorKind, Location};
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct Builder {
    shader: Shader,
    interned: HashMap<(Type, Definition), Value>,
    phis: HashMap<Value, (BlockId, usize)>,
    current: BlockId,
}

impl Builder {
    pub fn new(stage: Stage) -> Self {
        Self {
            shader: Shader {
                stage,
                inputs: Vec::new(),
                outputs: Vec::new(),
                resources: Vec::new(),
                shared_words: 0,
                values: Vec::new(),
                blocks: vec![Block::default()],
            },
            interned: HashMap::new(),
            phis: HashMap::new(),
            current: Shader::ENTRY,
        }
    }

    pub fn input(&mut self, element: Element) -> u32 {
        self.shader.inputs.push(element);
        self.shader.inputs.len() as u32 - 1
    }

    pub fn output(&mut self, element: Element) -> u32 {
        self.shader.outputs.push(element);
        self.shader.outputs.len() as u32 - 1
    }

    pub fn resource(&mut self, resource: Resource) -> ResourceId {
        self.shader.resources.push(resource);
        ResourceId(self.shader.resources.len() as u32 - 1)
    }

    pub const fn shared_words(&mut self, words: u32) {
        self.shader.shared_words = words;
    }

    pub fn block(&mut self) -> BlockId {
        self.shader.blocks.push(Block::default());
        BlockId(self.shader.blocks.len() as u32 - 1)
    }

    pub const fn current(&self) -> BlockId {
        self.current
    }

    pub fn enter(&mut self, block: BlockId) -> Result<(), Error> {
        if self.shader.blocks.len() <= block.0 as usize {
            return Err(self.error(ErrorKind::UnknownBlock(block)));
        }
        self.current = block;
        Ok(())
    }

    pub fn constant(&mut self, ty: Type, bits: u64) -> Value {
        let mask = u64::MAX >> (64 - ty.bits());
        self.intern(ty, Definition::Constant(bits & mask))
    }

    pub fn boolean(&mut self, value: bool) -> Value {
        self.constant(Type::Bool, value.into())
    }

    pub fn integer(&mut self, value: u32) -> Value {
        self.constant(Type::I32, value.into())
    }

    pub fn float(&mut self, value: f32) -> Value {
        self.constant(Type::F32, value.to_bits().into())
    }

    pub fn ty(&self, value: Value) -> Result<Type, Error> {
        rules::ty(&self.shader, value).map_err(|kind| self.error(kind))
    }

    pub fn definition(&self, value: Value) -> Option<Definition> {
        self.shader
            .values
            .get(value.0 as usize)
            .map(|info| info.definition)
    }

    pub fn phi(&mut self, ty: Type) -> Value {
        let result = self.define(ty, Definition::Computed);
        let block = self.current;
        let phis = &mut self.block_mut().phis;
        phis.push(Phi {
            result,
            incoming: Vec::new(),
        });
        let index = phis.len() - 1;
        self.phis.insert(result, (block, index));
        result
    }

    pub fn incoming(&mut self, phi: Value, from: BlockId, value: Value) -> Result<(), Error> {
        match self.phis.get(&phi) {
            Some(&(block, index)) => {
                self.shader.blocks[block.0 as usize].phis[index]
                    .incoming
                    .push((from, value));
                Ok(())
            }
            None => Err(self.error(ErrorKind::PhiMismatch(phi))),
        }
    }

    pub fn emit(&mut self, operation: Operation) -> Result<Vec<Value>, Error> {
        let types = rules::results(&self.shader, &operation).map_err(|kind| self.error(kind))?;
        let start = self.shader.values.len() as u32;
        let values = types
            .into_iter()
            .map(|ty| self.define(ty, Definition::Computed))
            .collect();
        let results = start..self.shader.values.len() as u32;
        self.block_mut()
            .instructions
            .push(Instruction { operation, results });
        Ok(values)
    }

    pub fn values<const N: usize>(&mut self, operation: Operation) -> Result<[Value; N], Error> {
        let results = self.emit(operation)?;
        results
            .try_into()
            .map_err(|_| self.error(ErrorKind::ResultMismatch))
    }

    pub fn value(&mut self, operation: Operation) -> Result<Value, Error> {
        self.values::<1>(operation).map(|[value]| value)
    }

    pub fn unary(&mut self, operation: Unary, value: Value) -> Result<Value, Error> {
        self.value(Operation::Unary(operation, value))
    }

    pub fn binary(&mut self, operation: Binary, left: Value, right: Value) -> Result<Value, Error> {
        self.value(Operation::Binary(operation, [left, right]))
    }

    pub fn ternary(&mut self, operation: Ternary, values: [Value; 3]) -> Result<Value, Error> {
        self.value(Operation::Ternary(operation, values))
    }

    pub fn compare_integer(
        &mut self,
        comparison: IntegerComparison,
        left: Value,
        right: Value,
    ) -> Result<Value, Error> {
        self.value(Operation::CompareInteger(comparison, [left, right]))
    }

    pub fn compare_float(
        &mut self,
        comparison: FloatComparison,
        left: Value,
        right: Value,
    ) -> Result<Value, Error> {
        self.value(Operation::CompareFloat(comparison, [left, right]))
    }

    pub fn select(&mut self, condition: Value, yes: Value, no: Value) -> Result<Value, Error> {
        self.value(Operation::Select { condition, yes, no })
    }

    pub fn convert(
        &mut self,
        conversion: Conversion,
        value: Value,
        ty: Type,
    ) -> Result<Value, Error> {
        self.value(Operation::Convert(conversion, value, ty))
    }

    pub fn terminate(&mut self, terminator: Terminator) {
        self.block_mut().terminator = Some(terminator);
    }

    pub fn finish(self) -> Shader {
        self.shader
    }

    fn intern(&mut self, ty: Type, definition: Definition) -> Value {
        if let Some(&value) = self.interned.get(&(ty, definition)) {
            return value;
        }
        let value = self.define(ty, definition);
        self.interned.insert((ty, definition), value);
        value
    }

    fn define(&mut self, ty: Type, definition: Definition) -> Value {
        self.shader.values.push(ValueInfo { ty, definition });
        Value(self.shader.values.len() as u32 - 1)
    }

    fn block_mut(&mut self) -> &mut Block {
        &mut self.shader.blocks[self.current.0 as usize]
    }

    fn error(&self, kind: ErrorKind) -> Error {
        let index = self.shader.blocks[self.current.0 as usize]
            .instructions
            .len();
        Error::new(
            Location::Instruction {
                block: self.current,
                index: index as u32,
            },
            kind,
        )
    }
}
