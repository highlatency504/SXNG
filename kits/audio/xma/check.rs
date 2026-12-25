#[allow(dead_code)]
mod xma {
    include!(env!("SXNG_XMA_SOURCE"));
}

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
use xma::{ApuMemory, DecoderError, PACKET_BYTES, PcmDecoder, StreamFormat, XmaEngine, XmaError};

const CONTEXT: u32 = 0x1000;
const INPUT_A: u32 = 0x10000;
const INPUT_B: u32 = 0x20000;
const OUTPUT: u32 = 0x4000;
const PACKET_BITS: u32 = PACKET_BYTES as u32 * 8;

struct Memory(Vec<u8>);

impl Memory {
    fn new() -> Self {
        Self(vec![0; 0x40000])
    }

    fn word(&self, voice: u32, word: u32) -> u32 {
        let address = (CONTEXT + voice * 64 + word * 4) as usize;
        u32::from_le_bytes(self.0[address..address + 4].try_into().unwrap())
    }

    fn set_word(&mut self, voice: u32, word: u32, value: u32) {
        let address = CONTEXT + voice * 64 + word * 4;
        assert!(self.write(address, &value.to_le_bytes()));
    }

    fn context(
        &mut self,
        voice: u32,
        packets_a: u32,
        packets_b: u32,
        ring_blocks: u32,
        channels: u8,
    ) {
        let valid = u32::from(packets_a != 0) | (u32::from(packets_b != 0) << 1);
        self.set_word(voice, 0, packets_a | (valid << 20) | (ring_blocks << 22));
        self.set_word(
            voice,
            1,
            packets_b | (3 << 27) | (u32::from(channels - 1) << 29) | (1 << 31),
        );
        self.set_word(voice, 5, INPUT_A);
        self.set_word(voice, 6, INPUT_B);
        self.set_word(voice, 7, OUTPUT + voice * 0x2000);
    }

    fn packet(&mut self, base: u32, index: u32, packet: &[u8; PACKET_BYTES]) {
        assert!(self.write(base + index * PACKET_BYTES as u32, packet));
    }

    fn pcm(&self, address: u32, samples: usize) -> Vec<i16> {
        let start = address as usize;
        self.0[start..start + samples * 2]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|bytes| i16::from_le_bytes(*bytes))
            .collect()
    }
}

impl ApuMemory for Memory {
    fn read(&mut self, address: u32, destination: &mut [u8]) -> bool {
        let start = address as usize;
        let Some(source) = start
            .checked_add(destination.len())
            .and_then(|end| self.0.get(start..end))
        else {
            return false;
        };
        destination.copy_from_slice(source);
        true
    }

    fn write(&mut self, address: u32, source: &[u8]) -> bool {
        let start = address as usize;
        let Some(destination) = start
            .checked_add(source.len())
            .and_then(|end| self.0.get_mut(start..end))
        else {
            return false;
        };
        destination.copy_from_slice(source);
        true
    }
}

fn set_bits(packet: &mut [u8; PACKET_BYTES], offset: u32, count: u32, value: u32) {
    for i in 0..count {
        let bit = offset + i;
        let byte = &mut packet[(bit / 8) as usize];
        let flag = 1 << (7 - bit % 8);
        if value >> (count - 1 - i) & 1 == 1 {
            *byte |= flag;
        } else {
            *byte &= !flag;
        }
    }
}

fn packet(tag: u8, frames: u32, prefix: u32, skip: u32) -> [u8; PACKET_BYTES] {
    let mut packet = [0; PACKET_BYTES];
    let header = frames << 26 | prefix << 11 | skip;
    packet[..4].copy_from_slice(&header.to_be_bytes());
    packet[120] = tag;
    for index in 0..frames {
        let at = 32 + prefix + index * 48;
        if at + 15 <= PACKET_BITS {
            set_bits(&mut packet, at, 15, 48);
        }
    }
    packet
}

#[derive(Default)]
struct Trace {
    packets: Vec<[u8; PACKET_BYTES]>,
    formats: Vec<StreamFormat>,
    resets: u32,
    flushes: u32,
}

#[derive(Clone, Copy)]
struct FixtureConfig {
    delay: usize,
    sample_limit: Option<usize>,
    tail: usize,
}

struct Fixture {
    trace: Arc<Mutex<Trace>>,
    format: StreamFormat,
    config: FixtureConfig,
    waiting: VecDeque<Vec<i16>>,
    ready: VecDeque<i16>,
    flushed: bool,
}

impl Fixture {
    fn emit(&mut self, output: &mut [i16]) -> usize {
        let count = self.ready.len().min(output.len());
        for sample in &mut output[..count] {
            *sample = self.ready.pop_front().unwrap();
        }
        count
    }
}

impl PcmDecoder for Fixture {
    fn decode_packet(
        &mut self,
        packet: &[u8; PACKET_BYTES],
        output: &mut [i16],
    ) -> Result<usize, DecoderError> {
        if !self.ready.is_empty() {
            return Err(DecoderError::OutputLimit);
        }
        self.trace.lock().unwrap().packets.push(*packet);
        let frames = u32::from_be_bytes(packet[..4].try_into().unwrap()) >> 26;
        let expected = frames as usize * 512 * usize::from(self.format.channels);
        let samples = expected.min(self.config.sample_limit.unwrap_or(usize::MAX));
        let tag = i16::from(packet[120]) * 100;
        self.waiting
            .push_back((0..samples).map(|index| tag + index as i16).collect());
        while self.waiting.len() > self.config.delay {
            self.ready.extend(self.waiting.pop_front().unwrap());
        }
        Ok(self.emit(output))
    }

    fn receive(&mut self, output: &mut [i16]) -> Result<usize, DecoderError> {
        Ok(self.emit(output))
    }

    fn flush(&mut self, output: &mut [i16]) -> Result<usize, DecoderError> {
        if !self.flushed {
            self.trace.lock().unwrap().flushes += 1;
            while let Some(pcm) = self.waiting.pop_front() {
                self.ready.extend(pcm);
            }
            self.ready
                .extend(std::iter::repeat_n(-900, self.config.tail));
            self.flushed = true;
        }
        Ok(self.emit(output))
    }

    fn reset(&mut self) -> Result<(), DecoderError> {
        self.trace.lock().unwrap().resets += 1;
        self.waiting.clear();
        self.ready.clear();
        self.flushed = false;
        Ok(())
    }
}

type Factory = Box<dyn FnMut(StreamFormat) -> Result<Box<dyn PcmDecoder>, DecoderError>>;

fn fixture(config: FixtureConfig) -> (Arc<Mutex<Trace>>, Factory) {
    let trace = Arc::new(Mutex::new(Trace::default()));
    let shared = trace.clone();
    let factory = move |format| {
        shared.lock().unwrap().formats.push(format);
        Ok(Box::new(Fixture {
            trace: shared.clone(),
            format,
            config,
            waiting: VecDeque::new(),
            ready: VecDeque::new(),
            flushed: false,
        }) as Box<dyn PcmDecoder>)
    };
    (trace, Box::new(factory))
}

fn config() -> FixtureConfig {
    FixtureConfig {
        delay: 0,
        sample_limit: None,
        tail: 0,
    }
}

fn error_word(memory: &Memory, voice: u32) -> u32 {
    memory.word(voice, 2) >> 26
}

fn valid(memory: &Memory, voice: u32) -> u32 {
    memory.word(voice, 0) >> 20 & 3
}

fn writable(memory: &Memory, voice: u32) -> bool {
    memory.word(voice, 1) >> 31 != 0
}

#[test]
fn command_masks_and_wrapping_read_index() {
    let mut memory = Memory::new();
    for voice in [0, 1, 32, 34] {
        memory.context(voice, 0, 0, 5, 1);
        memory.set_word(voice, 2, 0x9000_0000 | 32);
    }
    let mut engine = XmaEngine::new(CONTEXT, 35).unwrap();
    assert!(!engine.has_active_contexts());
    assert!(!engine.command(&mut memory, 99, &[]).unwrap());
    assert_eq!(
        engine.command(&mut memory, 5, &[]),
        Err(XmaError::InvalidCommand)
    );
    assert_eq!(
        engine.command(&mut memory, 6, &[1, 8]),
        Err(XmaError::InvalidContext)
    );
    assert!(!engine.has_active_contexts());
    assert_eq!(error_word(&memory, 0), 0x24);
    assert!(engine.command(&mut memory, 6, &[3, 5]).unwrap());
    assert!(engine.has_active_contexts());
    for voice in [0, 1, 32, 34] {
        assert_eq!(error_word(&memory, voice), 0);
        assert_eq!(memory.word(voice, 2) & 0x03ff_ffff, 32);
    }
    memory.set_word(1, 9, 0x8240_00fe);
    memory.set_word(1, 1, memory.word(1, 1) & !(1 << 31));
    assert!(engine.command(&mut memory, 18, &[1, u32::MAX]).unwrap());
    assert_eq!(memory.word(1, 9) & 31, 0);
    assert_eq!(memory.word(1, 9) & !31, 0x8240_00e0);
    assert!(writable(&memory, 1));
    assert!(engine.command(&mut memory, 8, &[3, 5]).unwrap());
    assert!(!engine.has_active_contexts());
    assert_eq!(
        XmaEngine::new(u32::MAX - 3, 1).err(),
        Some(XmaError::InvalidContext)
    );
}

#[test]
fn original_packets_delayed_decode_and_ring_wrap() {
    let mut memory = Memory::new();
    memory.context(0, 3, 0, 3, 1);
    memory.set_word(0, 1, memory.word(0, 1) | (1 << 24));
    memory.set_word(0, 0, memory.word(0, 0) | (2 << 27));
    memory.set_word(0, 9, 2);

    let mut first = packet(7, 1, PACKET_BITS - 32 - 6, 1);
    let skipped = packet(99, 1, 0, 0);
    let mut next = packet(9, 1, 24, 0);
    set_bits(&mut first, PACKET_BITS - 6, 6, 30 >> 9);
    set_bits(&mut next, 32, 9, 30 & 0x1ff);
    memory.packet(INPUT_A, 0, &first);
    memory.packet(INPUT_A, 1, &skipped);
    memory.packet(INPUT_A, 2, &next);
    let (trace, mut create) = fixture(FixtureConfig {
        delay: 1,
        ..config()
    });
    let mut engine = XmaEngine::new(CONTEXT, 1).unwrap();
    engine.command(&mut memory, 5, &[0]).unwrap();
    let stats = engine.pump(&mut memory, &mut create, 3).unwrap();
    assert_eq!(stats.packets_consumed, 2);
    assert_eq!(stats.blocks_written, 3);
    assert_eq!(valid(&memory, 0), 0);
    assert!(!writable(&memory, 0));
    assert_eq!(memory.word(0, 0) >> 27, 2);
    assert_eq!(
        memory.pcm(OUTPUT + 2 * 256, 128),
        (828..956).collect::<Vec<i16>>()
    );
    assert_eq!(memory.pcm(OUTPUT, 128), (956..1084).collect::<Vec<i16>>());
    assert_eq!(
        memory.pcm(OUTPUT + 256, 128),
        (1084..1212).collect::<Vec<i16>>()
    );
    assert_eq!(trace.lock().unwrap().packets, vec![first, next]);

    engine.command(&mut memory, 18, &[0, 3]).unwrap();
    let stats = engine.pump(&mut memory, &mut create, 3).unwrap();
    assert_eq!(stats.blocks_written, 3);
    assert_eq!(
        memory.pcm(OUTPUT + 2 * 256, 128),
        (900..1028).collect::<Vec<i16>>()
    );
    assert_eq!(memory.pcm(OUTPUT, 128), (1028..1156).collect::<Vec<i16>>());
    assert_eq!(
        memory.pcm(OUTPUT + 256, 128),
        (1156..1284).collect::<Vec<i16>>()
    );
    engine.command(&mut memory, 18, &[0, 3]).unwrap();
    assert_eq!(
        engine
            .pump(&mut memory, &mut create, 3)
            .unwrap()
            .blocks_written,
        1
    );
    assert_eq!(
        memory.pcm(OUTPUT + 2 * 256, 128),
        (1284..1412).collect::<Vec<i16>>()
    );
    assert_eq!(error_word(&memory, 0), 0x24);
    assert_eq!(
        trace.lock().unwrap().formats,
        vec![StreamFormat {
            sample_rate: 48_000,
            channels: 1
        }]
    );
    engine.command(&mut memory, 7, &[0]).unwrap();
    assert!(!engine.has_active_contexts());
}

#[test]
fn two_input_buffers_progress_before_pcm_and_refill() {
    let mut memory = Memory::new();
    memory.context(0, 1, 1, 16, 2);
    let a = packet(4, 1, 0, 0);
    let b = packet(5, 1, 0, 0);
    memory.packet(INPUT_A, 0, &a);
    memory.packet(INPUT_B, 0, &b);
    let (trace, mut create) = fixture(FixtureConfig {
        delay: 3,
        ..config()
    });
    let mut engine = XmaEngine::new(CONTEXT, 1).unwrap();
    engine.command(&mut memory, 5, &[0]).unwrap();
    let stats = engine.pump(&mut memory, &mut create, 16).unwrap();
    assert_eq!(stats.packets_consumed, 2);
    assert_eq!(stats.blocks_written, 16);
    assert_eq!(valid(&memory, 0), 0);
    assert_eq!(trace.lock().unwrap().packets, vec![a, b]);
    assert_eq!(trace.lock().unwrap().formats.len(), 1);
    assert_eq!(memory.pcm(OUTPUT, 1024), (400..1424).collect::<Vec<i16>>());
    assert_eq!(
        memory.pcm(OUTPUT + 2048, 1024),
        (500..1524).collect::<Vec<i16>>()
    );
    engine.command(&mut memory, 18, &[0, 16]).unwrap();
    assert_eq!(
        engine
            .pump(&mut memory, &mut create, 16)
            .unwrap()
            .blocks_written,
        0
    );
    assert_eq!(error_word(&memory, 0), 0x24);

    let c = packet(8, 1, 0, 0);
    memory.packet(INPUT_A, 0, &c);
    memory.set_word(0, 0, memory.word(0, 0) | (1 << 20));
    assert_eq!(
        engine
            .pump(&mut memory, &mut create, 16)
            .unwrap()
            .blocks_written,
        8
    );
    assert_eq!(trace.lock().unwrap().resets, 1);
    assert_eq!(memory.pcm(OUTPUT, 1024), (800..1824).collect::<Vec<i16>>());
    assert_eq!(valid(&memory, 0), 0);
}

#[test]
fn refill_before_drain_preserves_decoder_state() {
    let mut memory = Memory::new();
    memory.context(0, 1, 0, 1, 1);
    let a = packet(1, 1, 0, 0);
    let b = packet(2, 1, 0, 0);
    memory.packet(INPUT_A, 0, &a);
    memory.packet(INPUT_B, 0, &b);
    let (trace, mut create) = fixture(config());
    let mut engine = XmaEngine::new(CONTEXT, 1).unwrap();
    engine.command(&mut memory, 5, &[0]).unwrap();
    assert_eq!(
        engine
            .pump(&mut memory, &mut create, 1)
            .unwrap()
            .blocks_written,
        1
    );
    assert_eq!(valid(&memory, 0), 0);
    assert_eq!(error_word(&memory, 0), 0x24);

    memory.set_word(0, 1, memory.word(0, 1) | 1);
    memory.set_word(0, 0, memory.word(0, 0) | (1 << 21));
    for _ in 0..7 {
        engine.command(&mut memory, 18, &[0, 1]).unwrap();
        assert_eq!(
            engine
                .pump(&mut memory, &mut create, 1)
                .unwrap()
                .blocks_written,
            1
        );
    }
    assert_eq!(trace.lock().unwrap().packets, vec![a, b]);
    assert_eq!(trace.lock().unwrap().resets, 0);
    assert_eq!(trace.lock().unwrap().flushes, 0);
    engine.command(&mut memory, 18, &[0, 1]).unwrap();
    assert_eq!(
        engine
            .pump(&mut memory, &mut create, 1)
            .unwrap()
            .blocks_written,
        0
    );
    assert_eq!(trace.lock().unwrap().flushes, 1);
}

#[test]
fn split_frame_length_waits_for_next_guest_buffer() {
    let mut memory = Memory::new();
    memory.context(0, 1, 0, 12, 1);
    let mut first = packet(7, 1, PACKET_BITS - 32 - 6, 0);
    set_bits(&mut first, PACKET_BITS - 6, 6, 30 >> 9);
    let mut continued = packet(9, 1, 24, 0);
    set_bits(&mut continued, 32, 9, 30 & 0x1ff);
    memory.packet(INPUT_A, 0, &first);
    memory.packet(INPUT_B, 0, &continued);
    let (trace, mut create) = fixture(FixtureConfig {
        delay: 1,
        ..config()
    });
    let mut engine = XmaEngine::new(CONTEXT, 1).unwrap();
    engine.command(&mut memory, 5, &[0]).unwrap();
    let stats = engine.pump(&mut memory, &mut create, 12).unwrap();
    assert_eq!(stats.packets_consumed, 1);
    assert_eq!(stats.blocks_written, 0);
    assert_eq!(valid(&memory, 0), 0);
    assert_eq!(error_word(&memory, 0), 0x24);
    assert!(engine.has_active_contexts());
    assert_eq!(
        engine
            .pump(&mut memory, &mut create, 12)
            .unwrap()
            .blocks_written,
        0
    );
    assert_eq!(trace.lock().unwrap().flushes, 0);

    memory.set_word(0, 1, memory.word(0, 1) | 1);
    memory.set_word(0, 0, memory.word(0, 0) | (1 << 21));
    let stats = engine.pump(&mut memory, &mut create, 12).unwrap();
    assert_eq!(stats.packets_consumed, 1);
    assert_eq!(stats.blocks_written, 8);
    assert_eq!(trace.lock().unwrap().packets, vec![first, continued]);
    assert_eq!(trace.lock().unwrap().resets, 0);
    assert_eq!(trace.lock().unwrap().flushes, 1);
    assert_eq!(memory.pcm(OUTPUT, 512), (700..1212).collect::<Vec<i16>>());
    assert_eq!(
        memory.pcm(OUTPUT + 1024, 512),
        (900..1412).collect::<Vec<i16>>()
    );
}

#[test]
fn continuation_only_packet_finishes_cross_buffer_payload() {
    let mut memory = Memory::new();
    memory.context(0, 1, 1, 8, 1);
    let mut first = packet(4, 1, PACKET_BITS - 32 - 100, 0);
    set_bits(&mut first, PACKET_BITS - 100, 15, 200);
    let continuation = packet(8, 0, 100, 0);
    memory.packet(INPUT_A, 0, &first);
    memory.packet(INPUT_B, 0, &continuation);
    let (trace, mut create) = fixture(FixtureConfig {
        delay: 1,
        ..config()
    });
    let mut engine = XmaEngine::new(CONTEXT, 1).unwrap();
    engine.command(&mut memory, 5, &[0]).unwrap();
    let stats = engine.pump(&mut memory, &mut create, 8).unwrap();
    assert_eq!(stats.packets_consumed, 2);
    assert_eq!(stats.blocks_written, 4);
    assert_eq!(memory.pcm(OUTPUT, 512), (400..912).collect::<Vec<i16>>());
    assert_eq!(trace.lock().unwrap().packets, vec![first, continuation]);
    assert_eq!(trace.lock().unwrap().flushes, 1);
}

#[test]
fn starvation_tail_pads_once_and_rejects_bad_memory() {
    let mut memory = Memory::new();
    memory.context(0, 1, 0, 2, 1);
    memory.packet(INPUT_A, 0, &packet(3, 1, 0, 0));
    let (trace, mut create) = fixture(FixtureConfig {
        delay: 0,
        sample_limit: Some(75),
        tail: 13,
    });
    let mut engine = XmaEngine::new(CONTEXT, 1).unwrap();
    engine.command(&mut memory, 5, &[0]).unwrap();
    assert_eq!(
        engine
            .pump(&mut memory, &mut create, 4)
            .unwrap()
            .blocks_written,
        1
    );
    let pcm = memory.pcm(OUTPUT, 128);
    assert_eq!(&pcm[..75], &(300..375).collect::<Vec<i16>>());
    assert_eq!(&pcm[75..88], &[-900; 13]);
    assert_eq!(&pcm[88..], &[0; 40]);
    assert_eq!(
        engine
            .pump(&mut memory, &mut create, 4)
            .unwrap()
            .blocks_written,
        0
    );
    assert_eq!(trace.lock().unwrap().flushes, 1);
    assert_eq!(error_word(&memory, 0), 0x24);

    memory.set_word(0, 5, 0x80000000);
    memory.set_word(0, 0, memory.word(0, 0) | (1 << 20));
    assert_eq!(
        engine.pump(&mut memory, &mut create, 4),
        Err(XmaError::Memory)
    );
    assert!(!engine.has_active_contexts());
    assert_eq!(error_word(&memory, 0), 0x24);
}

#[test]
fn rejects_malformed_frame_counts_without_submitting() {
    let mut memory = Memory::new();
    memory.context(0, 1, 0, 4, 1);
    let mut broken = packet(1, 1, 0, 0);
    set_bits(&mut broken, 32, 15, 0);
    memory.packet(INPUT_A, 0, &broken);
    let (trace, mut create) = fixture(config());
    let mut engine = XmaEngine::new(CONTEXT, 1).unwrap();
    engine.command(&mut memory, 5, &[0]).unwrap();
    assert_eq!(
        engine.pump(&mut memory, &mut create, 4),
        Err(XmaError::MalformedInput)
    );
    assert!(trace.lock().unwrap().packets.is_empty());
    assert!(!engine.has_active_contexts());
    assert_eq!(error_word(&memory, 0), 0x24);
}

#[test]
fn malformed_continuation_does_not_consume_followup_packet() {
    let mut memory = Memory::new();
    memory.context(0, 1, 1, 8, 1);
    let mut first = packet(4, 1, PACKET_BITS - 32 - 40, 0);
    set_bits(&mut first, PACKET_BITS - 40, 15, 64);
    let overlapping = packet(8, 1, 8, 0);
    memory.packet(INPUT_A, 0, &first);
    memory.packet(INPUT_B, 0, &overlapping);
    let (trace, mut create) = fixture(FixtureConfig {
        delay: 1,
        ..config()
    });
    let mut engine = XmaEngine::new(CONTEXT, 1).unwrap();
    engine.command(&mut memory, 5, &[0]).unwrap();
    assert_eq!(
        engine.pump(&mut memory, &mut create, 8),
        Err(XmaError::MalformedInput)
    );
    assert_eq!(trace.lock().unwrap().packets, vec![first]);
    assert!(!engine.has_active_contexts());
    assert_eq!(error_word(&memory, 0), 0x24);
}

#[test]
fn invalid_context_fault_does_not_stop_other_voice() {
    let mut memory = Memory::new();
    memory.context(0, 1, 0, 4, 1);
    memory.context(1, 1, 0, 4, 1);
    memory.set_word(1, 5, INPUT_B);
    let mut broken = packet(1, 1, 0, 0);
    set_bits(&mut broken, 32, 15, 0);
    memory.packet(INPUT_A, 0, &broken);
    let good = packet(5, 1, 0, 0);
    memory.packet(INPUT_B, 0, &good);
    let (trace, mut create) = fixture(config());
    let mut engine = XmaEngine::new(CONTEXT, 2).unwrap();
    engine.command(&mut memory, 6, &[3]).unwrap();
    assert_eq!(
        engine.pump(&mut memory, &mut create, 4),
        Err(XmaError::MalformedInput)
    );
    assert_eq!(
        memory.pcm(OUTPUT + 0x2000, 512),
        (500..1012).collect::<Vec<i16>>()
    );
    assert_eq!(trace.lock().unwrap().packets, vec![good]);
    assert!(engine.has_active_contexts());
    assert_eq!(error_word(&memory, 0), 0x24);
    assert_eq!(engine.pump(&mut memory, &mut create, 4).unwrap().active, 1);
    engine.command(&mut memory, 7, &[1]).unwrap();
    assert!(!engine.has_active_contexts());
}

#[test]
fn packet_boundary_seek_and_loop() {
    let mut memory = Memory::new();
    memory.context(0, 2, 0, 16, 1);
    let first = packet(1, 1, 0, 0);
    let second = packet(3, 1, 0, 0);
    memory.packet(INPUT_A, 0, &first);
    memory.packet(INPUT_A, 1, &second);
    memory.set_word(0, 2, PACKET_BITS + 32);
    let (trace, mut create) = fixture(config());
    let mut engine = XmaEngine::new(CONTEXT, 1).unwrap();
    engine.command(&mut memory, 5, &[0]).unwrap();
    assert_eq!(
        engine
            .pump(&mut memory, &mut create, 16)
            .unwrap()
            .blocks_written,
        4
    );
    assert_eq!(trace.lock().unwrap().packets, vec![second]);
    assert_eq!(memory.pcm(OUTPUT, 512), (300..812).collect::<Vec<i16>>());
    engine.command(&mut memory, 7, &[0]).unwrap();

    memory.context(0, 1, 0, 20, 1);
    let looping = packet(6, 2, 0, 0);
    memory.packet(INPUT_A, 0, &looping);
    memory.set_word(0, 0, memory.word(0, 0) | (1 << 12));
    memory.set_word(0, 1, memory.word(0, 1) | (3 << 12));
    memory.set_word(0, 2, 0);
    memory.set_word(0, 3, 32);
    memory.set_word(0, 4, 80);
    memory.set_word(0, 9, 0);
    let (trace, mut create) = fixture(config());
    engine.command(&mut memory, 5, &[0]).unwrap();
    assert_eq!(
        engine
            .pump(&mut memory, &mut create, 20)
            .unwrap()
            .blocks_written,
        16
    );
    assert_eq!(memory.word(0, 0) >> 12 & 0xff, 0);
    assert_eq!(memory.pcm(OUTPUT, 1024), (600..1624).collect::<Vec<i16>>());
    assert_eq!(
        memory.pcm(OUTPUT + 2048, 1024),
        (600..1624).collect::<Vec<i16>>()
    );
    assert_eq!(trace.lock().unwrap().packets, vec![looping, looping]);
    assert_eq!(trace.lock().unwrap().resets, 1);
    engine.command(&mut memory, 7, &[0]).unwrap();

    memory.context(0, 1, 0, 4, 1);
    memory.set_word(0, 2, 35);
    memory.set_word(0, 4, 0);
    engine.command(&mut memory, 5, &[0]).unwrap();
    assert_eq!(
        engine.pump(&mut memory, &mut create, 4),
        Err(XmaError::UnsupportedSeek)
    );
    assert!(!engine.has_active_contexts());
}

#[test]
fn unsupported_frame_loop_completes_as_explicit_error() {
    let mut memory = Memory::new();
    memory.context(0, 1, 0, 8, 1);
    memory.packet(INPUT_A, 0, &packet(2, 2, 0, 0));
    memory.set_word(0, 0, memory.word(0, 0) | (2 << 12));
    memory.set_word(0, 1, memory.word(0, 1) | (3 << 12));
    memory.set_word(0, 3, 32);
    memory.set_word(0, 4, 32);
    let (trace, mut create) = fixture(config());
    let mut engine = XmaEngine::new(CONTEXT, 1).unwrap();
    engine.command(&mut memory, 5, &[0]).unwrap();
    assert_eq!(
        engine.pump(&mut memory, &mut create, 8),
        Err(XmaError::UnsupportedLoop)
    );
    assert!(!engine.has_active_contexts());
    assert!(trace.lock().unwrap().packets.is_empty());
}
