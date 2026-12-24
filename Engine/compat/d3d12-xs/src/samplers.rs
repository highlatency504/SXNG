use std::{collections::HashMap, sync::Mutex};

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
type Words = [u32; 13];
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
        && ![desc.MipLODBias, desc.MinLOD, desc.MaxLOD]
            .iter()
            .chain(&desc.BorderColor)
            .any(|value| value.is_nan())
}

pub(super) unsafe extern "system" fn create(
    parent: *mut Device,
    desc: *const Words,
    handle: usize,
) {
    let device = unsafe { &*parent };
    let written = (!desc.is_null())
        .then(|| unsafe { desc.read_unaligned() })
        .filter(|words| valid(&decode(words)))
        .and_then(|words| device.samplers.record(words))
        .and_then(|record| device.descriptors.write_sampler(handle, record));
    if written.is_none() {
        unsupported_slot::<DEVICE, 22>()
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
