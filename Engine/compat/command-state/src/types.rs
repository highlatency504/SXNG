use std::ops::Range;

macro_rules! id {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name {
            pub(crate) device: u64,
            pub(crate) serial: u64,
        }
    };
}

id!(ResourceId);
id!(QueueId);
id!(AllocatorId);
id!(ListId);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompletionPoint {
    pub(crate) queue: QueueId,
    pub(crate) serial: u64,
}

impl CompletionPoint {
    pub fn queue(self) -> QueueId {
        self.queue
    }
    pub fn serial(self) -> u64 {
        self.serial
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    ForeignObject,
    UnknownResource,
    UnknownQueue,
    UnknownAllocator,
    UnknownList,
    RetiredResource,
    InvalidDescriptor,
    InvalidState,
    InvalidAccess,
    InvalidRange,
    QueueKindMismatch,
    QueueClassMismatch,
    BarrierModelMismatch,
    LayoutMismatch {
        resource: ResourceId,
        subresource: u32,
        actual: Layout,
        expected: Layout,
    },
    LayoutAccessMismatch {
        resource: ResourceId,
        subresource: u32,
        layout: Layout,
        access: State,
    },
    WriteOwnership,
    InvalidListPhase,
    AllocatorRecording,
    AllocatorInFlight,
    AllocatorReferenced,
    StaleAllocator,
    ListInFlight,
    DuplicateList,
    EmptySubmission,
    StateMismatch {
        resource: ResourceId,
        subresource: u32,
        actual: State,
        expected: State,
    },
    SplitPending,
    SplitMismatch,
    UavBarrierRequired {
        resource: ResourceId,
        subresource: u32,
    },
    EnhancedBarrierRequired {
        resource: ResourceId,
        subresource: u32,
    },
    MissingCacheSync,
    InvalidAlias,
    AliasConflict {
        requested: ResourceId,
        active: ResourceId,
    },
    QueueHazard {
        resource: ResourceId,
        previous: CompletionPoint,
    },
    InvalidCompletion,
    InvalidPublication,
    PublicationInFlight {
        resource: ResourceId,
        previous: CompletionPoint,
    },
    QueueInFlight,
    Overflow,
    AllocationFailed,
}

impl std::fmt::Display for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueKind {
    Direct,
    Compute,
    Copy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QueueClass {
    Graphics,
    Copy,
}

impl QueueKind {
    pub(crate) fn class(self) -> QueueClass {
        if self == Self::Copy {
            QueueClass::Copy
        } else {
            QueueClass::Graphics
        }
    }

    pub(crate) fn allows(self, state: State) -> bool {
        let allowed = match self {
            Self::Direct => State::KNOWN,
            Self::Compute => {
                State::VERTEX_CONSTANT.bits()
                    | State::UNORDERED_ACCESS.bits()
                    | State::NON_PIXEL_SHADER.bits()
                    | State::INDIRECT_ARGUMENT.bits()
                    | State::COPY_SOURCE.bits()
                    | State::COPY_DEST.bits()
            }
            Self::Copy => State::COPY_SOURCE.bits() | State::COPY_DEST.bits(),
        };
        state.bits() & !allowed == 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct State(u32);

impl State {
    pub const COMMON: Self = Self(0);
    pub const VERTEX_CONSTANT: Self = Self(0x1);
    pub const INDEX: Self = Self(0x2);
    pub const RENDER_TARGET: Self = Self(0x4);
    pub const UNORDERED_ACCESS: Self = Self(0x8);
    pub const DEPTH_WRITE: Self = Self(0x10);
    pub const DEPTH_READ: Self = Self(0x20);
    pub const NON_PIXEL_SHADER: Self = Self(0x40);
    pub const PIXEL_SHADER: Self = Self(0x80);
    pub const STREAM_OUT: Self = Self(0x100);
    pub const INDIRECT_ARGUMENT: Self = Self(0x200);
    pub const COPY_DEST: Self = Self(0x400);
    pub const COPY_SOURCE: Self = Self(0x800);
    pub const RESOLVE_DEST: Self = Self(0x1000);
    pub const RESOLVE_SOURCE: Self = Self(0x2000);
    pub const GENERIC_READ: Self = Self(0xac3);

    const WRITES: u32 = Self::RENDER_TARGET.0
        | Self::UNORDERED_ACCESS.0
        | Self::DEPTH_WRITE.0
        | Self::STREAM_OUT.0
        | Self::COPY_DEST.0
        | Self::RESOLVE_DEST.0;
    pub(crate) const KNOWN: u32 = 0x3fff;

    pub fn from_bits(bits: u32) -> Result<Self, Error> {
        let writes = bits & Self::WRITES;
        if bits & !Self::KNOWN != 0 || (writes != 0 && (writes.count_ones() != 1 || writes != bits))
        {
            Err(Error::InvalidState)
        } else {
            Ok(Self(bits))
        }
    }

    pub const fn bits(self) -> u32 {
        self.0
    }
    pub fn is_common(self) -> bool {
        self == Self::COMMON
    }
    pub fn is_write(self) -> bool {
        self.0 & Self::WRITES != 0
    }
    pub fn is_read(self) -> bool {
        !self.is_common() && !self.is_write()
    }
    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
    pub fn combine_reads(self, other: Self) -> Result<Self, Error> {
        if !self.is_read() || !other.is_read() {
            return Err(Error::InvalidState);
        }
        Self::from_bits(self.0 | other.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Undefined,
    Common,
    GenericRead,
    RenderTarget,
    UnorderedAccess,
    DepthWrite,
    DepthRead,
    ShaderResource,
    CopySource,
    CopyDest,
    ResolveSource,
    ResolveDest,
    DirectCommon,
    DirectGenericRead,
    DirectUnorderedAccess,
    DirectShaderResource,
    DirectCopySource,
    DirectCopyDest,
    ComputeCommon,
    ComputeGenericRead,
    ComputeUnorderedAccess,
    ComputeShaderResource,
    ComputeCopySource,
    ComputeCopyDest,
}

impl Layout {
    fn access_mask(self) -> u32 {
        let shader = State::NON_PIXEL_SHADER.bits() | State::PIXEL_SHADER.bits();
        let copy = State::COPY_SOURCE.bits() | State::COPY_DEST.bits();
        match self {
            Self::Undefined => 0,
            Self::Common => shader | copy,
            Self::DirectCommon | Self::ComputeCommon => {
                shader | copy | State::UNORDERED_ACCESS.bits()
            }
            Self::GenericRead | Self::DirectGenericRead | Self::ComputeGenericRead => {
                shader | State::COPY_SOURCE.bits()
            }
            Self::RenderTarget => State::RENDER_TARGET.bits(),
            Self::UnorderedAccess | Self::DirectUnorderedAccess | Self::ComputeUnorderedAccess => {
                State::UNORDERED_ACCESS.bits()
            }
            Self::DepthWrite => State::DEPTH_WRITE.bits(),
            Self::DepthRead => State::DEPTH_READ.bits() | shader,
            Self::ShaderResource | Self::DirectShaderResource | Self::ComputeShaderResource => {
                shader
            }
            Self::CopySource | Self::DirectCopySource | Self::ComputeCopySource => {
                State::COPY_SOURCE.bits()
            }
            Self::CopyDest | Self::DirectCopyDest | Self::ComputeCopyDest => {
                State::COPY_DEST.bits()
            }
            Self::ResolveSource => State::RESOLVE_SOURCE.bits(),
            Self::ResolveDest => State::RESOLVE_DEST.bits(),
        }
    }

    pub(crate) fn supports(self, state: State) -> bool {
        state.bits() != 0 && state.bits() & !self.access_mask() == 0
    }

    pub(crate) fn allows_queue(self, queue: QueueKind) -> bool {
        match self {
            Self::DirectCommon
            | Self::DirectGenericRead
            | Self::DirectUnorderedAccess
            | Self::DirectShaderResource
            | Self::DirectCopySource
            | Self::DirectCopyDest
            | Self::RenderTarget
            | Self::DepthRead
            | Self::DepthWrite
            | Self::ResolveDest
            | Self::ResolveSource => queue == QueueKind::Direct,
            Self::ComputeCommon
            | Self::ComputeGenericRead
            | Self::ComputeUnorderedAccess
            | Self::ComputeShaderResource
            | Self::ComputeCopySource
            | Self::ComputeCopyDest => queue == QueueKind::Compute,
            Self::Common | Self::Undefined | Self::CopySource | Self::CopyDest => true,
            _ => queue != QueueKind::Copy,
        }
    }

    pub(crate) fn valid_for(self, desc: ResourceDesc) -> bool {
        if !matches!(desc.kind, ResourceKind::Texture { .. }) || desc.memory != MemoryClass::Device
        {
            return false;
        }
        match self {
            Self::RenderTarget => desc.capabilities.render_target,
            Self::DepthRead | Self::DepthWrite => desc.capabilities.depth_stencil,
            Self::UnorderedAccess | Self::DirectUnorderedAccess | Self::ComputeUnorderedAccess => {
                desc.capabilities.unordered_access
            }
            Self::ShaderResource | Self::DirectShaderResource | Self::ComputeShaderResource => {
                desc.capabilities.shader_resource
            }
            _ => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceKind {
    Buffer {
        bytes: u64,
    },
    Texture {
        subresources: u32,
        simultaneous_access: bool,
    },
}

impl ResourceKind {
    pub fn subresources(self) -> u32 {
        match self {
            Self::Buffer { .. } => 1,
            Self::Texture { subresources, .. } => subresources,
        }
    }

    pub(crate) fn stateless(self) -> bool {
        matches!(
            self,
            Self::Buffer { .. }
                | Self::Texture {
                    simultaneous_access: true,
                    ..
                }
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryClass {
    Device,
    Upload,
    Readback,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub shader_resource: bool,
    pub unordered_access: bool,
    pub render_target: bool,
    pub depth_stencil: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AllocationKey {
    pub identity: u64,
    pub generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub allocation: AllocationKey,
    pub offset: u64,
    pub bytes: u64,
}

impl Placement {
    pub(crate) fn valid(self) -> bool {
        self.bytes != 0 && self.offset.checked_add(self.bytes).is_some()
    }

    pub(crate) fn overlaps(self, other: Self) -> bool {
        self.allocation == other.allocation
            && self.offset < other.offset + other.bytes
            && other.offset < self.offset + self.bytes
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourceDesc {
    pub kind: ResourceKind,
    pub memory: MemoryClass,
    pub capabilities: Capabilities,
    pub initial: State,
    pub placement: Option<Placement>,
}

impl ResourceDesc {
    pub(crate) fn valid(self) -> bool {
        let shape = match self.kind {
            ResourceKind::Buffer { bytes } => {
                bytes != 0
                    && !self.capabilities.render_target
                    && !self.capabilities.depth_stencil
                    && self
                        .placement
                        .is_none_or(|placement| placement.bytes >= bytes)
            }
            ResourceKind::Texture {
                subresources,
                simultaneous_access,
            } => {
                (1..=65536).contains(&subresources)
                    && !(simultaneous_access && self.capabilities.depth_stencil)
                    && self.memory == MemoryClass::Device
            }
        };
        if !shape
            || self
                .placement
                .is_some_and(|placement| !placement.valid() || self.memory != MemoryClass::Device)
        {
            return false;
        }
        match self.memory {
            MemoryClass::Device => self.allows(self.initial),
            MemoryClass::Upload => {
                self.initial == State::GENERIC_READ && !self.capabilities.unordered_access
            }
            MemoryClass::Readback => {
                self.initial == State::COPY_DEST && !self.capabilities.unordered_access
            }
        }
    }

    pub(crate) fn allows(self, state: State) -> bool {
        if self.memory == MemoryClass::Upload {
            return State::GENERIC_READ.contains(state);
        }
        if self.memory == MemoryClass::Readback {
            return state == State::COPY_DEST;
        }
        let mut allowed = State::COPY_SOURCE.bits() | State::COPY_DEST.bits();
        match self.kind {
            ResourceKind::Buffer { .. } => {
                allowed |= State::VERTEX_CONSTANT.bits()
                    | State::INDEX.bits()
                    | State::STREAM_OUT.bits()
                    | State::INDIRECT_ARGUMENT.bits();
            }
            ResourceKind::Texture { .. } => {
                allowed |= State::RESOLVE_SOURCE.bits() | State::RESOLVE_DEST.bits();
                if self.capabilities.render_target {
                    allowed |= State::RENDER_TARGET.bits();
                }
                if self.capabilities.depth_stencil {
                    allowed |= State::DEPTH_READ.bits() | State::DEPTH_WRITE.bits();
                }
            }
        }
        if self.capabilities.shader_resource {
            allowed |= State::NON_PIXEL_SHADER.bits() | State::PIXEL_SHADER.bits();
        }
        if self.capabilities.unordered_access {
            allowed |= State::UNORDERED_ACCESS.bits();
        }
        state.bits() & !allowed == 0
    }

    pub(crate) fn can_promote(self, state: State) -> bool {
        if self.memory != MemoryClass::Device {
            return false;
        }
        let eligible = if self.kind.stateless() {
            State::KNOWN & !(State::DEPTH_READ.bits() | State::DEPTH_WRITE.bits())
        } else {
            State::NON_PIXEL_SHADER.bits()
                | State::PIXEL_SHADER.bits()
                | State::COPY_SOURCE.bits()
                | State::COPY_DEST.bits()
        };
        self.allows(state) && state.bits() & !eligible == 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subresources {
    All,
    Range { first: u32, count: u32 },
}

impl Subresources {
    pub fn one(index: u32) -> Self {
        Self::Range {
            first: index,
            count: 1,
        }
    }

    pub(crate) fn expand(self, total: u32) -> Result<Range<u32>, Error> {
        match self {
            Self::All => Ok(0..total),
            Self::Range { first, count } => {
                let end = first.checked_add(count).ok_or(Error::InvalidRange)?;
                if count == 0 || end > total {
                    Err(Error::InvalidRange)
                } else {
                    Ok(first..end)
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessMode {
    Read,
    Write,
    ReadWrite,
}

impl AccessMode {
    pub(crate) fn writes(self) -> bool {
        self != Self::Read
    }
    pub(crate) fn merge(self, other: Self) -> Self {
        if self == other { self } else { Self::ReadWrite }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UavOrdering {
    Required,
    Independent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Access {
    pub resource: ResourceId,
    pub subresources: Subresources,
    pub state: State,
    pub mode: AccessMode,
    pub uav_ordering: UavOrdering,
    pub buffer_range: Option<ByteRange>,
}

impl Access {
    pub fn read(resource: ResourceId, subresources: Subresources, state: State) -> Self {
        Self {
            resource,
            subresources,
            state,
            mode: AccessMode::Read,
            uav_ordering: UavOrdering::Required,
            buffer_range: None,
        }
    }

    pub fn write(resource: ResourceId, subresources: Subresources, state: State) -> Self {
        Self {
            resource,
            subresources,
            state,
            mode: AccessMode::Write,
            uav_ordering: UavOrdering::Required,
            buffer_range: None,
        }
    }

    pub fn uav(
        resource: ResourceId,
        subresources: Subresources,
        mode: AccessMode,
        ordering: UavOrdering,
    ) -> Self {
        Self {
            resource,
            subresources,
            state: State::UNORDERED_ACCESS,
            mode,
            uav_ordering: ordering,
            buffer_range: None,
        }
    }

    pub fn with_buffer_range(mut self, range: ByteRange) -> Self {
        self.buffer_range = Some(range);
        self
    }

    pub(crate) fn valid(self) -> bool {
        if self.state == State::UNORDERED_ACCESS {
            return true;
        }
        self.uav_ordering == UavOrdering::Required
            && ((self.state.is_read() && self.mode == AccessMode::Read)
                || (self.state.is_write() && self.mode.writes()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ByteRange {
    pub(crate) start: u64,
    pub(crate) end: u64,
}

impl ByteRange {
    pub fn new(offset: u64, bytes: u64) -> Result<Self, Error> {
        let end = offset.checked_add(bytes).ok_or(Error::InvalidRange)?;
        if bytes == 0 {
            return Err(Error::InvalidRange);
        }
        Ok(Self { start: offset, end })
    }

    pub fn offset(self) -> u64 {
        self.start
    }
    pub fn bytes(self) -> u64 {
        self.end - self.start
    }
    pub fn overlaps(self, other: Self) -> bool {
        self.start < other.end && other.start < self.end
    }
    pub(crate) fn adjacent_or_overlap(self, other: Self) -> bool {
        self.start <= other.end && other.start <= self.end
    }
    pub(crate) fn union(self, other: Self) -> Self {
        Self {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }

    pub(crate) fn for_resource(
        desc: ResourceDesc,
        range: Option<Self>,
    ) -> Result<Option<Self>, Error> {
        match desc.kind {
            ResourceKind::Buffer { bytes } => {
                let selected = range.unwrap_or(Self {
                    start: 0,
                    end: bytes,
                });
                if selected.end > bytes {
                    return Err(Error::InvalidRange);
                }
                Ok(Some(selected))
            }
            ResourceKind::Texture { .. } if range.is_some() => Err(Error::InvalidRange),
            ResourceKind::Texture { .. } => Ok(None),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadbackCopy {
    pub source: ResourceId,
    pub source_offset: u64,
    pub destination: ResourceId,
    pub destination_offset: u64,
    pub bytes: u64,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ReadbackProducers {
    pub shader_uav: bool,
    pub copy_destination: bool,
    pub other_write: bool,
}

impl ReadbackProducers {
    pub(crate) fn include(&mut self, state: State) {
        match state {
            State::UNORDERED_ACCESS => self.shader_uav = true,
            State::COPY_DEST => self.copy_destination = true,
            _ => self.other_write = true,
        }
    }

    pub fn is_empty(self) -> bool {
        !self.shader_uav && !self.copy_destination && !self.other_write
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadbackBarrier {
    EnhancedBuffer {
        resource: ResourceId,
        producers: ReadbackProducers,
    },
    LegacyTransition {
        resource: ResourceId,
        before: State,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlannedReadback {
    pub copy: ReadbackCopy,
    pub barrier: Option<ReadbackBarrier>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadbackTicket {
    pub(crate) destination: ResourceId,
    pub(crate) range: ByteRange,
    pub(crate) point: CompletionPoint,
}

impl ReadbackTicket {
    pub fn destination(self) -> ResourceId {
        self.destination
    }
    pub fn range(self) -> ByteRange {
        self.range
    }
    pub fn point(self) -> CompletionPoint {
        self.point
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadbackStatus {
    Pending,
    Ready,
    Stale,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublicationOutcome {
    Published,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignalVisibility {
    Pending,
    Ready,
    PublicationFailed(CompletionPoint),
}

#[derive(Debug)]
pub struct SubmissionReceipt {
    pub point: CompletionPoint,
    pub readbacks: Vec<ReadbackTicket>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Copy,
    Dispatch,
    Draw,
    Clear,
    Resolve,
}

impl Operation {
    pub(crate) fn allows_queue(self, queue: QueueKind) -> bool {
        match self {
            Self::Copy => true,
            Self::Dispatch | Self::Clear => queue != QueueKind::Copy,
            Self::Draw | Self::Resolve => queue == QueueKind::Direct,
        }
    }

    pub(crate) fn allows_state(self, state: State) -> bool {
        let mask = match self {
            Self::Copy => State::COPY_SOURCE.bits() | State::COPY_DEST.bits(),
            Self::Dispatch => {
                State::VERTEX_CONSTANT.bits()
                    | State::NON_PIXEL_SHADER.bits()
                    | State::UNORDERED_ACCESS.bits()
                    | State::INDIRECT_ARGUMENT.bits()
            }
            Self::Draw => {
                State::KNOWN
                    & !(State::COPY_SOURCE.bits()
                        | State::COPY_DEST.bits()
                        | State::RESOLVE_SOURCE.bits()
                        | State::RESOLVE_DEST.bits())
            }
            Self::Clear => {
                State::RENDER_TARGET.bits()
                    | State::DEPTH_WRITE.bits()
                    | State::UNORDERED_ACCESS.bits()
            }
            Self::Resolve => State::RESOLVE_SOURCE.bits() | State::RESOLVE_DEST.bits(),
        };
        !state.is_common() && state.bits() & !mask == 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Split {
    None,
    Begin,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Barrier {
    Transition {
        resource: ResourceId,
        subresources: Subresources,
        before: State,
        after: State,
        split: Split,
    },
    Uav(Option<ResourceId>),
    Alias {
        before: Option<ResourceId>,
        after: Option<ResourceId>,
    },
    EnhancedTexture {
        resource: ResourceId,
        subresources: Subresources,
        before: Layout,
        after: Layout,
        discard: bool,
    },
    EnhancedBuffer(ResourceId),
    EnhancedGlobal,
}
