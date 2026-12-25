use crate::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    None,
    V1_0,
    V1_1,
}

impl Tier {
    pub fn from_host(value: i32) -> Self {
        match value {
            ..10 => Self::None,
            10 => Self::V1_0,
            _ => Self::V1_1,
        }
    }

    pub fn host_value(self) -> i32 {
        match self {
            Self::None => 0,
            Self::V1_0 => 10,
            Self::V1_1 => 11,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feature {
    Structures,
    DispatchRays,
    InlineQueries,
    IndirectDispatch,
    ExtendedVertexFormats,
}

impl Feature {
    pub fn minimum(self) -> Tier {
        match self {
            Self::Structures | Self::DispatchRays => Tier::V1_0,
            Self::InlineQueries | Self::IndirectDispatch | Self::ExtendedVertexFormats => {
                Tier::V1_1
            }
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Structures => "acceleration structures",
            Self::DispatchRays => "ray dispatch",
            Self::InlineQueries => "inline ray queries",
            Self::IndirectDispatch => "indirect ray dispatch",
            Self::ExtendedVertexFormats => "tier 1.1 vertex formats",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Support {
    pub tier: Tier,
}

impl Support {
    pub fn allows(&self, feature: Feature) -> bool {
        self.tier >= feature.minimum()
    }

    pub fn require(&self, feature: Feature) -> Result<(), Error> {
        if self.allows(feature) {
            Ok(())
        } else {
            Err(Error::Unsupported(feature.name()))
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Prebuild {
    pub result: u64,
    pub scratch: u64,
    pub update_scratch: u64,
}

impl Prebuild {
    pub const NONE: Self = Self {
        result: 0,
        scratch: 0,
        update_scratch: 0,
    };
}
