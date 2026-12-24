use crate::environment::RootKind;
pub const USER_DATA_SPACE: u32 = 1000;
pub const VIEW_SPACE: u32 = 1001;
pub const SAMPLER_SPACE: u32 = 1002;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RootView {
    pub kind: RootKind,
    pub register: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StaticSampler {
    pub words: [u32; 4],
    pub comparison: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Interface {
    pub user_data: u32,
    pub views: Vec<RootView>,
    pub samplers: Vec<StaticSampler>,
    pub resource_heap: bool,
    pub sampler_heap: bool,
    pub wave_size: Option<shader_compiler::WaveSize>,
}
