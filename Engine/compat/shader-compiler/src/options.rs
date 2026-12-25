use crate::VERSION;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Denormals {
    #[default]
    Any,
    Preserve,
    Flush,
}

impl Denormals {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Any => "any",
            Self::Preserve => "preserve",
            Self::Flush => "ftz",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WaveSize {
    Wave32,
    Wave64,
}

impl WaveSize {
    pub const fn lanes(self) -> u32 {
        match self {
            Self::Wave32 => 32,
            Self::Wave64 => 64,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Options {
    pub denormals: Denormals,
    pub wave_size: Option<WaveSize>,
}

impl Options {
    pub const CACHE_DOMAIN: &'static str = "shader";

    pub fn cache_fields(&self) -> [(&'static str, String); 4] {
        let wave = self
            .wave_size
            .map_or_else(|| "any".to_owned(), |size| size.lanes().to_string());
        [
            ("compiler", VERSION.to_string()),
            ("target", crate::dxil::TARGET.to_owned()),
            ("denormals", self.denormals.name().to_owned()),
            ("wave", wave),
        ]
    }
}
