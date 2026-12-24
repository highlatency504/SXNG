use crate::error::ErrorKind;
use shader_compiler::shader::{
    AtomicTarget, Binary, BlockId, Conversion, Definition, FloatComparison, IntegerComparison,
    Operation, Stage, Terminator, Ternary, Type, Unary, Value,
};
use shader_compiler::{Builder, Shader};
use std::collections::HashMap;

pub(super) type Built<T = Value> = Result<T, ErrorKind>;

pub(super) struct Emit {
    b: Builder,
    scope: Vec<BlockId>,
    cache: HashMap<Operation, (BlockId, Vec<Value>)>,
    origins: HashMap<Value, Value>,
    pairs: HashMap<Value, [Value; 2]>,
    doubles: HashMap<Value, [Value; 2]>,
    halves: HashMap<Value, [Value; 2]>,
    conjunctions: HashMap<Value, [Value; 2]>,
}

pub(super) struct Guard {
    entry: BlockId,
    after: BlockId,
    depth: usize,
}

const fn is_repeatable(operation: &Operation) -> bool {
    !operation.has_effect()
        && !matches!(
            operation,
            Operation::LoadBuffer { .. } | Operation::LoadTexture { .. } | Operation::LoadShared(_)
        )
}

const fn mask(ty: Type) -> u64 {
    u64::MAX >> (64 - ty.bits())
}

const fn signed(bits: u64, ty: Type) -> i64 {
    let shift = 64 - ty.bits();
    (bits << shift) as i64 >> shift
}

fn fold(operation: Binary, a: u64, b: u64, ty: Type) -> Option<u64> {
    let amount = (b & u64::from(ty.bits() - 1)) as u32;
    let value = match operation {
        Binary::Add => a.wrapping_add(b),
        Binary::Subtract => a.wrapping_sub(b),
        Binary::Multiply => a.wrapping_mul(b),
        Binary::And => a & b,
        Binary::Or => a | b,
        Binary::Xor => a ^ b,
        Binary::ShiftLeft => a << amount,
        Binary::ShiftRight => a >> amount,
        Binary::SignedShiftRight => (signed(a, ty) >> amount) as u64,
        Binary::UnsignedMinimum => a.min(b),
        Binary::UnsignedMaximum => a.max(b),
        _ => return None,
    };
    Some(value & mask(ty))
}

fn compare(comparison: IntegerComparison, a: u64, b: u64, ty: Type) -> bool {
    let (x, y) = (signed(a, ty), signed(b, ty));
    match comparison {
        IntegerComparison::Equal => a == b,
        IntegerComparison::NotEqual => a != b,
        IntegerComparison::UnsignedGreater => a > b,
        IntegerComparison::UnsignedGreaterEqual => a >= b,
        IntegerComparison::UnsignedLess => a < b,
        IntegerComparison::UnsignedLessEqual => a <= b,
        IntegerComparison::SignedGreater => x > y,
        IntegerComparison::SignedGreaterEqual => x >= y,
        IntegerComparison::SignedLess => x < y,
        IntegerComparison::SignedLessEqual => x <= y,
    }
}

impl Emit {
    pub(super) fn new(stage: Stage) -> Self {
        Self {
            b: Builder::new(stage),
            scope: vec![Shader::ENTRY],
            cache: HashMap::new(),
            origins: HashMap::new(),
            pairs: HashMap::new(),
            doubles: HashMap::new(),
            halves: HashMap::new(),
            conjunctions: HashMap::new(),
        }
    }

    pub(super) const fn builder(&mut self) -> &mut Builder {
        &mut self.b
    }

    pub(super) fn finish(self) -> Shader {
        self.b.finish()
    }

    pub(super) const fn current(&self) -> BlockId {
        self.b.current()
    }

    pub(super) fn block(&mut self) -> BlockId {
        self.b.block()
    }

    pub(super) fn start(&mut self, block: BlockId) -> Built<()> {
        self.b.enter(block)?;
        self.scope.clear();
        self.scope.push(block);
        Ok(())
    }

    pub(super) fn terminate(&mut self, terminator: Terminator) {
        self.b.terminate(terminator);
    }

    pub(super) fn phi(&mut self, ty: Type) -> Value {
        self.b.phi(ty)
    }

    pub(super) fn incoming(&mut self, phi: Value, from: BlockId, value: Value) -> Built<()> {
        Ok(self.b.incoming(phi, from, value)?)
    }

    pub(super) fn run(&mut self, operation: Operation) -> Built<Vec<Value>> {
        if !is_repeatable(&operation) {
            return Ok(self.b.emit(operation)?);
        }
        if let Some((home, values)) = self.cache.get(&operation)
            && self.scope.contains(home)
        {
            return Ok(values.clone());
        }
        let values = self.b.emit(operation.clone())?;
        self.cache
            .insert(operation, (self.b.current(), values.clone()));
        Ok(values)
    }

    pub(super) fn values<const N: usize>(&mut self, operation: Operation) -> Built<[Value; N]> {
        let values = self.run(operation)?;
        let kind = shader_compiler::ErrorKind::ResultMismatch;
        values.try_into().map_err(|_| ErrorKind::Host(kind))
    }

    pub(super) fn value(&mut self, operation: Operation) -> Built {
        self.values::<1>(operation).map(|[value]| value)
    }

    pub(super) fn effect(&mut self, operation: Operation) -> Built<()> {
        self.b.emit(operation)?;
        Ok(())
    }

    pub(super) fn ty(&self, value: Value) -> Built<Type> {
        Ok(self.b.ty(value)?)
    }

    pub(super) fn known(&self, value: Value) -> Option<u64> {
        match self.b.definition(value) {
            Some(Definition::Constant(bits)) => Some(bits),
            _ => None,
        }
    }

    pub(super) fn is(&self, value: Value, constant: bool) -> bool {
        self.known(value) == Some(constant.into())
    }

    pub(super) fn word(&mut self, value: u32) -> Value {
        self.b.integer(value)
    }

    pub(super) fn bit(&mut self, value: bool) -> Value {
        self.b.boolean(value)
    }

    pub(super) fn float(&mut self, value: f32) -> Value {
        self.b.float(value)
    }

    pub(super) fn number(&mut self, ty: Type, value: f64) -> Value {
        let bits = match ty {
            Type::F64 => value.to_bits(),
            Type::F16 => u64::from(half_bits(value as f32)),
            _ => u64::from((value as f32).to_bits()),
        };
        self.b.constant(ty, bits)
    }

    pub(super) fn unary(&mut self, operation: Unary, value: Value) -> Built {
        self.value(Operation::Unary(operation, value))
    }

    pub(super) fn binary(&mut self, operation: Binary, a: Value, b: Value) -> Built {
        let ty = self.ty(a)?;
        if ty.is_float() {
            return self.value(Operation::Binary(operation, [a, b]));
        }
        let (left, right) = (self.known(a), self.known(b));
        if let (Some(left), Some(right)) = (left, right)
            && let Some(value) = fold(operation, left, right, ty)
        {
            return Ok(self.b.constant(ty, value));
        }
        let all = mask(ty);
        let commutes = matches!(
            operation,
            Binary::Add | Binary::Multiply | Binary::And | Binary::Or | Binary::Xor
        );
        let (a, b, right) = if commutes && left.is_some() {
            (b, a, left)
        } else {
            (a, b, right)
        };
        match (operation, right) {
            (
                Binary::Add
                | Binary::Subtract
                | Binary::Or
                | Binary::Xor
                | Binary::ShiftLeft
                | Binary::ShiftRight
                | Binary::SignedShiftRight,
                Some(0),
            )
            | (Binary::Multiply, Some(1)) => return Ok(a),
            (Binary::And | Binary::Multiply, Some(0)) => return Ok(b),
            (Binary::And, Some(value)) if value == all => return Ok(a),
            (Binary::Or, Some(value)) if value == all => return Ok(b),
            (Binary::And | Binary::Or, _) if a == b => return Ok(a),
            _ => {}
        }
        if ty == Type::Bool {
            let contains = |whole: Value, part: Value| {
                self.conjunctions
                    .get(&whole)
                    .is_some_and(|terms| terms.contains(&part))
            };
            match operation {
                Binary::Or if contains(a, b) => return Ok(b),
                Binary::Or if contains(b, a) => return Ok(a),
                Binary::And if contains(a, b) => return Ok(a),
                Binary::And if contains(b, a) => return Ok(b),
                _ => {}
            }
        }
        let value = self.value(Operation::Binary(operation, [a, b]))?;
        if ty == Type::Bool && operation == Binary::And {
            self.conjunctions.insert(value, [a, b]);
        }
        Ok(value)
    }

    pub(super) fn with(&mut self, operation: Binary, value: Value, constant: u64) -> Built {
        let ty = self.ty(value)?;
        let constant = self.b.constant(ty, constant);
        self.binary(operation, value, constant)
    }

    pub(super) fn add(&mut self, a: Value, b: Value) -> Built {
        self.binary(Binary::Add, a, b)
    }

    pub(super) fn subtract(&mut self, a: Value, b: Value) -> Built {
        self.binary(Binary::Subtract, a, b)
    }

    pub(super) fn multiply(&mut self, a: Value, b: Value) -> Built {
        self.binary(Binary::Multiply, a, b)
    }

    pub(super) fn and(&mut self, a: Value, b: Value) -> Built {
        self.binary(Binary::And, a, b)
    }

    pub(super) fn or(&mut self, a: Value, b: Value) -> Built {
        self.binary(Binary::Or, a, b)
    }

    pub(super) fn xor(&mut self, a: Value, b: Value) -> Built {
        self.binary(Binary::Xor, a, b)
    }

    pub(super) fn not(&mut self, value: Value) -> Built {
        self.with(Binary::Xor, value, u64::MAX)
    }

    pub(super) fn fused(&mut self, a: Value, b: Value, c: Value) -> Built {
        self.value(Operation::Ternary(Ternary::MultiplyAdd, [a, b, c]))
    }

    pub(super) fn select(&mut self, condition: Value, yes: Value, no: Value) -> Built {
        match self.known(condition) {
            Some(0) => return Ok(no),
            Some(_) => return Ok(yes),
            None if yes == no => return Ok(yes),
            None => {}
        }
        if self.ty(yes)? == Type::Bool {
            match (self.known(yes), self.known(no)) {
                (Some(1), Some(0)) => return Ok(condition),
                (Some(0), Some(1)) => return self.not(condition),
                (Some(1), None) => return self.or(condition, no),
                (None, Some(0)) => return self.and(condition, yes),
                _ => {}
            }
        }
        self.value(Operation::Select { condition, yes, no })
    }

    pub(super) fn integers(&mut self, comparison: IntegerComparison, a: Value, b: Value) -> Built {
        if let (Some(left), Some(right)) = (self.known(a), self.known(b)) {
            let ty = self.ty(a)?;
            return Ok(self.bit(compare(comparison, left, right, ty)));
        }
        self.value(Operation::CompareInteger(comparison, [a, b]))
    }

    pub(super) fn against(
        &mut self,
        comparison: IntegerComparison,
        value: Value,
        constant: u64,
    ) -> Built {
        let ty = self.ty(value)?;
        let constant = self.b.constant(ty, constant);
        self.integers(comparison, value, constant)
    }

    pub(super) fn nonzero(&mut self, value: Value) -> Built {
        self.against(IntegerComparison::NotEqual, value, 0)
    }

    pub(super) fn floats(&mut self, comparison: FloatComparison, a: Value, b: Value) -> Built {
        self.value(Operation::CompareFloat(comparison, [a, b]))
    }

    pub(super) fn convert(&mut self, conversion: Conversion, value: Value, ty: Type) -> Built {
        let from = self.ty(value)?;
        if from == ty {
            return Ok(value);
        }
        if let Some(bits) = self.known(value) {
            let folded = match conversion {
                Conversion::Truncate | Conversion::ZeroExtend | Conversion::Bitcast => Some(bits),
                Conversion::SignExtend => Some(signed(bits, from) as u64),
                _ => None,
            };
            if let Some(bits) = folded {
                return Ok(self.b.constant(ty, bits));
            }
        }
        self.value(Operation::Convert(conversion, value, ty))
    }

    pub(super) fn cast(&mut self, value: Value, ty: Type) -> Built {
        if self.ty(value)? == ty {
            return Ok(value);
        }
        if let Some(&origin) = self.origins.get(&value)
            && self.ty(origin)? == ty
        {
            return Ok(origin);
        }
        let cast = self.convert(Conversion::Bitcast, value, ty)?;
        self.origins.insert(cast, value);
        Ok(cast)
    }

    pub(super) fn extend(&mut self, value: Value, ty: Type, sign: bool) -> Built {
        let conversion = if sign {
            Conversion::SignExtend
        } else {
            Conversion::ZeroExtend
        };
        self.convert(conversion, value, ty)
    }

    pub(super) fn truncate(&mut self, value: Value, ty: Type) -> Built {
        self.convert(Conversion::Truncate, value, ty)
    }

    pub(super) fn wide(&mut self, [low, high]: [Value; 2]) -> Built {
        let low_wide = self.extend(low, Type::I64, false)?;
        let high_wide = self.extend(high, Type::I64, false)?;
        let shifted = self.with(Binary::ShiftLeft, high_wide, 32)?;
        let value = self.or(low_wide, shifted)?;
        self.pairs.insert(value, [low, high]);
        Ok(value)
    }

    pub(super) fn split(&mut self, value: Value) -> Built<[Value; 2]> {
        if let Some(&pair) = self.pairs.get(&value) {
            return Ok(pair);
        }
        let low = self.truncate(value, Type::I32)?;
        let high = self.with(Binary::ShiftRight, value, 32)?;
        Ok([low, self.truncate(high, Type::I32)?])
    }

    pub(super) fn double(&mut self, words: [Value; 2]) -> Built {
        if let [Some(low), Some(high)] = words.map(|word| self.known(word)) {
            return Ok(self.b.constant(Type::F64, high << 32 | low));
        }
        let value = self.value(Operation::JoinDouble(words))?;
        self.doubles.insert(value, words);
        Ok(value)
    }

    pub(super) fn split_double(&mut self, value: Value) -> Built<[Value; 2]> {
        if let Some(bits) = self.known(value) {
            return Ok([bits as u32, (bits >> 32) as u32].map(|word| self.word(word)));
        }
        if let Some(&words) = self.doubles.get(&value) {
            return Ok(words);
        }
        self.values(Operation::SplitDouble(value))
    }

    pub(super) fn half(&mut self, word: Value, high: bool) -> Built {
        if let Some(halves) = self.halves.get(&word) {
            return Ok(halves[usize::from(high)]);
        }
        let shifted = self.with(Binary::ShiftRight, word, if high { 16 } else { 0 })?;
        self.truncate(shifted, Type::I16)
    }

    pub(super) fn pack(&mut self, halves: [Value; 2]) -> Built {
        let mut bits = halves;
        for half in &mut bits {
            *half = self.cast(*half, Type::I16)?;
        }
        let low = self.extend(bits[0], Type::I32, false)?;
        let high = self.extend(bits[1], Type::I32, false)?;
        let high = self.with(Binary::ShiftLeft, high, 16)?;
        let word = self.or(low, high)?;
        self.halves.insert(word, bits);
        Ok(word)
    }

    pub(super) fn field(&mut self, word: Value, at: u32, width: u32, sign: bool) -> Built {
        let left = self.with(Binary::ShiftLeft, word, (32 - at - width).into())?;
        let operation = if sign {
            Binary::SignedShiftRight
        } else {
            Binary::ShiftRight
        };
        self.with(operation, left, (32 - width).into())
    }

    pub(super) fn implied(&self, value: Value, condition: Value) -> Value {
        match self.conjunctions.get(&value) {
            Some(&[term, other]) if other == condition => term,
            Some(&[other, term]) if other == condition => term,
            _ => value,
        }
    }

    pub(super) fn any(&mut self, value: Value) -> Built {
        if self.known(value).is_some() {
            return Ok(value);
        }
        self.value(Operation::AnyLane(value))
    }

    pub(super) fn open(&mut self, condition: Value) -> Built<Option<Guard>> {
        if self.is(condition, true) {
            return Ok(None);
        }
        let entry = self.b.current();
        let inside = self.b.block();
        let after = self.b.block();
        self.b.terminate(Terminator::Branch {
            condition,
            taken: inside,
            otherwise: after,
        });
        let depth = self.scope.len();
        self.enter(inside)?;
        Ok(Some(Guard {
            entry,
            after,
            depth,
        }))
    }

    pub(super) fn close(&mut self, guard: Option<Guard>, values: Vec<Value>) -> Built<Vec<Value>> {
        let Some(guard) = guard else {
            return Ok(values);
        };
        let last = self.b.current();
        self.b.terminate(Terminator::Jump(guard.after));
        self.scope.truncate(guard.depth);
        self.enter(guard.after)?;
        let mut merged = Vec::with_capacity(values.len());
        for value in values {
            let ty = self.ty(value)?;
            let zero = self.b.constant(ty, 0);
            let phi = self.b.phi(ty);
            self.b.incoming(phi, last, value)?;
            self.b.incoming(phi, guard.entry, zero)?;
            merged.push(phi);
        }
        Ok(merged)
    }

    pub(super) fn exchange(
        &mut self,
        target: AtomicTarget,
        update: impl FnOnce(&mut Self, Value) -> Built,
    ) -> Built {
        let entry = self.b.current();
        let header = self.b.block();
        let after = self.b.block();
        self.b.terminate(Terminator::Jump(header));
        self.enter(header)?;
        let expected = self.b.phi(Type::I32);
        let start = self.word(0);
        self.b.incoming(expected, entry, start)?;
        let value = update(self, expected)?;
        let found = self.value(Operation::CompareExchange {
            target,
            expected,
            value,
        })?;
        let done = self.integers(IntegerComparison::Equal, found, expected)?;
        let last = self.b.current();
        self.b.incoming(expected, last, found)?;
        self.b.terminate(Terminator::Branch {
            condition: done,
            taken: after,
            otherwise: header,
        });
        self.enter(after)?;
        Ok(found)
    }

    fn enter(&mut self, block: BlockId) -> Built<()> {
        self.b.enter(block)?;
        self.scope.push(block);
        Ok(())
    }
}

pub(super) fn half_bits(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = (bits >> 16 & 0x8000) as u16;
    let magnitude = bits & 0x7fff_ffff;
    if magnitude >= 0x7f80_0000 {
        return sign | 0x7c00 | u16::from(magnitude > 0x7f80_0000) << 9;
    }
    let scaled = f32::from_bits(magnitude);
    if scaled >= 65520.0 {
        return sign | 0x7c00;
    }
    if scaled < 6.103_515_6e-5 {
        return sign | (scaled * 16_777_216.0).round_ties_even() as u16;
    }
    let exponent = (magnitude >> 23) - 112;
    let mantissa = magnitude & 0x7f_ffff;
    let rounded = (exponent << 10 | mantissa >> 13)
        + u32::from(mantissa & 0x1fff > 0x1000 || mantissa & 0x3fff == 0x3000);
    sign | rounded as u16
}
