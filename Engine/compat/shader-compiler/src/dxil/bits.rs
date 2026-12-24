const END_BLOCK: u64 = 0;
const ENTER_BLOCK: u64 = 1;
const UNABBREVIATED_RECORD: u64 = 3;

struct OpenBlock {
    length_at: usize,
    outer_width: u32,
}

pub(super) struct BitWriter {
    bytes: Vec<u8>,
    pending: u64,
    used: u32,
    width: u32,
    open: Vec<OpenBlock>,
}

impl BitWriter {
    pub(super) fn new() -> Self {
        Self {
            bytes: b"BC\xc0\xde".to_vec(),
            pending: 0,
            used: 0,
            width: 2,
            open: Vec::new(),
        }
    }

    fn fixed(&mut self, value: u64, width: u32) {
        self.pending |= value << self.used;
        self.used += width;
        while self.used >= 8 {
            self.bytes.push(self.pending as u8);
            self.pending >>= 8;
            self.used -= 8;
        }
    }

    fn variable(&mut self, mut value: u64, width: u32) {
        let more = 1 << (width - 1);
        while value >= more {
            self.fixed(value & (more - 1) | more, width);
            value >>= width - 1;
        }
        self.fixed(value, width);
    }

    fn align(&mut self) {
        if self.used > 0 {
            self.fixed(0, 8 - self.used);
        }
        self.bytes.resize(self.bytes.len().next_multiple_of(4), 0);
    }

    pub(super) fn enter(&mut self, block: u32, width: u32) {
        self.fixed(ENTER_BLOCK, self.width);
        self.variable(block.into(), 8);
        self.variable(width.into(), 4);
        self.align();
        self.open.push(OpenBlock {
            length_at: self.bytes.len(),
            outer_width: self.width,
        });
        self.bytes.extend([0; 4]);
        self.width = width;
    }

    pub(super) fn leave(&mut self) {
        self.fixed(END_BLOCK, self.width);
        self.align();
        if let Some(block) = self.open.pop() {
            let start = block.length_at + 4;
            let words = ((self.bytes.len() - start) / 4) as u32;
            self.bytes[block.length_at..start].copy_from_slice(&words.to_le_bytes());
            self.width = block.outer_width;
        }
    }

    pub(super) fn record(&mut self, code: u32, operands: impl ExactSizeIterator<Item = u64>) {
        self.fixed(UNABBREVIATED_RECORD, self.width);
        self.variable(code.into(), 6);
        self.variable(operands.len() as u64, 6);
        for operand in operands {
            self.variable(operand, 6);
        }
    }

    pub(super) fn finish(mut self) -> Vec<u8> {
        self.align();
        self.bytes
    }
}
