use std::collections::VecDeque;

pub(crate) const PACKET_BYTES: usize = 2048;
const PACKET_BITS: u32 = PACKET_BYTES as u32 * 8;
const HEADER_BITS: u32 = 32;
const FRAME_LENGTH_BITS: u32 = 15;
const CONTEXT_BYTES: u32 = 64;
const BLOCK_BYTES: usize = 256;
const BLOCK_SAMPLES: usize = BLOCK_BYTES / size_of::<i16>();
const SUBFRAME_SAMPLES: usize = 128;
const MAX_CONTEXTS: u32 = 8192;
const MAX_DECODE_SAMPLES: usize = 4096;
const MAX_PENDING_SAMPLES: usize = 8192;
const MAX_STEPS_PER_PUMP: usize = 4096;
const INPUT_INVALID: u32 = 0x24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DecoderError {
    Unavailable,
    InvalidData,
    OutputLimit,
    Failure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum XmaError {
    InvalidCommand,
    InvalidContext,
    Memory,
    MalformedInput,
    UnsupportedSeek,
    UnsupportedLoop,
    ResourceLimit,
    Decoder(DecoderError),
}

impl From<DecoderError> for XmaError {
    fn from(error: DecoderError) -> Self {
        Self::Decoder(error)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StreamFormat {
    pub(crate) sample_rate: u32,
    pub(crate) channels: u8,
}

pub(crate) trait PcmDecoder: Send {
    fn decode_packet(
        &mut self,
        packet: &[u8; PACKET_BYTES],
        output: &mut [i16],
    ) -> Result<usize, DecoderError>;
    fn receive(&mut self, output: &mut [i16]) -> Result<usize, DecoderError>;
    fn flush(&mut self, output: &mut [i16]) -> Result<usize, DecoderError>;
    fn reset(&mut self) -> Result<(), DecoderError>;
}

pub(crate) trait ApuMemory {
    fn read(&mut self, address: u32, destination: &mut [u8]) -> bool;
    fn write(&mut self, address: u32, source: &[u8]) -> bool;

    fn load_word(&mut self, address: u32) -> Option<u32> {
        if !address.is_multiple_of(4) {
            return None;
        }
        let mut bytes = [0; 4];
        self.read(address, &mut bytes)
            .then(|| u32::from_le_bytes(bytes))
    }

    fn update_word(&mut self, address: u32, mask: u32, value: u32) -> bool {
        let Some(old) = self.load_word(address) else {
            return false;
        };
        self.write(address, &((old & !mask) | (value & mask)).to_le_bytes())
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct PumpStats {
    pub(crate) active: usize,
    pub(crate) blocks_written: usize,
    pub(crate) packets_consumed: usize,
    pub(crate) samples_decoded: usize,
}

#[derive(Clone, Copy)]
struct Field {
    word: u32,
    mask: u32,
    shift: u32,
}

impl Field {
    const fn new(word: u32, shift: u32, width: u32) -> Self {
        Self {
            word,
            mask: ((1 << width) - 1) << shift,
            shift,
        }
    }

    fn get(self, words: &[u32; 10]) -> u32 {
        (words[self.word as usize] & self.mask) >> self.shift
    }
}

const PACKETS: [Field; 2] = [Field::new(0, 0, 12), Field::new(1, 0, 12)];
const LOOP_COUNT: Field = Field::new(0, 12, 8);
const VALID: Field = Field::new(0, 20, 2);
const RING_SIZE: Field = Field::new(0, 22, 5);
const WRITE_INDEX: Field = Field::new(0, 27, 5);
const LOOP_END_SUBFRAME: Field = Field::new(1, 12, 2);
const LOOP_START_SKIP: Field = Field::new(1, 17, 3);
const INITIAL_SKIP: Field = Field::new(1, 24, 3);
const RATE: Field = Field::new(1, 27, 2);
const CHANNELS: Field = Field::new(1, 29, 1);
const WRITABLE: Field = Field::new(1, 31, 1);
const INPUT_POSITION: Field = Field::new(2, 0, 26);
const INPUT_ERROR: Field = Field::new(2, 26, 6);
const LOOP_START: Field = Field::new(3, 0, 26);
const LOOP_END: Field = Field::new(4, 0, 26);
const CURRENT_INPUT: Field = Field::new(4, 31, 1);
const READ_INDEX: Field = Field::new(9, 0, 5);

#[derive(Clone, Copy)]
struct Context(u32);

impl Context {
    fn word_address(self, word: u32) -> Result<u32, XmaError> {
        self.0.checked_add(word * 4).ok_or(XmaError::Memory)
    }

    fn snapshot(self, memory: &mut impl ApuMemory) -> Result<[u32; 10], XmaError> {
        let mut words = [0; 10];
        for (index, word) in words.iter_mut().enumerate() {
            *word = memory
                .load_word(self.word_address(index as u32)?)
                .ok_or(XmaError::Memory)?;
        }
        Ok(words)
    }

    fn set(self, memory: &mut impl ApuMemory, field: Field, value: u32) -> Result<(), XmaError> {
        memory
            .update_word(
                self.word_address(field.word)?,
                field.mask,
                value << field.shift,
            )
            .then_some(())
            .ok_or(XmaError::Memory)
    }

    fn clear_input(self, memory: &mut impl ApuMemory, slot: usize) -> Result<(), XmaError> {
        self.set(memory, Field::new(0, 20 + slot as u32, 1), 0)?;
        self.set(memory, INPUT_POSITION, 0)
    }

    fn format(words: &[u32; 10]) -> StreamFormat {
        StreamFormat {
            sample_rate: [24_000, 32_000, 44_100, 48_000][RATE.get(words) as usize],
            channels: 1 + CHANNELS.get(words) as u8,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct InputBuffer {
    slot: usize,
    address: u32,
    packets: u32,
}

impl InputBuffer {
    fn from_context(words: &[u32; 10], slot: usize) -> Result<Self, XmaError> {
        let packets = PACKETS[slot].get(words);
        let address = words[5 + slot] & !(PACKET_BYTES as u32 - 1);
        if packets == 0 || address == 0 {
            return Err(XmaError::MalformedInput);
        }
        address
            .checked_add(packets * PACKET_BYTES as u32)
            .ok_or(XmaError::Memory)?;
        Ok(Self {
            slot,
            address,
            packets,
        })
    }

    fn packet_address(self, index: u32) -> Result<u32, XmaError> {
        if index >= self.packets {
            return Err(XmaError::MalformedInput);
        }
        self.address
            .checked_add(index * PACKET_BYTES as u32)
            .ok_or(XmaError::Memory)
    }

    fn read_header(
        self,
        memory: &mut impl ApuMemory,
        index: u32,
    ) -> Result<PacketHeader, XmaError> {
        let mut bytes = [0; 4];
        if !memory.read(self.packet_address(index)?, &mut bytes) {
            return Err(XmaError::Memory);
        }
        Ok(PacketHeader::parse(bytes))
    }

    fn successor(self, index: u32, header: PacketHeader) -> Option<u32> {
        let next = index + 1 + u32::from(header.skip);
        (next < self.packets).then_some(next)
    }

    fn seek_packet(self, memory: &mut impl ApuMemory, bit: u32) -> Result<u32, XmaError> {
        if bit < HEADER_BITS {
            return Ok(0);
        }
        let target = bit / PACKET_BITS;
        if bit % PACKET_BITS != HEADER_BITS || target >= self.packets {
            return Err(XmaError::UnsupportedSeek);
        }
        let mut index = 0;
        loop {
            let header = self.read_header(memory, index)?;
            if index == target {
                return if header.leading_bits == 0 && header.starts != 0 {
                    Ok(index)
                } else {
                    Err(XmaError::UnsupportedSeek)
                };
            }
            let Some(next) = self.successor(index, header) else {
                return Err(XmaError::UnsupportedSeek);
            };
            if next > target {
                return Err(XmaError::UnsupportedSeek);
            }
            index = next;
        }
    }
}

#[derive(Clone, Copy)]
struct PacketHeader {
    starts: u32,
    leading_bits: u32,
    skip: u8,
}

impl PacketHeader {
    fn parse(bytes: [u8; 4]) -> Self {
        let value = u32::from_be_bytes(bytes);
        Self {
            starts: value >> 26,
            leading_bits: (value >> 11) & 0x7fff,
            skip: value as u8,
        }
    }

    fn first_bit(self) -> Result<u32, XmaError> {
        let first = HEADER_BITS + self.leading_bits;
        if self.starts != 0 && first >= PACKET_BITS {
            return Err(XmaError::MalformedInput);
        }
        Ok(first)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Position {
    packet: u32,
    bit: u32,
}

impl Position {
    fn absolute(self) -> u32 {
        self.packet * PACKET_BITS + self.bit
    }
}

#[derive(Clone, Copy)]
enum Continuation {
    Payload(u32),
    LengthPrefix { prefix: u32, bits: u32 },
}

enum Extent<T> {
    Here(T),
    Continues(Continuation),
}

fn validate_length(length: u32) -> Result<u32, XmaError> {
    if length <= FRAME_LENGTH_BITS || length == 0x7fff {
        Err(XmaError::MalformedInput)
    } else {
        Ok(length)
    }
}

impl Continuation {
    fn consume(
        self,
        packet: &[u8; PACKET_BYTES],
        header: PacketHeader,
    ) -> Result<Option<Self>, XmaError> {
        let remaining = match self {
            Self::Payload(remaining) => remaining,
            Self::LengthPrefix { mut prefix, bits } => {
                for bit in HEADER_BITS..HEADER_BITS + FRAME_LENGTH_BITS - bits {
                    prefix = (prefix << 1)
                        | u32::from((packet[(bit / 8) as usize] >> (7 - bit % 8)) & 1);
                }
                validate_length(prefix)? - bits
            }
        };
        let consumed = remaining.min(PACKET_BITS - HEADER_BITS);
        let leftover = remaining - consumed;
        if header.starts != 0 && (leftover != 0 || consumed > header.leading_bits) {
            return Err(XmaError::MalformedInput);
        }
        Ok((leftover != 0).then_some(Self::Payload(leftover)))
    }
}

struct PacketReader<'a> {
    input: InputBuffer,
    index: u32,
    bytes: &'a [u8; PACKET_BYTES],
    header: PacketHeader,
}

#[derive(Clone, Copy)]
struct PacketFrames {
    first: Option<u32>,
    last: Option<u32>,
    last_end: Option<Position>,
    continuation: Option<Continuation>,
}

impl PacketReader<'_> {
    fn header_at(&self, memory: &mut impl ApuMemory, index: u32) -> Result<PacketHeader, XmaError> {
        if index == self.index {
            Ok(self.header)
        } else {
            self.input.read_header(memory, index)
        }
    }

    fn next_payload(
        &self,
        memory: &mut impl ApuMemory,
        position: Position,
    ) -> Result<Option<Position>, XmaError> {
        let header = self.header_at(memory, position.packet)?;
        Ok(self
            .input
            .successor(position.packet, header)
            .map(|packet| Position {
                packet,
                bit: HEADER_BITS,
            }))
    }

    fn advance(
        &self,
        memory: &mut impl ApuMemory,
        mut position: Position,
        mut bits: u32,
    ) -> Result<Extent<Position>, XmaError> {
        loop {
            let available = PACKET_BITS - position.bit;
            if bits <= available {
                position.bit += bits;
                return Ok(Extent::Here(position));
            }
            bits -= available;
            let Some(next) = self.next_payload(memory, position)? else {
                return Ok(Extent::Continues(Continuation::Payload(bits)));
            };
            position = next;
        }
    }

    fn length(
        &self,
        memory: &mut impl ApuMemory,
        mut position: Position,
    ) -> Result<Extent<u32>, XmaError> {
        let mut length = 0;
        for read in 0..FRAME_LENGTH_BITS {
            if position.bit == PACKET_BITS {
                let Some(next) = self.next_payload(memory, position)? else {
                    return Ok(Extent::Continues(Continuation::LengthPrefix {
                        prefix: length,
                        bits: read,
                    }));
                };
                position = next;
            }
            let offset = position.bit / 8;
            let byte = if position.packet == self.index {
                self.bytes[offset as usize]
            } else {
                let mut byte = [0];
                let address = self.input.packet_address(position.packet)? + offset;
                if !memory.read(address, &mut byte) {
                    return Err(XmaError::Memory);
                }
                byte[0]
            };
            length = (length << 1) | u32::from((byte >> (7 - position.bit % 8)) & 1);
            position.bit += 1;
        }
        Ok(Extent::Here(validate_length(length)?))
    }

    fn frames(&self, memory: &mut impl ApuMemory) -> Result<PacketFrames, XmaError> {
        let mut frames = PacketFrames {
            first: None,
            last: None,
            last_end: None,
            continuation: None,
        };
        if self.header.starts == 0 {
            return Ok(frames);
        }
        let mut start = Position {
            packet: self.index,
            bit: self.header.first_bit()?,
        };
        frames.first = Some(start.absolute());
        for index in 0..self.header.starts {
            frames.last = Some(start.absolute());
            let length = self.length(memory, start)?;
            let end = match length {
                Extent::Here(length) => self.advance(memory, start, length)?,
                Extent::Continues(pending) => Extent::Continues(pending),
            };
            if index + 1 == self.header.starts {
                match end {
                    Extent::Here(end) => {
                        if end.packet != self.index && end.bit != PACKET_BITS {
                            let continuation = self.header_at(memory, end.packet)?;
                            if continuation.starts != 0 && end.bit > continuation.first_bit()? {
                                return Err(XmaError::MalformedInput);
                            }
                        }
                        frames.last_end = Some(end);
                    }
                    Extent::Continues(pending) => frames.continuation = Some(pending),
                }
                break;
            }
            let Extent::Here(end) = end else {
                return Err(XmaError::MalformedInput);
            };
            if end.packet != self.index || end.bit >= PACKET_BITS {
                return Err(XmaError::MalformedInput);
            }
            start = end;
        }
        Ok(frames)
    }
}

#[derive(Clone, Copy)]
struct FeedPosition {
    input: InputBuffer,
    packet: u32,
}

#[derive(Clone, Copy)]
enum Phase {
    Running,
    DrainingInput { started: bool },
    DrainingLoop(FeedPosition),
    Starved,
}

struct Voice {
    format: StreamFormat,
    decoder: Option<Box<dyn PcmDecoder>>,
    pending: VecDeque<i16>,
    skip_samples: usize,
    source: Option<FeedPosition>,
    phase: Phase,
    incoming: Option<Continuation>,
    outgoing: Option<Continuation>,
}

enum Step {
    Idle,
    Progress,
    Block,
    Samples(usize),
    Packet(usize),
}

impl Voice {
    fn new(words: &[u32; 10]) -> Self {
        let format = Context::format(words);
        Self {
            format,
            decoder: None,
            pending: VecDeque::new(),
            skip_samples: INITIAL_SKIP.get(words) as usize
                * SUBFRAME_SAMPLES
                * usize::from(format.channels),
            source: None,
            phase: Phase::Running,
            incoming: None,
            outgoing: None,
        }
    }

    fn capacity(&self) -> usize {
        let channels = usize::from(self.format.channels);
        (MAX_PENDING_SAMPLES - self.pending.len()).min(MAX_DECODE_SAMPLES) / channels * channels
    }

    fn retain_samples(&mut self, output: &[i16], count: usize) -> Result<(), XmaError> {
        if count > output.len() || !count.is_multiple_of(usize::from(self.format.channels)) {
            return Err(DecoderError::Failure.into());
        }
        let skip = self.skip_samples.min(count);
        self.skip_samples -= skip;
        self.pending
            .try_reserve(count - skip)
            .map_err(|_| XmaError::ResourceLimit)?;
        self.pending.extend(&output[skip..count]);
        Ok(())
    }

    fn write_block(
        &mut self,
        context: Context,
        words: &[u32; 10],
        memory: &mut impl ApuMemory,
    ) -> Result<(), XmaError> {
        let size = RING_SIZE.get(words);
        let write = WRITE_INDEX.get(words) % size;
        let address = words[7]
            .checked_add(write * BLOCK_BYTES as u32)
            .ok_or(XmaError::Memory)?;
        let mut output = [0; BLOCK_BYTES];
        for (pair, sample) in output
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(self.pending.iter())
        {
            *pair = sample.to_le_bytes();
        }
        if !memory.write(address, &output) {
            return Err(XmaError::Memory);
        }
        let next = (write + 1) % size;
        context.set(memory, WRITE_INDEX, next)?;
        let read_word = memory
            .load_word(context.word_address(READ_INDEX.word)?)
            .ok_or(XmaError::Memory)?;
        let read = ((read_word & READ_INDEX.mask) >> READ_INDEX.shift) % size;
        if next == read {
            context.set(memory, WRITABLE, 0)?;
        }
        self.pending.drain(..self.pending.len().min(BLOCK_SAMPLES));
        Ok(())
    }

    fn select_input(
        &self,
        context: Context,
        words: &[u32; 10],
        memory: &mut impl ApuMemory,
    ) -> Result<Option<FeedPosition>, XmaError> {
        let valid = VALID.get(words);
        if valid == 0 {
            return Ok(None);
        }
        let mut slot = CURRENT_INPUT.get(words) as usize;
        let mut offset = INPUT_POSITION.get(words);
        if valid & (1 << slot) == 0 {
            slot ^= 1;
            offset = 0;
            context.set(memory, CURRENT_INPUT, slot as u32)?;
            context.set(memory, INPUT_POSITION, 0)?;
        }
        let input = InputBuffer::from_context(words, slot)?;
        let packet = if self.incoming.is_some() {
            let header = input.read_header(memory, 0)?;
            if offset > HEADER_BITS && (header.starts == 0 || offset != header.first_bit()?) {
                return Err(XmaError::UnsupportedSeek);
            }
            0
        } else {
            input.seek_packet(memory, offset)?
        };
        Ok(Some(FeedPosition { input, packet }))
    }

    fn loop_restart(
        &self,
        words: &[u32; 10],
        source: FeedPosition,
        frames: PacketFrames,
        memory: &mut impl ApuMemory,
    ) -> Result<Option<FeedPosition>, XmaError> {
        let loop_end = LOOP_END.get(words);
        if LOOP_COUNT.get(words) == 0 || loop_end == 0 {
            return Ok(None);
        }
        if loop_end / PACKET_BITS != source.packet {
            return Ok(None);
        }
        let same_packet_end = frames
            .last_end
            .is_some_and(|end| end.packet == source.packet);
        if frames.first.is_none()
            || frames.last != Some(loop_end)
            || !same_packet_end
            || LOOP_END_SUBFRAME.get(words) != 3
            || LOOP_START_SKIP.get(words) != 0
        {
            return Err(XmaError::UnsupportedLoop);
        }
        let start = LOOP_START.get(words);
        let packet = source.input.seek_packet(memory, start).map_err(|error| {
            if error == XmaError::UnsupportedSeek {
                XmaError::UnsupportedLoop
            } else {
                error
            }
        })?;
        if packet > source.packet {
            return Err(XmaError::UnsupportedLoop);
        }
        let restart_header = source.input.read_header(memory, packet)?;
        if restart_header.leading_bits != 0 || restart_header.starts == 0 {
            return Err(XmaError::UnsupportedLoop);
        }
        Ok(Some(FeedPosition {
            input: source.input,
            packet,
        }))
    }

    fn feed(
        &mut self,
        context: Context,
        words: &[u32; 10],
        source: FeedPosition,
        memory: &mut impl ApuMemory,
        create: &mut impl FnMut(StreamFormat) -> Result<Box<dyn PcmDecoder>, DecoderError>,
    ) -> Result<Step, XmaError> {
        if VALID.get(words) & (1 << source.input.slot) == 0
            || InputBuffer::from_context(words, source.input.slot)? != source.input
        {
            return Err(XmaError::MalformedInput);
        }
        let mut packet = [0; PACKET_BYTES];
        if !memory.read(source.input.packet_address(source.packet)?, &mut packet) {
            return Err(XmaError::Memory);
        }
        let header = PacketHeader::parse(packet[..4].try_into().unwrap());
        let reader = PacketReader {
            input: source.input,
            index: source.packet,
            bytes: &packet,
            header,
        };
        let frames = reader.frames(memory)?;
        if let Some(incoming) = self.incoming.take() {
            self.incoming = incoming.consume(&packet, header)?;
        }
        if self.outgoing.is_some() && frames.first.is_some() {
            return Err(XmaError::MalformedInput);
        }
        if let Some(continuation) = frames.continuation {
            self.outgoing = Some(continuation);
        }
        let restart = self.loop_restart(words, source, frames, memory)?;
        if restart.is_some() && (self.outgoing.is_some() || self.incoming.is_some()) {
            return Err(XmaError::UnsupportedLoop);
        }
        let capacity = self.capacity();
        if self.decoder.is_none() {
            self.decoder = Some(create(self.format)?);
        }
        let mut output = [0; MAX_DECODE_SAMPLES];
        let count = self
            .decoder
            .as_mut()
            .unwrap()
            .decode_packet(&packet, &mut output[..capacity])?;
        self.retain_samples(&output[..capacity], count)?;

        if let Some(restart) = restart {
            let loops = LOOP_COUNT.get(words);
            if loops != 255 {
                context.set(memory, LOOP_COUNT, loops - 1)?;
            }
            context.set(memory, INPUT_POSITION, LOOP_START.get(words))?;
            self.source = None;
            self.phase = Phase::DrainingLoop(restart);
        } else if let Some(packet) = source.input.successor(source.packet, header) {
            let next_header = source.input.read_header(memory, packet)?;
            let next_bit = if next_header.starts == 0 {
                HEADER_BITS
            } else {
                next_header.first_bit()?
            };
            context.set(memory, INPUT_POSITION, packet * PACKET_BITS + next_bit)?;
            self.source = Some(FeedPosition { packet, ..source });
        } else {
            context.clear_input(memory, source.input.slot)?;
            self.source = None;
            if self.outgoing.is_some() && self.incoming.is_some() {
                return Err(XmaError::MalformedInput);
            }
            self.incoming = self.outgoing.take().or(self.incoming);
            let valid_word = memory
                .load_word(context.word_address(VALID.word)?)
                .ok_or(XmaError::Memory)?;
            if valid_word & VALID.mask == 0 {
                context.set(memory, INPUT_ERROR, INPUT_INVALID)?;
                self.phase = Phase::DrainingInput { started: false };
            }
        }
        Ok(Step::Packet(count))
    }

    fn step(
        &mut self,
        context: Context,
        memory: &mut impl ApuMemory,
        create: &mut impl FnMut(StreamFormat) -> Result<Box<dyn PcmDecoder>, DecoderError>,
    ) -> Result<Step, XmaError> {
        let words = context.snapshot(memory)?;
        if Context::format(&words) != self.format {
            return Err(XmaError::InvalidContext);
        }
        if RING_SIZE.get(&words) == 0 {
            return Ok(Step::Idle);
        }
        if matches!(self.phase, Phase::DrainingInput { started: false }) && VALID.get(&words) != 0 {
            if INPUT_ERROR.get(&words) == INPUT_INVALID {
                context.set(memory, INPUT_ERROR, 0)?;
            }
            self.phase = Phase::Running;
        }
        let final_tail = matches!(self.phase, Phase::Starved) && !self.pending.is_empty();
        if self.pending.len() >= BLOCK_SAMPLES || final_tail {
            return if WRITABLE.get(&words) != 0 {
                self.write_block(context, &words, memory)?;
                Ok(Step::Block)
            } else {
                Ok(Step::Idle)
            };
        }

        if matches!(self.phase, Phase::Starved) {
            if VALID.get(&words) == 0 {
                return Ok(Step::Idle);
            }
            if let Some(decoder) = &mut self.decoder {
                decoder.reset()?;
            }
            if INPUT_ERROR.get(&words) == INPUT_INVALID {
                context.set(memory, INPUT_ERROR, 0)?;
            }
            self.phase = Phase::Running;
            return Ok(Step::Progress);
        }

        let capacity = self.capacity();
        if capacity == 0 {
            return Ok(Step::Idle);
        }
        if let Some(decoder) = &mut self.decoder {
            let mut output = [0; MAX_DECODE_SAMPLES];
            let count = decoder.receive(&mut output[..capacity])?;
            if count != 0 {
                self.retain_samples(&output[..capacity], count)?;
                return Ok(Step::Samples(count));
            }
        }

        match self.phase {
            Phase::Running => {
                let source = match self.source {
                    Some(source) => Some(source),
                    None => self.select_input(context, &words, memory)?,
                };
                if let Some(source) = source {
                    return self.feed(context, &words, source, memory, create);
                }
                context.set(memory, INPUT_ERROR, INPUT_INVALID)?;
                self.phase = Phase::DrainingInput { started: false };
                Ok(Step::Progress)
            }
            Phase::DrainingInput { .. } | Phase::DrainingLoop(_) => {
                if matches!(self.phase, Phase::DrainingInput { started: false })
                    && self.incoming.is_some()
                {
                    return Ok(Step::Idle);
                }
                if matches!(self.phase, Phase::DrainingInput { .. }) {
                    self.phase = Phase::DrainingInput { started: true };
                }
                let mut output = [0; MAX_DECODE_SAMPLES];
                let count = match &mut self.decoder {
                    Some(decoder) => decoder.flush(&mut output[..capacity])?,
                    None => 0,
                };
                if count != 0 {
                    self.retain_samples(&output[..capacity], count)?;
                    return Ok(Step::Samples(count));
                }
                if let Phase::DrainingLoop(restart) = self.phase {
                    if let Some(decoder) = &mut self.decoder {
                        decoder.reset()?;
                    }
                    self.source = Some(restart);
                    self.skip_samples = 0;
                    self.phase = Phase::Running;
                } else {
                    self.phase = Phase::Starved;
                }
                Ok(Step::Progress)
            }
            Phase::Starved => unreachable!(),
        }
    }
}

pub(crate) struct XmaEngine {
    context_base: u32,
    slots: Vec<Option<Voice>>,
    next_voice: usize,
}

impl XmaEngine {
    pub(crate) fn new(context_base: u32, count: u32) -> Result<Self, XmaError> {
        if count > MAX_CONTEXTS
            || (count != 0 && (context_base == 0 || !context_base.is_multiple_of(4)))
            || context_base.checked_add(count * CONTEXT_BYTES).is_none()
        {
            return Err(XmaError::InvalidContext);
        }
        let mut slots = Vec::new();
        slots
            .try_reserve_exact(count as usize)
            .map_err(|_| XmaError::ResourceLimit)?;
        slots.resize_with(count as usize, || None);
        Ok(Self {
            context_base,
            slots,
            next_voice: 0,
        })
    }

    fn context(&self, index: usize) -> Result<Context, XmaError> {
        if index >= self.slots.len() {
            return Err(XmaError::InvalidContext);
        }
        Ok(Context(self.context_base + index as u32 * CONTEXT_BYTES))
    }

    pub(crate) fn has_active_contexts(&self) -> bool {
        self.slots.iter().any(Option::is_some)
    }

    fn selected(&self, words: &[u32], batched: bool) -> Result<Vec<usize>, XmaError> {
        if words.is_empty() {
            return Err(XmaError::InvalidCommand);
        }
        let mut indices = Vec::new();
        let capacity = if batched {
            words.len().saturating_mul(32).min(self.slots.len())
        } else {
            1
        };
        indices
            .try_reserve_exact(capacity)
            .map_err(|_| XmaError::ResourceLimit)?;
        if !batched {
            let index = words[0] as usize;
            self.context(index)?;
            indices.push(index);
            return Ok(indices);
        }
        for (offset, &word) in words.iter().enumerate() {
            let mut bits = word;
            while bits != 0 {
                let bit = bits.trailing_zeros() as usize;
                let index = offset
                    .checked_mul(32)
                    .and_then(|base| base.checked_add(bit))
                    .ok_or(XmaError::InvalidContext)?;
                self.context(index)?;
                indices.push(index);
                bits &= bits - 1;
            }
        }
        Ok(indices)
    }

    pub(crate) fn command(
        &mut self,
        memory: &mut impl ApuMemory,
        command: u32,
        words: &[u32],
    ) -> Result<bool, XmaError> {
        match command {
            5 | 6 => {
                let selected = self.selected(words, command == 6)?;
                let mut prepared = Vec::new();
                prepared
                    .try_reserve_exact(selected.len())
                    .map_err(|_| XmaError::ResourceLimit)?;
                for index in selected {
                    let context = self.context(index)?;
                    prepared.push((index, context, Voice::new(&context.snapshot(memory)?)));
                }
                for (index, context, voice) in prepared {
                    context.set(memory, INPUT_ERROR, 0)?;
                    self.slots[index] = Some(voice);
                }
            }
            7 | 8 => {
                for index in self.selected(words, command == 8)? {
                    self.slots[index] = None;
                }
            }
            18 => {
                let [index, blocks, ..] = words else {
                    return Err(XmaError::InvalidCommand);
                };
                let context = self.context(*index as usize)?;
                let snapshot = context.snapshot(memory)?;
                let size = RING_SIZE.get(&snapshot).max(1);
                let read = (READ_INDEX.get(&snapshot) % size + blocks % size) % size;
                context.set(memory, READ_INDEX, read)?;
                if *blocks != 0 {
                    context.set(memory, WRITABLE, 1)?;
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub(crate) fn pump(
        &mut self,
        memory: &mut impl ApuMemory,
        create: &mut impl FnMut(StreamFormat) -> Result<Box<dyn PcmDecoder>, DecoderError>,
        block_budget: usize,
    ) -> Result<PumpStats, XmaError> {
        let mut stats = PumpStats {
            active: self.slots.iter().flatten().count(),
            ..Default::default()
        };
        if block_budget == 0 || stats.active == 0 {
            return Ok(stats);
        }
        let limit = block_budget
            .saturating_mul(16)
            .saturating_add(self.slots.len())
            .min(MAX_STEPS_PER_PUMP);
        let mut consecutive_idle = 0;
        let mut first_error = None;
        for _ in 0..limit {
            let index = self.next_voice;
            self.next_voice = (index + 1) % self.slots.len();
            let context = self.context(index)?;
            let step = match &mut self.slots[index] {
                Some(voice) => voice.step(context, memory, create),
                None => Ok(Step::Idle),
            };
            match step {
                Ok(Step::Idle) => {
                    consecutive_idle += 1;
                    if consecutive_idle >= self.slots.len() {
                        break;
                    }
                    continue;
                }
                Ok(Step::Progress) => {}
                Ok(Step::Block) => stats.blocks_written += 1,
                Ok(Step::Packet(samples)) => {
                    stats.packets_consumed += 1;
                    stats.samples_decoded += samples;
                }
                Ok(Step::Samples(samples)) => stats.samples_decoded += samples,
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                    let _ = context.set(memory, INPUT_ERROR, INPUT_INVALID);
                    self.slots[index] = None;
                }
            }
            consecutive_idle = 0;
            if stats.blocks_written >= block_budget {
                break;
            }
        }
        stats.active = self.slots.iter().flatten().count();
        first_error.map_or(Ok(stats), Err)
    }
}
