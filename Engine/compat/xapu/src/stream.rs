use std::collections::VecDeque;

use opus_pure::{MAX_PACKET_SAMPLES, OpusDecoder, packet};
use windows_sys::Win32::Foundation::{E_FAIL, E_INVALIDARG, E_NOTIMPL, E_OUTOFMEMORY, S_OK};

use crate::{Memory, abi::*};

const SAMPLE_RATE: i32 = 48_000;
const MIN_RATIO: f32 = 0.125;
const MAX_RATIO: f32 = 8.0;
const BUFFER_LIMIT: usize = 65_536;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Decode,
    DecodeAndConvert,
    Convert,
}

impl Mode {
    pub(crate) fn from_request(request: ConnectRequest) -> Result<Self, i32> {
        match (request.operation, request.output_frames) {
            (1, 0) => Ok(Self::Decode),
            (2, 256 | 480 | 512 | 960 | 1024) => Ok(Self::DecodeAndConvert),
            (3, 256 | 480 | 512 | 960 | 1024) => Ok(Self::Convert),
            (1..=3, _) => Err(E_INVALIDARG),
            _ => Err(E_NOTIMPL),
        }
    }
}

pub(crate) struct Stream {
    channels: usize,
    decoder: Option<Box<OpusDecoder>>,
    scratch: Vec<f32>,
    converter: Option<RateConverter>,
}

type Frame = [f32; 2];

fn bounded_ratio(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(MIN_RATIO, MAX_RATIO)
    } else {
        fallback
    }
}

fn selected_frames(command: Processing, available: usize) -> (usize, usize) {
    let start = (command.skip_frames as usize).min(available);
    let count = (command.max_frames as usize).min(available - start);
    (start, count)
}

fn pcm_frame(samples: &[f32]) -> Frame {
    [samples[0], samples.get(1).copied().unwrap_or_default()]
}

fn byte_sample(bytes: &[u8], index: usize) -> f32 {
    let position = index * size_of::<f32>();
    f32::from_le_bytes(bytes[position..position + 4].try_into().unwrap())
}

fn pcm_from_bytes(bytes: &[u8], frames: usize, channels: usize, planar: bool, at: usize) -> Frame {
    if channels == 1 {
        [byte_sample(bytes, at), 0.0]
    } else if planar {
        [byte_sample(bytes, at), byte_sample(bytes, frames + at)]
    } else {
        [byte_sample(bytes, at * 2), byte_sample(bytes, at * 2 + 1)]
    }
}

impl Stream {
    pub(crate) fn new(mode: Mode, activation: Activation) -> Result<Self, i32> {
        let channels = activation.channels as usize;
        if !(1..=2).contains(&channels) {
            return Err(E_INVALIDARG);
        }
        let mut scratch = Vec::new();
        let decoder = if mode == Mode::Convert {
            None
        } else {
            let size = MAX_PACKET_SAMPLES * channels;
            scratch.try_reserve_exact(size).map_err(|_| E_OUTOFMEMORY)?;
            scratch.resize(size, 0.0);
            let decoder = OpusDecoder::new(SAMPLE_RATE, channels).map_err(|_| E_FAIL)?;
            Some(Box::new(decoder))
        };
        let converter =
            (mode != Mode::Decode).then(|| RateConverter::new(activation.initial_ratio));
        Ok(Self {
            channels,
            decoder,
            scratch,
            converter,
        })
    }

    pub(crate) fn reset(&mut self, decoder_only: bool) -> i32 {
        if let Some(decoder) = &mut self.decoder
            && decoder.reset_state().is_err()
        {
            return E_FAIL;
        }
        if !decoder_only && let Some(converter) = &mut self.converter {
            converter.reset();
        }
        S_OK
    }

    pub(crate) unsafe fn process(
        &mut self,
        memory: &Memory,
        options: u32,
        chunk: usize,
        command: Processing,
        completion: &mut Completion,
    ) -> i32 {
        completion.input_address = command.input_address;
        completion.input_size = command.input_size;
        completion.output_address = command.output_address;
        let Some(input) =
            (unsafe { memory.read_bytes(command.input_address, command.input_size as usize) })
        else {
            return E_INVALIDARG;
        };
        if !memory.contains(command.output_address, command.output_size as usize) {
            return E_INVALIDARG;
        }
        let planar_output = self.channels == 2 && options & PLANAR_OUTPUT != 0;
        if self.converter.is_none() {
            if input.is_empty() {
                return E_INVALIDARG;
            }
            let Some(decoder) = &mut self.decoder else {
                return E_FAIL;
            };
            let Ok(decoded) = decoder.decode(input, MAX_PACKET_SAMPLES, &mut self.scratch) else {
                return BAD_PACKET;
            };
            let (start, count) = selected_frames(command, decoded);
            let capacity = command.output_size as usize / (self.channels * 4);
            let count = count.min(capacity);
            let samples = &self.scratch[start * self.channels..(start + count) * self.channels];
            let address = command.output_address;
            unsafe {
                write_frames(
                    address,
                    self.channels,
                    planar_output,
                    count,
                    samples.chunks_exact(self.channels).map(pcm_frame),
                );
            }
            completion.frames = count as u32;
            completion.output_size = (count * self.channels * 4) as u32;
            return S_OK;
        }

        let converter = self.converter.as_mut().unwrap();
        let before = converter.input.len();
        let added = if let Some(decoder) = &mut self.decoder {
            if input.is_empty() {
                if command.header.flags & FLUSH == 0 {
                    return E_INVALIDARG;
                }
                0
            } else {
                let Ok(available) = packet::samples_48k(input) else {
                    return BAD_PACKET;
                };
                let (_, anticipated) = selected_frames(command, available);
                if let Err(error) = converter.reserve(anticipated) {
                    return error;
                }
                let Ok(decoded) = decoder.decode(input, MAX_PACKET_SAMPLES, &mut self.scratch)
                else {
                    return BAD_PACKET;
                };
                let (start, count) = selected_frames(command, decoded);
                if count > anticipated {
                    return BAD_PACKET;
                }
                let samples = &self.scratch[start * self.channels..(start + count) * self.channels];
                converter
                    .input
                    .extend(samples.chunks_exact(self.channels).map(pcm_frame));
                count
            }
        } else {
            let stride = self.channels * 4;
            if input.len() % stride != 0 {
                return E_INVALIDARG;
            }
            let frames = input.len() / stride;
            if let Err(error) = converter.reserve(frames) {
                return error;
            }
            let planar = self.channels == 2 && options & PLANAR_INPUT != 0;
            converter.input.extend(
                (0..frames).map(|at| pcm_from_bytes(input, frames, self.channels, planar, at)),
            );
            frames
        };
        if added == 0
            && let Err(error) = converter.reserve(0)
        {
            return error;
        }
        let used = converter.render(command.target_ratio, command.ramp);
        let ready = converter.output.len();
        let flush = command.header.flags & FLUSH != 0;
        let requested = if ready >= chunk {
            chunk
        } else if flush {
            ready
        } else {
            0
        };
        let capacity = command.output_size as usize / 4;
        let room = if planar_output {
            capacity.saturating_sub(chunk).min(chunk)
        } else {
            capacity / self.channels
        };
        let produced = requested.min(room);
        unsafe {
            write_frames(
                command.output_address,
                self.channels,
                planar_output,
                chunk,
                converter.output.drain(..produced),
            );
        }
        completion.frames = produced as u32;
        completion.output_size = if produced == 0 {
            0
        } else if planar_output {
            ((chunk + produced) * 4) as u32
        } else {
            (produced * self.channels * 4) as u32
        };
        let remaining = converter.output.len();
        completion.state_flags = if produced > 0 { OUTPUT_READY } else { 0 };
        completion.state_flags |= if remaining >= chunk {
            MORE_OUTPUT_AVAILABLE
        } else {
            NEED_MORE_INPUT
        };
        completion.state_data = saturate_u16(remaining)
            | (saturate_u16(used.min(before + added)) << 16)
            | (saturate_u16(converter.input.len()) << 48);
        completion.ratio = converter.ratio;
        S_OK
    }
}

fn saturate_u16(value: usize) -> u64 {
    value.min(u16::MAX as usize) as u64
}

unsafe fn write_frames(
    address: usize,
    channels: usize,
    planar: bool,
    plane_stride: usize,
    frames: impl Iterator<Item = Frame>,
) {
    for (index, frame) in frames.enumerate() {
        for (channel, sample) in frame.into_iter().take(channels).enumerate() {
            let sample_index = if planar {
                index + channel * plane_stride
            } else {
                index * channels + channel
            };
            unsafe {
                (address as *mut u8)
                    .add(sample_index * 4)
                    .cast::<[u8; 4]>()
                    .write_unaligned(sample.to_le_bytes())
            };
        }
    }
}

struct RateConverter {
    input: VecDeque<Frame>,
    output: VecDeque<Frame>,
    start_ratio: f32,
    ratio: f32,
    cursor: f64,
}

impl RateConverter {
    fn new(initial: f32) -> Self {
        let ratio = bounded_ratio(initial, 1.0);
        Self {
            input: VecDeque::new(),
            output: VecDeque::new(),
            start_ratio: ratio,
            ratio,
            cursor: 0.0,
        }
    }

    fn reset(&mut self) {
        self.input.clear();
        self.output.clear();
        self.cursor = 0.0;
        self.ratio = self.start_ratio;
    }

    fn reserve(&mut self, incoming: usize) -> Result<(), i32> {
        let total = self
            .input
            .len()
            .checked_add(incoming)
            .ok_or(E_OUTOFMEMORY)?;
        if total > BUFFER_LIMIT {
            return Err(QUEUE_FULL);
        }
        self.input
            .try_reserve(incoming)
            .map_err(|_| E_OUTOFMEMORY)?;
        let out_reserve = (total * 8).min(BUFFER_LIMIT - self.output.len());
        self.output
            .try_reserve(out_reserve)
            .map_err(|_| E_OUTOFMEMORY)?;
        Ok(())
    }

    fn render(&mut self, target: f32, ramp: f32) -> usize {
        let target = bounded_ratio(target, self.ratio);
        let step = if ramp.is_finite() { ramp.abs() } else { 0.0 };
        while self.output.len() < BUFFER_LIMIT {
            let left = self.cursor.floor() as usize;
            let (Some(a), Some(b)) = (self.input.get(left), self.input.get(left + 1)) else {
                break;
            };
            let t = (self.cursor - left as f64) as f32;
            self.output
                .push_back([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
            self.cursor += f64::from(self.ratio);
            let change = (target - self.ratio).clamp(-step, step);
            self.ratio = if step == 0.0 {
                target
            } else {
                self.ratio + change
            };
        }
        let used = (self.cursor.floor() as usize).min(self.input.len());
        self.input.drain(..used);
        self.cursor -= used as f64;
        used
    }
}
