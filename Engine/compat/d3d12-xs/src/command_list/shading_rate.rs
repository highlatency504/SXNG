use windows::{
    Win32::Graphics::Direct3D12::{
        D3D12_FEATURE_D3D12_OPTIONS6, D3D12_FEATURE_D3D12_OPTIONS10,
        D3D12_FEATURE_DATA_D3D12_OPTIONS6, D3D12_FEATURE_DATA_D3D12_OPTIONS10, D3D12_SHADING_RATE,
        D3D12_SHADING_RATE_1X1, D3D12_SHADING_RATE_COMBINER,
        D3D12_SHADING_RATE_COMBINER_PASSTHROUGH, D3D12_SHADING_RATE_COMBINER_SUM,
        D3D12_VARIABLE_SHADING_RATE_TIER_1, D3D12_VARIABLE_SHADING_RATE_TIER_2, ID3D12Device,
        ID3D12GraphicsCommandList, ID3D12GraphicsCommandList5,
    },
    core::Interface,
};

use super::{COMMAND_LIST, List, unsupported_slot};

pub(super) const SLOT: usize = 126;

const PASSTHROUGH: [D3D12_SHADING_RATE_COMBINER; 2] = [D3D12_SHADING_RATE_COMBINER_PASSTHROUGH; 2];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Rate {
    base: D3D12_SHADING_RATE,
    combiners: [D3D12_SHADING_RATE_COMBINER; 2],
}

impl Rate {
    const DEFAULT: Self = Self {
        base: D3D12_SHADING_RATE_1X1,
        combiners: PASSTHROUGH,
    };

    fn new(base: D3D12_SHADING_RATE, combiners: [D3D12_SHADING_RATE_COMBINER; 2]) -> Option<Self> {
        (matches!(base.0, 0 | 1 | 4 | 5 | 6 | 9 | 10)
            && combiners.iter().all(|value| (0..=4).contains(&value.0)))
        .then_some(Self { base, combiners })
    }

    pub(super) fn bind(self, native: &ID3D12GraphicsCommandList) -> windows::core::Result<()> {
        let native = native.cast::<ID3D12GraphicsCommandList5>()?;
        let combiners = (self.combiners != PASSTHROUGH).then_some(self.combiners.as_ptr());
        unsafe { native.RSSetShadingRate(self.base, combiners) };
        Ok(())
    }
}

pub(crate) struct Capabilities {
    options: D3D12_FEATURE_DATA_D3D12_OPTIONS6,
    sum: bool,
}

impl Capabilities {
    pub(crate) fn query(device: &ID3D12Device) -> Self {
        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS6::default();
        let mut extended = D3D12_FEATURE_DATA_D3D12_OPTIONS10::default();
        if unsafe {
            device.CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS6,
                (&raw mut options).cast(),
                size_of_val(&options) as u32,
            )
        }
        .is_err()
        {
            options = Default::default();
        }
        let sum = options.VariableShadingRateTier == D3D12_VARIABLE_SHADING_RATE_TIER_2
            && unsafe {
                device.CheckFeatureSupport(
                    D3D12_FEATURE_D3D12_OPTIONS10,
                    (&raw mut extended).cast(),
                    size_of_val(&extended) as u32,
                )
            }
            .is_ok()
            && extended.VariableRateShadingSumCombinerSupported.as_bool();
        Self { options, sum }
    }

    fn supports(&self, rate: Rate) -> bool {
        let tier = self.options.VariableShadingRateTier;
        (tier == D3D12_VARIABLE_SHADING_RATE_TIER_1 || tier == D3D12_VARIABLE_SHADING_RATE_TIER_2)
            && (rate.base.0 <= 5 || self.options.AdditionalShadingRatesSupported.as_bool())
            && (rate.combiners == PASSTHROUGH || tier == D3D12_VARIABLE_SHADING_RATE_TIER_2)
            && (self.sum || !rate.combiners.contains(&D3D12_SHADING_RATE_COMBINER_SUM))
    }
}

pub(super) unsafe extern "system" fn set(
    this: *const List,
    base: D3D12_SHADING_RATE,
    combiners: *const [D3D12_SHADING_RATE_COMBINER; 2],
) {
    let list = unsafe { &*this };
    if !combiners.is_aligned()
        || !list.record_graphics(|recording| {
            let combiners = unsafe { combiners.as_ref() }
                .copied()
                .unwrap_or(PASSTHROUGH);
            let rate = Rate::new(base, combiners)?;
            let current = &mut recording.raster.shading_rate;
            if rate == current.unwrap_or(Rate::DEFAULT) {
                return Some(());
            }
            let device = unsafe { &*list.parent.as_ptr() };
            if !device
                .shading_rate
                .get_or_init(|| Capabilities::query(&device.host))
                .supports(rate)
            {
                return None;
            }
            rate.bind(&recording.native.list).ok()?;
            *current = (rate != Rate::DEFAULT).then_some(rate);
            Some(())
        })
    {
        unsupported_slot::<COMMAND_LIST, SLOT>()
    }
}
