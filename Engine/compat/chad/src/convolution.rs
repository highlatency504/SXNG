use std::{f64::consts::TAU, sync::OnceLock};
use windows_sys::Win32::Foundation::{E_INVALIDARG, E_OUTOFMEMORY};

const LAST_PARTITION_TAG: u32 = 0xffff_ace1;
const MAX_RESPONSE_WORDS: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Default)]
struct Complex {
    real: f32,
    imag: f32,
}

impl Complex {
    fn add(self, right: Self) -> Self {
        Self {
            real: self.real + right.real,
            imag: self.imag + right.imag,
        }
    }

    fn sub(self, right: Self) -> Self {
        Self {
            real: self.real - right.real,
            imag: self.imag - right.imag,
        }
    }

    fn mul(self, right: Self) -> Self {
        Self {
            real: self.real * right.real - self.imag * right.imag,
            imag: self.real * right.imag + self.imag * right.real,
        }
    }

    fn conjugate(self) -> Self {
        Self {
            real: self.real,
            imag: -self.imag,
        }
    }
}

struct FourierPlan {
    roots: Vec<Complex>,
    inverse_roots: Vec<Complex>,
    swaps: Vec<(usize, usize)>,
}

impl FourierPlan {
    fn new(size: usize) -> Self {
        let roots: Vec<_> = (0..size / 2)
            .map(|index| {
                let angle = -TAU * index as f64 / size as f64;
                let (imag, real) = angle.sin_cos();
                Complex {
                    real: real as f32,
                    imag: imag as f32,
                }
            })
            .collect();
        let inverse_roots = roots.iter().map(|root| root.conjugate()).collect();
        let shifts = usize::BITS - size.trailing_zeros();
        let swaps = (0..size)
            .filter_map(|index| {
                let reversed = index.reverse_bits() >> shifts;
                (reversed > index).then_some((index, reversed))
            })
            .collect();
        Self {
            roots,
            inverse_roots,
            swaps,
        }
    }

    fn transform(&self, values: &mut [Complex], inverse: bool) {
        let roots = if inverse {
            &self.inverse_roots
        } else {
            &self.roots
        };
        let size = values.len();
        let mut stride = 1;
        let mut width = size;
        while width > 1 {
            let half = width / 2;
            for block in values.chunks_exact_mut(width) {
                let (first, second) = block.split_at_mut(half);
                for (offset, (left, right)) in first.iter_mut().zip(second).enumerate() {
                    let a = *left;
                    let b = *right;
                    *left = a.add(b);
                    *right = a.sub(b).mul(roots[offset * stride]);
                }
            }
            width = half;
            stride *= 2;
        }
        for &(from, to) in &self.swaps {
            values.swap(from, to);
        }
    }
}

fn plan(frames: usize) -> &'static FourierPlan {
    static SMALL: OnceLock<FourierPlan> = OnceLock::new();
    static LARGE: OnceLock<FourierPlan> = OnceLock::new();
    match frames {
        512 => SMALL.get_or_init(|| FourierPlan::new(1024)),
        1024 => LARGE.get_or_init(|| FourierPlan::new(2048)),
        _ => unreachable!(),
    }
}

fn zero_buffer<T: Clone + Default>(len: usize) -> Result<Vec<T>, i32> {
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(len).map_err(|_| E_OUTOFMEMORY)?;
    buffer.resize(len, T::default());
    Ok(buffer)
}

fn finite(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

pub(super) struct PartitionedResponse {
    frames: usize,
    partitions: usize,
    coefficients: Vec<Complex>,
    recent_inputs: Vec<Complex>,
    next_input: usize,
    quiet_blocks: usize,
    spectrum: Vec<Complex>,
    result: Vec<f32>,
    fourier: &'static FourierPlan,
}

impl PartitionedResponse {
    pub(super) fn valid_word_count(frames: usize, words: usize) -> bool {
        matches!(frames, 512 | 1024)
            && words <= MAX_RESPONSE_WORDS
            && words.is_multiple_of(frames * 2)
    }

    pub(super) fn new(frames: usize, words: &[f32]) -> Result<Self, i32> {
        if !Self::valid_word_count(frames, words.len()) {
            return Err(E_INVALIDARG);
        }
        let width = frames * 2;
        let mut partitions = words.len() / width;
        if partitions != 0 && words[(partitions - 1) * width].to_bits() == LAST_PARTITION_TAG {
            partitions -= 1;
        }
        while partitions != 0
            && words[(partitions - 1) * width..partitions * width]
                .iter()
                .all(|&word| finite(word) == 0.0)
        {
            partitions -= 1;
        }
        let bins = partitions * frames;
        let mut coefficients: Vec<Complex> = zero_buffer(bins)?;
        for (destination, pair) in coefficients.iter_mut().zip(words.as_chunks::<2>().0) {
            *destination = Complex {
                real: finite(pair[0]),
                imag: finite(pair[1]),
            };
        }
        Ok(Self {
            frames,
            partitions,
            coefficients,
            recent_inputs: zero_buffer(bins)?,
            next_input: 0,
            quiet_blocks: partitions,
            spectrum: zero_buffer(width)?,
            result: zero_buffer(frames)?,
            fourier: plan(frames),
        })
    }

    pub(super) fn render(&mut self, input: &[f32], gains: [f32; 2]) -> &[f32] {
        if self.partitions == 0 {
            self.result.fill(0.0);
            return &self.result;
        }

        let frames = self.frames;
        let index = self.next_input;
        self.next_input = (index + 1) % self.partitions;
        let offset = index * frames;
        let saved = &mut self.recent_inputs[offset..offset + frames];
        let silent = input.iter().all(|&sample| finite(sample) == 0.0);
        if silent {
            saved.fill(Complex::default());
            self.quiet_blocks = self.quiet_blocks.saturating_add(1);
            if self.quiet_blocks >= self.partitions {
                self.result.fill(0.0);
                return &self.result;
            }
        } else {
            self.quiet_blocks = 0;
            self.spectrum.fill(Complex::default());
            for (bin, &sample) in self.spectrum.iter_mut().zip(input) {
                bin.real = finite(sample);
            }
            self.fourier.transform(&mut self.spectrum, false);
            saved.copy_from_slice(&self.spectrum[..frames]);
        }

        self.spectrum.fill(Complex::default());
        let low_bins = &mut self.spectrum[..frames];
        for (delay, coefficient) in self.coefficients.chunks_exact(frames).enumerate() {
            let past = (index + self.partitions - delay) % self.partitions;
            let earlier = &self.recent_inputs[past * frames..(past + 1) * frames];
            for ((output, &filter), &recorded) in low_bins.iter_mut().zip(coefficient).zip(earlier)
            {
                *output = output.add(filter.mul(recorded));
            }
        }
        self.spectrum[0].imag = 0.0;
        let width = self.spectrum.len();
        for bin in 1..frames {
            self.spectrum[width - bin] = self.spectrum[bin].conjugate();
        }
        self.fourier.transform(&mut self.spectrum, true);

        let gain_step = (gains[1] - gains[0]) / frames as f32;
        let normalization = 2.0 / width as f32;
        for (index, (destination, sample)) in self
            .result
            .iter_mut()
            .zip(&self.spectrum[frames..])
            .enumerate()
        {
            let gain = gains[0] + index as f32 * gain_step;
            *destination = finite(sample.real * normalization * gain);
        }
        &self.result
    }
}
