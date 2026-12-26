use std::{collections::HashMap, sync::Mutex};

use shader_translator::interface::StaticSampler;
use windows::Win32::Graphics::Direct3D12::*;

use super::{
    device::Device,
    object::{DEVICE, unsupported_slot},
};

const TAG: u32 = u32::from_le_bytes(*b"pMAS");
const FILTER_BITS: i32 = 0x1d5;
const ANISOTROPIC: i32 = 0x40;
const REDUCTION: i32 = 0x180;
const COMPARISON: i32 = 0x80;
const POINT_ANISOTROPIC: u32 = 2;
const MIP_NONE: u32 = 0;
const MIP_POINT: u32 = 1;
const MIP_LINEAR: u32 = 2;
const FORCE_UNNORMALIZED: u32 = 1 << 15;
const TRUNCATE_COORDINATES: u32 = (1 << 19) | (1 << 27);
const CHANGE_COLOR_TRANSFER: u32 = (1 << 20) | (1 << 31);
const DISABLE_CUBE_WRAP: u32 = 1 << 28;
const MIP_POINT_PRECLAMP: u32 = 1 << 28;
const DERIVATIVE_ADJUST: u32 = 1 << 31;
type Words = [u32; 13];
type ConsoleWords = [u32; 27];
pub(super) type SamplerRecord = [u32; 4];

const _: () = assert!(size_of::<D3D12_SAMPLER_DESC>() == size_of::<Words>());

#[derive(Default)]
struct Entries {
    indices: HashMap<Words, u32>,
    descs: Vec<Words>,
}

#[derive(Default)]
pub(super) struct SamplerBook(Mutex<Entries>);

impl SamplerBook {
    fn record(&self, words: Words) -> Option<SamplerRecord> {
        let mut entries = self.0.lock().ok()?;
        let index = match entries.indices.get(&words) {
            Some(index) => *index,
            None => {
                let index = u32::try_from(entries.descs.len()).ok()?;
                entries.indices.try_reserve(1).ok()?;
                entries.descs.try_reserve(1).ok()?;
                entries.descs.push(words);
                entries.indices.insert(words, index);
                index
            }
        };
        Some([TAG, index, 0, 0])
    }

    fn resolve(&self, record: SamplerRecord) -> Option<D3D12_SAMPLER_DESC> {
        let [TAG, index, 0, 0] = record else {
            return None;
        };
        let words = *self.0.lock().ok()?.descs.get(index as usize)?;
        Some(decode(&words))
    }
}

fn decode(words: &Words) -> D3D12_SAMPLER_DESC {
    unsafe {
        (&raw const *words)
            .cast::<D3D12_SAMPLER_DESC>()
            .read_unaligned()
    }
}

fn valid(desc: &D3D12_SAMPLER_DESC) -> bool {
    let filter = desc.Filter.0;
    let anisotropic = filter & ANISOTROPIC != 0;
    let compared = filter & REDUCTION == COMPARISON;
    filter & !FILTER_BITS == 0
        && (!anisotropic || (filter & 0x14 == 0x14 && (1..=16).contains(&desc.MaxAnisotropy)))
        && [desc.AddressU, desc.AddressV, desc.AddressW]
            .iter()
            .all(|mode| (1..=5).contains(&mode.0))
        && (i32::from(compared)..=8).contains(&desc.ComparisonFunc.0)
        && desc.MinLOD <= desc.MaxLOD
        && (![desc.AddressU, desc.AddressV, desc.AddressW]
            .contains(&D3D12_TEXTURE_ADDRESS_MODE_BORDER)
            || desc
                .BorderColor
                .iter()
                .all(|value| (0.0..=1.0).contains(value)))
        && ![desc.MipLODBias, desc.MinLOD, desc.MaxLOD]
            .iter()
            .chain(&desc.BorderColor)
            .any(|value| value.is_nan())
}

fn encode(desc: &D3D12_SAMPLER_DESC) -> Words {
    unsafe { (&raw const *desc).cast::<Words>().read_unaligned() }
}

fn console_desc(words: &ConsoleWords) -> Option<D3D12_SAMPLER_DESC> {
    let float = |index: usize| f32::from_bits(words[index]);
    let (magnify, minify, mip, reduction) = (words[1], words[2], words[3], words[5]);
    let (anisotropy, compare) = (words[13], words[16]);
    if magnify > 3 || minify > 3 || mip > MIP_LINEAR || reduction > 2 || compare > 8 {
        return None;
    }
    let single_tap = magnify == POINT_ANISOTROPIC && minify == POINT_ANISOTROPIC && anisotropy <= 1;
    let anisotropic = !single_tap && (magnify >= POINT_ANISOTROPIC || minify >= POINT_ANISOTROPIC);
    let linear = |filter: u32| u32::from(filter == 1 || filter == 3);
    let filter = if anisotropic {
        D3D12_FILTER_ANISOTROPIC.0 as u32
    } else {
        linear(minify) << 4 | linear(magnify) << 2 | u32::from(mip == MIP_LINEAR)
    };
    let reduction = match reduction {
        1 => D3D12_FILTER_REDUCTION_TYPE_MINIMUM.0 as u32,
        2 => D3D12_FILTER_REDUCTION_TYPE_MAXIMUM.0 as u32,
        _ => u32::from((2..=7).contains(&compare)),
    };
    let minimum = float(9);
    Some(D3D12_SAMPLER_DESC {
        Filter: D3D12_FILTER((reduction << 7 | filter) as i32),
        AddressU: D3D12_TEXTURE_ADDRESS_MODE(words[6] as i32),
        AddressV: D3D12_TEXTURE_ADDRESS_MODE(words[7] as i32),
        AddressW: D3D12_TEXTURE_ADDRESS_MODE(words[8] as i32),
        MipLODBias: (float(11) + float(12)).clamp(D3D12_MIP_LOD_BIAS_MIN, D3D12_MIP_LOD_BIAS_MAX),
        MaxAnisotropy: if anisotropic {
            anisotropy.clamp(1, 16)
        } else {
            1
        },
        ComparisonFunc: D3D12_COMPARISON_FUNC(compare.max(1) as i32),
        BorderColor: [float(17), float(18), float(19), float(20)],
        MinLOD: minimum,
        MaxLOD: if mip == MIP_NONE { minimum } else { float(10) },
    })
}

pub(super) fn packed_static(sampler: StaticSampler) -> Option<D3D12_STATIC_SAMPLER_DESC> {
    let [addressing, mip_limits, filtering, border] = sampler.words;
    let unsupported_addressing =
        FORCE_UNNORMALIZED | TRUNCATE_COORDINATES | CHANGE_COLOR_TRANSFER | DISABLE_CUBE_WRAP;
    if addressing & unsupported_addressing != 0 || filtering & DERIVATIVE_ADJUST != 0 {
        return None;
    }
    let address_u = packed_address(addressing & 7)?;
    let address_v = packed_address((addressing >> 3) & 7)?;
    let address_w = packed_address((addressing >> 6) & 7)?;
    let border_color =
        if [address_u, address_v, address_w].contains(&D3D12_TEXTURE_ADDRESS_MODE_BORDER) {
            match border >> 30 {
                0 => D3D12_STATIC_BORDER_COLOR_TRANSPARENT_BLACK,
                1 => D3D12_STATIC_BORDER_COLOR_OPAQUE_BLACK,
                2 => D3D12_STATIC_BORDER_COLOR_OPAQUE_WHITE,
                _ => return None,
            }
        } else {
            D3D12_STATIC_BORDER_COLOR_TRANSPARENT_BLACK
        };

    let filter_mode = (addressing >> 29) & 3;
    let reduction = match (filter_mode, sampler.comparison) {
        (0, false) => D3D12_FILTER_REDUCTION_TYPE_STANDARD,
        (0, true) => D3D12_FILTER_REDUCTION_TYPE_COMPARISON,
        (1, false) => D3D12_FILTER_REDUCTION_TYPE_MINIMUM,
        (2, false) => D3D12_FILTER_REDUCTION_TYPE_MAXIMUM,
        _ => return None,
    };
    let magnification = (filtering >> 20) & 3;
    let minification = (filtering >> 22) & 3;
    let mip = (filtering >> 26) & 3;
    let anisotropy_exponent = (addressing >> 9) & 7;
    if mip > MIP_LINEAR || anisotropy_exponent > 4 {
        return None;
    }
    let uses_anisotropy = magnification >= 2 || minification >= 2;
    let mip_bit = i32::from(mip == MIP_LINEAR);
    let base_filter = if uses_anisotropy {
        ANISOTROPIC | D3D12_FILTER_MIN_MAG_LINEAR_MIP_POINT.0 | mip_bit
    } else {
        (minification as i32) << 4 | (magnification as i32) << 2 | mip_bit
    };
    let min_lod = (mip_limits & 0x0fff) as f32 / 256.0;
    let max_lod = (mip_limits >> 12 & 0x0fff) as f32 / 256.0;
    let (min_lod, max_lod) = if mip == MIP_NONE {
        (0.0, 0.0)
    } else {
        (min_lod, max_lod)
    };
    let signed_bias = ((filtering << 18) as i32) >> 18;
    let mip_lod_bias = signed_bias as f32 / 256.0;
    let fractional_preclamp = mip == MIP_POINT
        && filtering & MIP_POINT_PRECLAMP != 0
        && (min_lod.fract() != 0.0 || max_lod.fract() != 0.0);
    if min_lod > max_lod
        || fractional_preclamp
        || !(D3D12_MIP_LOD_BIAS_MIN..=D3D12_MIP_LOD_BIAS_MAX).contains(&mip_lod_bias)
    {
        return None;
    }
    Some(D3D12_STATIC_SAMPLER_DESC {
        Filter: D3D12_FILTER(base_filter | reduction.0 << 7),
        AddressU: address_u,
        AddressV: address_v,
        AddressW: address_w,
        MipLODBias: mip_lod_bias,
        MaxAnisotropy: if uses_anisotropy {
            1 << anisotropy_exponent
        } else {
            1
        },
        ComparisonFunc: D3D12_COMPARISON_FUNC(
            D3D12_COMPARISON_FUNC_NEVER.0 + ((addressing >> 12) & 7) as i32,
        ),
        BorderColor: border_color,
        MinLOD: min_lod,
        MaxLOD: max_lod,
        ..Default::default()
    })
}

fn packed_address(mode: u32) -> Option<D3D12_TEXTURE_ADDRESS_MODE> {
    match mode {
        0 => Some(D3D12_TEXTURE_ADDRESS_MODE_WRAP),
        1 => Some(D3D12_TEXTURE_ADDRESS_MODE_MIRROR),
        2 => Some(D3D12_TEXTURE_ADDRESS_MODE_CLAMP),
        3 => Some(D3D12_TEXTURE_ADDRESS_MODE_MIRROR_ONCE),
        6 => Some(D3D12_TEXTURE_ADDRESS_MODE_BORDER),
        _ => None,
    }
}

fn write(device: &Device, words: Option<Words>, handle: usize) -> Option<()> {
    let words = words.filter(|words| valid(&decode(words)))?;
    let record = device.samplers.record(words)?;
    device.descriptors.write_sampler(handle, record)
}

pub(super) unsafe extern "system" fn create(
    parent: *mut Device,
    desc: *const Words,
    handle: usize,
) {
    let words = (!desc.is_null()).then(|| unsafe { desc.read_unaligned() });
    if write(unsafe { &*parent }, words, handle).is_none() {
        unsupported_slot::<DEVICE, 22>()
    }
}

pub(super) unsafe extern "system" fn create_x(
    parent: *mut Device,
    desc: *const ConsoleWords,
    handle: usize,
) {
    let words = (!desc.is_null())
        .then(|| unsafe { desc.read_unaligned() })
        .and_then(|words| console_desc(&words))
        .map(|desc| encode(&desc));
    if write(unsafe { &*parent }, words, handle).is_none() {
        unsupported_slot::<DEVICE, 61>()
    }
}

pub(super) fn native_heap(
    device: &Device,
    records: &[SamplerRecord],
) -> Option<ID3D12DescriptorHeap> {
    let desc = D3D12_DESCRIPTOR_HEAP_DESC {
        Type: D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER,
        NumDescriptors: records.len().try_into().ok()?,
        Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
        NodeMask: 1,
    };
    let heap: ID3D12DescriptorHeap = unsafe { device.host.CreateDescriptorHeap(&desc) }.ok()?;
    let mut at = unsafe { heap.GetCPUDescriptorHandleForHeapStart() };
    let step = unsafe { device.host.GetDescriptorHandleIncrementSize(desc.Type) } as usize;
    for &record in records {
        let sampler = device.samplers.resolve(record)?;
        unsafe { device.host.CreateSampler(&sampler, at) };
        at.ptr += step;
    }
    Some(heap)
}
