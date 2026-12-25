"""Grouped enhanced barriers: validation and expected legacy host translation."""

from dataclasses import dataclass, field
from enum import IntEnum, IntFlag

ALL_SUBRESOURCES = 0xFFFFFFFF
WHOLE_BUFFER = 0xFFFFFFFFFFFFFFFF


class Sync(IntFlag):
    NONE = 0
    ALL = 0x1
    DRAW = 0x2
    INDEX_INPUT = 0x4
    VERTEX_SHADING = 0x8
    PIXEL_SHADING = 0x10
    DEPTH_STENCIL = 0x20
    RENDER_TARGET = 0x40
    COMPUTE_SHADING = 0x80
    RAYTRACING = 0x100
    COPY = 0x200
    RESOLVE = 0x400
    EXECUTE_INDIRECT = 0x800
    ALL_SHADING = 0x1000
    NON_PIXEL_SHADING = 0x2000
    EMIT_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO = 0x4000
    CLEAR_UNORDERED_ACCESS_VIEW = 0x8000
    VIDEO_DECODE = 0x100000
    VIDEO_PROCESS = 0x200000
    VIDEO_ENCODE = 0x400000
    BUILD_RAYTRACING_ACCELERATION_STRUCTURE = 0x800000
    COPY_RAYTRACING_ACCELERATION_STRUCTURE = 0x1000000
    SPLIT = 0x80000000


class Access(IntFlag):
    COMMON = 0
    VERTEX_BUFFER = 0x1
    CONSTANT_BUFFER = 0x2
    INDEX_BUFFER = 0x4
    RENDER_TARGET = 0x8
    UNORDERED_ACCESS = 0x10
    DEPTH_STENCIL_WRITE = 0x20
    DEPTH_STENCIL_READ = 0x40
    SHADER_RESOURCE = 0x80
    STREAM_OUTPUT = 0x100
    INDIRECT_ARGUMENT = 0x200
    COPY_DEST = 0x400
    COPY_SOURCE = 0x800
    RESOLVE_DEST = 0x1000
    RESOLVE_SOURCE = 0x2000
    RAYTRACING_ACCELERATION_STRUCTURE_READ = 0x4000
    RAYTRACING_ACCELERATION_STRUCTURE_WRITE = 0x8000
    SHADING_RATE_SOURCE = 0x10000
    VIDEO_DECODE_READ = 0x20000
    VIDEO_DECODE_WRITE = 0x40000
    VIDEO_PROCESS_READ = 0x80000
    VIDEO_PROCESS_WRITE = 0x100000
    VIDEO_ENCODE_READ = 0x200000
    VIDEO_ENCODE_WRITE = 0x400000
    GLOBAL = 0x40000000
    NO_ACCESS = 0x80000000


class Layout(IntEnum):
    UNDEFINED = 0xFFFFFFFF
    COMMON = 0
    GENERIC_READ = 1
    RENDER_TARGET = 2
    UNORDERED_ACCESS = 3
    DEPTH_STENCIL_WRITE = 4
    DEPTH_STENCIL_READ = 5
    SHADER_RESOURCE = 6
    COPY_SOURCE = 7
    COPY_DEST = 8
    RESOLVE_SOURCE = 9
    RESOLVE_DEST = 10
    SHADING_RATE_SOURCE = 11
    VIDEO_DECODE_READ = 12
    VIDEO_DECODE_WRITE = 13
    VIDEO_PROCESS_READ = 14
    VIDEO_PROCESS_WRITE = 15
    VIDEO_ENCODE_READ = 16
    VIDEO_ENCODE_WRITE = 17
    DIRECT_QUEUE_COMMON = 18
    DIRECT_QUEUE_GENERIC_READ = 19
    DIRECT_QUEUE_UNORDERED_ACCESS = 20
    DIRECT_QUEUE_SHADER_RESOURCE = 21
    DIRECT_QUEUE_COPY_SOURCE = 22
    DIRECT_QUEUE_COPY_DEST = 23
    COMPUTE_QUEUE_COMMON = 24
    COMPUTE_QUEUE_GENERIC_READ = 25
    COMPUTE_QUEUE_UNORDERED_ACCESS = 26
    COMPUTE_QUEUE_SHADER_RESOURCE = 27
    COMPUTE_QUEUE_COPY_SOURCE = 28
    COMPUTE_QUEUE_COPY_DEST = 29
    VIDEO_QUEUE_COMMON = 30
    DIRECT_QUEUE_GENERIC_READ_COMPUTE_QUEUE_ACCESSIBLE = 31


class Kind(IntEnum):
    GLOBAL = 0
    TEXTURE = 1
    BUFFER = 2


class Queue(IntEnum):
    DIRECT = 0
    COMPUTE = 2
    COPY = 3


class State(IntFlag):
    COMMON = 0
    VERTEX_AND_CONSTANT_BUFFER = 0x1
    INDEX_BUFFER = 0x2
    RENDER_TARGET = 0x4
    UNORDERED_ACCESS = 0x8
    DEPTH_WRITE = 0x10
    DEPTH_READ = 0x20
    NON_PIXEL_SHADER_RESOURCE = 0x40
    PIXEL_SHADER_RESOURCE = 0x80
    STREAM_OUT = 0x100
    INDIRECT_ARGUMENT = 0x200
    COPY_DEST = 0x400
    COPY_SOURCE = 0x800
    RESOLVE_DEST = 0x1000
    RESOLVE_SOURCE = 0x2000
    RAYTRACING_ACCELERATION_STRUCTURE = 0x400000
    SHADING_RATE_SOURCE = 0x1000000


A, S, L = Access, Sync, Layout
SHADER_READ = State.NON_PIXEL_SHADER_RESOURCE | State.PIXEL_SHADER_RESOURCE
GENERIC_READ_STATE = (State.VERTEX_AND_CONSTANT_BUFFER | State.INDEX_BUFFER | SHADER_READ
                      | State.INDIRECT_ARGUMENT | State.COPY_SOURCE)
SPLIT_NONE, SPLIT_BEGIN, SPLIT_END = 0, 1, 2

SYNC_COVERS = {
    S.ALL: 0x7FFFFFFF,
    S.DRAW: S.INDEX_INPUT | S.VERTEX_SHADING | S.PIXEL_SHADING | S.DEPTH_STENCIL | S.RENDER_TARGET,
    S.ALL_SHADING: S.VERTEX_SHADING | S.PIXEL_SHADING | S.COMPUTE_SHADING,
    S.NON_PIXEL_SHADING: S.VERTEX_SHADING | S.COMPUTE_SHADING,
}

QUEUE_SYNC = {
    Queue.DIRECT: (S.ALL | S.DRAW | S.INDEX_INPUT | S.VERTEX_SHADING | S.PIXEL_SHADING | S.DEPTH_STENCIL
                   | S.RENDER_TARGET | S.COMPUTE_SHADING | S.RAYTRACING | S.COPY | S.RESOLVE
                   | S.EXECUTE_INDIRECT | S.ALL_SHADING | S.NON_PIXEL_SHADING
                   | S.BUILD_RAYTRACING_ACCELERATION_STRUCTURE | S.COPY_RAYTRACING_ACCELERATION_STRUCTURE
                   | S.EMIT_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO | S.CLEAR_UNORDERED_ACCESS_VIEW
                   | S.SPLIT),
    Queue.COMPUTE: (S.ALL | S.COMPUTE_SHADING | S.RAYTRACING | S.COPY | S.EXECUTE_INDIRECT | S.ALL_SHADING
                    | S.NON_PIXEL_SHADING | S.BUILD_RAYTRACING_ACCELERATION_STRUCTURE
                    | S.COPY_RAYTRACING_ACCELERATION_STRUCTURE
                    | S.EMIT_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO | S.CLEAR_UNORDERED_ACCESS_VIEW
                    | S.SPLIT),
    Queue.COPY: S.ALL | S.COPY | S.SPLIT,
}

QUEUE_ACCESS = {
    Queue.DIRECT: (A.VERTEX_BUFFER | A.CONSTANT_BUFFER | A.INDEX_BUFFER | A.RENDER_TARGET | A.UNORDERED_ACCESS
                   | A.DEPTH_STENCIL_WRITE | A.DEPTH_STENCIL_READ | A.SHADER_RESOURCE | A.STREAM_OUTPUT
                   | A.INDIRECT_ARGUMENT | A.COPY_DEST | A.COPY_SOURCE | A.RESOLVE_DEST | A.RESOLVE_SOURCE
                   | A.RAYTRACING_ACCELERATION_STRUCTURE_READ | A.RAYTRACING_ACCELERATION_STRUCTURE_WRITE
                   | A.SHADING_RATE_SOURCE),
    Queue.COMPUTE: (A.CONSTANT_BUFFER | A.UNORDERED_ACCESS | A.SHADER_RESOURCE | A.INDIRECT_ARGUMENT
                    | A.COPY_DEST | A.COPY_SOURCE | A.RAYTRACING_ACCELERATION_STRUCTURE_READ
                    | A.RAYTRACING_ACCELERATION_STRUCTURE_WRITE),
    Queue.COPY: A.COPY_DEST | A.COPY_SOURCE,
}

QUEUE_LAYOUTS = {
    Queue.DIRECT: {L.COMMON, L.GENERIC_READ, L.RENDER_TARGET, L.UNORDERED_ACCESS, L.DEPTH_STENCIL_WRITE,
                   L.DEPTH_STENCIL_READ, L.SHADER_RESOURCE, L.COPY_SOURCE, L.COPY_DEST, L.RESOLVE_SOURCE,
                   L.RESOLVE_DEST, L.SHADING_RATE_SOURCE, L.DIRECT_QUEUE_COMMON, L.DIRECT_QUEUE_GENERIC_READ,
                   L.DIRECT_QUEUE_UNORDERED_ACCESS, L.DIRECT_QUEUE_SHADER_RESOURCE, L.DIRECT_QUEUE_COPY_SOURCE,
                   L.DIRECT_QUEUE_COPY_DEST, L.DIRECT_QUEUE_GENERIC_READ_COMPUTE_QUEUE_ACCESSIBLE},
    Queue.COMPUTE: {L.COMMON, L.GENERIC_READ, L.UNORDERED_ACCESS, L.SHADER_RESOURCE, L.COPY_SOURCE, L.COPY_DEST,
                    L.COMPUTE_QUEUE_COMMON, L.COMPUTE_QUEUE_GENERIC_READ, L.COMPUTE_QUEUE_UNORDERED_ACCESS,
                    L.COMPUTE_QUEUE_SHADER_RESOURCE, L.COMPUTE_QUEUE_COPY_SOURCE, L.COMPUTE_QUEUE_COPY_DEST,
                    L.DIRECT_QUEUE_GENERIC_READ_COMPUTE_QUEUE_ACCESSIBLE},
    Queue.COPY: {L.COMMON},
}

ACCESS_SYNC = {
    A.VERTEX_BUFFER: S.ALL | S.VERTEX_SHADING | S.DRAW | S.ALL_SHADING,
    A.CONSTANT_BUFFER: S.ALL | S.VERTEX_SHADING | S.PIXEL_SHADING | S.COMPUTE_SHADING | S.DRAW | S.ALL_SHADING,
    A.INDEX_BUFFER: S.ALL | S.INDEX_INPUT | S.DRAW,
    A.RENDER_TARGET: S.ALL | S.DRAW | S.RENDER_TARGET,
    A.UNORDERED_ACCESS: (S.ALL | S.VERTEX_SHADING | S.PIXEL_SHADING | S.COMPUTE_SHADING | S.DRAW | S.ALL_SHADING
                         | S.CLEAR_UNORDERED_ACCESS_VIEW | S.EMIT_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO
                         | S.RAYTRACING),
    A.DEPTH_STENCIL_WRITE: S.ALL | S.DRAW | S.DEPTH_STENCIL,
    A.DEPTH_STENCIL_READ: S.ALL | S.DRAW | S.DEPTH_STENCIL,
    A.SHADER_RESOURCE: (S.ALL | S.VERTEX_SHADING | S.PIXEL_SHADING | S.COMPUTE_SHADING | S.DRAW | S.ALL_SHADING
                        | S.BUILD_RAYTRACING_ACCELERATION_STRUCTURE | S.RAYTRACING),
    A.STREAM_OUTPUT: S.ALL | S.VERTEX_SHADING | S.DRAW | S.ALL_SHADING,
    A.INDIRECT_ARGUMENT: S.ALL | S.EXECUTE_INDIRECT,
    A.COPY_DEST: S.ALL | S.COPY,
    A.COPY_SOURCE: S.ALL | S.COPY,
    A.RESOLVE_DEST: S.ALL | S.RESOLVE,
    A.RESOLVE_SOURCE: S.ALL | S.RESOLVE,
    A.RAYTRACING_ACCELERATION_STRUCTURE_READ: (S.ALL | S.COMPUTE_SHADING | S.RAYTRACING | S.ALL_SHADING
                                               | S.BUILD_RAYTRACING_ACCELERATION_STRUCTURE
                                               | S.COPY_RAYTRACING_ACCELERATION_STRUCTURE
                                               | S.EMIT_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO),
    A.RAYTRACING_ACCELERATION_STRUCTURE_WRITE: (S.ALL | S.COMPUTE_SHADING | S.RAYTRACING | S.ALL_SHADING
                                                | S.BUILD_RAYTRACING_ACCELERATION_STRUCTURE
                                                | S.COPY_RAYTRACING_ACCELERATION_STRUCTURE),
    A.SHADING_RATE_SOURCE: S.ALL | S.PIXEL_SHADING | S.ALL_SHADING,
}

READ_COPY = A.SHADER_RESOURCE | A.COPY_SOURCE
DIRECT_READ = READ_COPY | A.DEPTH_STENCIL_READ | A.SHADING_RATE_SOURCE | A.RESOLVE_SOURCE
QUEUE_COMMON_ACCESS = A.COPY_SOURCE | A.COPY_DEST | A.SHADER_RESOURCE | A.UNORDERED_ACCESS
LAYOUT_ACCESS = {
    L.COMMON: A.SHADER_RESOURCE | A.COPY_DEST | A.COPY_SOURCE,
    L.DIRECT_QUEUE_COMMON: QUEUE_COMMON_ACCESS,
    L.COMPUTE_QUEUE_COMMON: QUEUE_COMMON_ACCESS,
    L.GENERIC_READ: READ_COPY,
    L.DIRECT_QUEUE_GENERIC_READ: DIRECT_READ,
    L.COMPUTE_QUEUE_GENERIC_READ: READ_COPY,
    L.DIRECT_QUEUE_GENERIC_READ_COMPUTE_QUEUE_ACCESSIBLE: DIRECT_READ,
    L.RENDER_TARGET: A.RENDER_TARGET,
    L.UNORDERED_ACCESS: A.UNORDERED_ACCESS,
    L.DIRECT_QUEUE_UNORDERED_ACCESS: A.UNORDERED_ACCESS,
    L.COMPUTE_QUEUE_UNORDERED_ACCESS: A.UNORDERED_ACCESS,
    L.DEPTH_STENCIL_WRITE: A.DEPTH_STENCIL_READ | A.DEPTH_STENCIL_WRITE,
    L.DEPTH_STENCIL_READ: A.DEPTH_STENCIL_READ,
    L.SHADER_RESOURCE: A.SHADER_RESOURCE,
    L.DIRECT_QUEUE_SHADER_RESOURCE: A.SHADER_RESOURCE,
    L.COMPUTE_QUEUE_SHADER_RESOURCE: A.SHADER_RESOURCE,
    L.COPY_SOURCE: A.COPY_SOURCE,
    L.DIRECT_QUEUE_COPY_SOURCE: A.COPY_SOURCE,
    L.COMPUTE_QUEUE_COPY_SOURCE: A.COPY_SOURCE,
    L.COPY_DEST: A.COPY_DEST,
    L.DIRECT_QUEUE_COPY_DEST: A.COPY_DEST,
    L.COMPUTE_QUEUE_COPY_DEST: A.COPY_DEST,
    L.RESOLVE_SOURCE: A.RESOLVE_SOURCE,
    L.RESOLVE_DEST: A.RESOLVE_DEST,
    L.SHADING_RATE_SOURCE: A.SHADING_RATE_SOURCE,
}
SIMULTANEOUS_COMMON = (A.SHADER_RESOURCE | A.COPY_DEST | A.COPY_SOURCE | A.RENDER_TARGET | A.UNORDERED_ACCESS
                       | A.RESOLVE_DEST | A.RESOLVE_SOURCE)
DIRECT_ONLY = {L.DIRECT_QUEUE_COMMON, L.DIRECT_QUEUE_GENERIC_READ, L.DIRECT_QUEUE_UNORDERED_ACCESS,
               L.DIRECT_QUEUE_SHADER_RESOURCE, L.DIRECT_QUEUE_COPY_SOURCE, L.DIRECT_QUEUE_COPY_DEST}
COMPUTE_ONLY = {L.COMPUTE_QUEUE_COMMON, L.COMPUTE_QUEUE_GENERIC_READ, L.COMPUTE_QUEUE_UNORDERED_ACCESS,
                L.COMPUTE_QUEUE_SHADER_RESOURCE, L.COMPUTE_QUEUE_COPY_SOURCE, L.COMPUTE_QUEUE_COPY_DEST}
COMMON_LAYOUTS = {L.COMMON, L.DIRECT_QUEUE_COMMON, L.COMPUTE_QUEUE_COMMON}

LAYOUT_STATE = {
    L.COMMON: State.COMMON,
    L.DIRECT_QUEUE_COMMON: State.COMMON,
    L.COMPUTE_QUEUE_COMMON: State.COMMON,
    L.GENERIC_READ: GENERIC_READ_STATE,
    L.DIRECT_QUEUE_GENERIC_READ: GENERIC_READ_STATE,
    L.COMPUTE_QUEUE_GENERIC_READ: GENERIC_READ_STATE,
    L.DIRECT_QUEUE_GENERIC_READ_COMPUTE_QUEUE_ACCESSIBLE: GENERIC_READ_STATE,
    L.RENDER_TARGET: State.RENDER_TARGET,
    L.UNORDERED_ACCESS: State.UNORDERED_ACCESS,
    L.DIRECT_QUEUE_UNORDERED_ACCESS: State.UNORDERED_ACCESS,
    L.COMPUTE_QUEUE_UNORDERED_ACCESS: State.UNORDERED_ACCESS,
    L.DEPTH_STENCIL_WRITE: State.DEPTH_WRITE,
    L.DEPTH_STENCIL_READ: State.DEPTH_READ,
    L.SHADER_RESOURCE: SHADER_READ,
    L.DIRECT_QUEUE_SHADER_RESOURCE: SHADER_READ,
    L.COMPUTE_QUEUE_SHADER_RESOURCE: State.NON_PIXEL_SHADER_RESOURCE,
    L.COPY_SOURCE: State.COPY_SOURCE,
    L.DIRECT_QUEUE_COPY_SOURCE: State.COPY_SOURCE,
    L.COMPUTE_QUEUE_COPY_SOURCE: State.COPY_SOURCE,
    L.COPY_DEST: State.COPY_DEST,
    L.DIRECT_QUEUE_COPY_DEST: State.COPY_DEST,
    L.COMPUTE_QUEUE_COPY_DEST: State.COPY_DEST,
    L.RESOLVE_SOURCE: State.RESOLVE_SOURCE,
    L.RESOLVE_DEST: State.RESOLVE_DEST,
    L.SHADING_RATE_SOURCE: State.SHADING_RATE_SOURCE,
}

ACCESS_STATE = {
    A.VERTEX_BUFFER: State.VERTEX_AND_CONSTANT_BUFFER,
    A.CONSTANT_BUFFER: State.VERTEX_AND_CONSTANT_BUFFER,
    A.INDEX_BUFFER: State.INDEX_BUFFER,
    A.RENDER_TARGET: State.RENDER_TARGET,
    A.UNORDERED_ACCESS: State.UNORDERED_ACCESS,
    A.DEPTH_STENCIL_WRITE: State.DEPTH_WRITE,
    A.DEPTH_STENCIL_READ: State.DEPTH_READ,
    A.SHADER_RESOURCE: SHADER_READ,
    A.STREAM_OUTPUT: State.STREAM_OUT,
    A.INDIRECT_ARGUMENT: State.INDIRECT_ARGUMENT,
    A.COPY_DEST: State.COPY_DEST,
    A.COPY_SOURCE: State.COPY_SOURCE,
    A.RESOLVE_DEST: State.RESOLVE_DEST,
    A.RESOLVE_SOURCE: State.RESOLVE_SOURCE,
    A.RAYTRACING_ACCELERATION_STRUCTURE_READ: State.RAYTRACING_ACCELERATION_STRUCTURE,
    A.RAYTRACING_ACCELERATION_STRUCTURE_WRITE: State.RAYTRACING_ACCELERATION_STRUCTURE,
    A.SHADING_RATE_SOURCE: State.SHADING_RATE_SOURCE,
}
WRITE_ACCESS = (A.RENDER_TARGET | A.UNORDERED_ACCESS | A.DEPTH_STENCIL_WRITE | A.STREAM_OUTPUT | A.COPY_DEST
                | A.RESOLVE_DEST | A.RAYTRACING_ACCELERATION_STRUCTURE_WRITE)
UAV_LIKE = A.UNORDERED_ACCESS | A.RAYTRACING_ACCELERATION_STRUCTURE_WRITE
DISCARDABLE_STATES = {State.RENDER_TARGET, State.DEPTH_WRITE, State.UNORDERED_ACCESS}


@dataclass(frozen=True)
class Resource:
    name: str
    kind: Kind
    mips: int = 1
    arrays: int = 1
    planes: int = 1
    size: int = 65536
    simultaneous: bool = False
    acceleration_structure: bool = False

    @property
    def count(self):
        return self.mips * self.arrays * self.planes if self.kind == Kind.TEXTURE else 1


@dataclass(frozen=True)
class Range:
    index_or_first_mip: int = ALL_SUBRESOURCES
    mips: int = 0
    first_array: int = 0
    arrays: int = 0
    first_plane: int = 0
    planes: int = 0


@dataclass(frozen=True)
class Barrier:
    sync_before: Sync
    sync_after: Sync
    access_before: Access
    access_after: Access
    layout_before: Layout = Layout.UNDEFINED
    layout_after: Layout = Layout.UNDEFINED
    resource: Resource | None = None
    range: Range = Range()
    discard: bool = False
    offset: int = 0
    size: int = WHOLE_BUFFER


@dataclass(frozen=True)
class Group:
    kind: Kind
    barriers: tuple


@dataclass(frozen=True)
class Legacy:
    resource: Resource
    before: State
    after: State
    subresource: int = ALL_SUBRESOURCES


@dataclass
class Finding:
    rule: str
    severity: str
    where: str


@dataclass
class Tracker:
    layouts: dict = field(default_factory=dict)
    legacy: dict = field(default_factory=dict)
    last_sync_after: dict = field(default_factory=dict)
    ended: set = field(default_factory=set)
    splits: dict = field(default_factory=dict)


def expand(sync):
    value = int(sync) & ~int(S.SPLIT)
    for aggregate, members in SYNC_COVERS.items():
        if value & aggregate:
            value |= int(members)
    return value


def bits(flags):
    return [member for member in type(flags) if member.value and member.value & flags.value == member.value
            and bin(member.value).count("1") == 1]


def subresources(resource, rng):
    if resource.kind != Kind.TEXTURE:
        return [0], True
    if rng.mips == 0:
        if rng.index_or_first_mip == ALL_SUBRESOURCES:
            return list(range(resource.count)), True
        return [rng.index_or_first_mip], rng.index_or_first_mip < resource.count
    inside = (rng.index_or_first_mip + rng.mips <= resource.mips
              and rng.first_array + rng.arrays <= resource.arrays
              and rng.first_plane + rng.planes <= resource.planes and rng.arrays > 0 and rng.planes > 0)
    if not inside:
        return [], False
    indices = []
    for plane in range(rng.first_plane, rng.first_plane + rng.planes):
        for array in range(rng.first_array, rng.first_array + rng.arrays):
            for mip in range(rng.index_or_first_mip, rng.index_or_first_mip + rng.mips):
                indices.append(mip + array * resource.mips + plane * resource.mips * resource.arrays)
    return indices, True


def split_phase(barrier):
    if barrier.sync_after == S.SPLIT:
        return SPLIT_BEGIN
    if barrier.sync_before == S.SPLIT:
        return SPLIT_END
    return SPLIT_NONE


class Validator:
    def __init__(self, queue, enhanced_supported=True):
        self.queue = queue
        self.enhanced_supported = enhanced_supported
        self.tracker = Tracker()
        self.findings = []

    def report(self, rule, where, severity="error"):
        self.findings.append(Finding(rule, severity, where))

    def record(self, commands, initial_layouts=None, initial_legacy=None):
        for key, value in (initial_layouts or {}).items():
            self.tracker.layouts[key] = value
        for key, value in (initial_legacy or {}).items():
            self.tracker.legacy[key] = value
        if not self.enhanced_supported and any(isinstance(command, list) for command in commands):
            self.report("device-support", "call")
        for position, command in enumerate(commands):
            if isinstance(command, Legacy):
                self.legacy(command, f"command {position}")
            else:
                self.groups(command, f"command {position}")
        for (name, index), split in self.tracker.splits.items():
            resource = split[0]
            if resource.kind == Kind.BUFFER or resource.simultaneous or split[1].layout_after in COMMON_LAYOUTS:
                self.report("split-crosses-execution", f"{name}[{index}]", "warning")
        return self.findings

    def groups(self, groups, where):
        if not groups:
            self.report("empty", where, "warning")
        for group_index, group in enumerate(groups):
            here = f"{where} group {group_index}"
            if not group.barriers:
                self.report("empty", here, "warning")
            for index, barrier in enumerate(group.barriers):
                self.barrier(group.kind, barrier, f"{here} barrier {index}")

    def sides(self, barrier, where):
        for side, sync, access in (("before", barrier.sync_before, barrier.access_before),
                                   ("after", barrier.sync_after, barrier.access_after)):
            if int(sync) & ~int(QUEUE_SYNC[self.queue]):
                self.report("sync-queue", f"{where} {side}")
            if access & A.NO_ACCESS and access != A.NO_ACCESS:
                self.report("no-access-alone", f"{where} {side}")
            if access & A.GLOBAL:
                self.report("global-access-fence-only", f"{where} {side}")
            if sync == S.NONE and access != A.NO_ACCESS:
                self.report("sync-none-access", f"{where} {side}")
            plain = Access(int(access) & ~int(A.NO_ACCESS | A.GLOBAL))
            if int(plain) & ~int(QUEUE_ACCESS[self.queue]):
                self.report("access-queue", f"{where} {side}")
            if sync == S.SPLIT or sync == S.NONE:
                continue
            expanded = expand(sync)
            for bit in bits(plain):
                if bit in ACCESS_SYNC and not expanded & int(ACCESS_SYNC[bit]):
                    self.report("access-sync", f"{where} {side} {bit.name}")
        if barrier.access_before == A.COMMON:
            self.report("common-access-before", where, "warning")

    def barrier(self, kind, barrier, where):
        resource = barrier.resource
        if kind == Kind.GLOBAL:
            if resource is not None:
                self.report("type-resource", where)
            if S.SPLIT in (barrier.sync_before, barrier.sync_after):
                self.report("global-split", where)
            self.sides(barrier, where)
            return
        if resource is None or resource.kind != kind:
            self.report("type-resource", where)
            return
        self.sides(barrier, where)
        if resource.acceleration_structure:
            if barrier.access_after == A.COMMON:
                self.report("rtas-common-after", where)
        elif (barrier.access_before | barrier.access_after) & (A.RAYTRACING_ACCELERATION_STRUCTURE_READ
                                                               | A.RAYTRACING_ACCELERATION_STRUCTURE_WRITE):
            self.report("rtas-access", where)
        if kind == Kind.BUFFER:
            if barrier.offset != 0 or barrier.size not in (WHOLE_BUFFER, resource.size):
                self.report("buffer-range", where)
            indices, inside = [0], True
        else:
            indices, inside = subresources(resource, barrier.range)
            if not inside:
                self.report("subresource-range", where)
                return
            self.layouts(barrier, resource, where)
        self.sequence(barrier, resource, indices, where)

    def layouts(self, barrier, resource, where):
        before, after = barrier.layout_before, barrier.layout_after
        both_undefined = before == L.UNDEFINED and after == L.UNDEFINED
        for side, layout, access in (("before", before, barrier.access_before),
                                     ("after", after, barrier.access_after)):
            if layout == L.UNDEFINED:
                if not both_undefined and access != A.NO_ACCESS:
                    self.report("undefined-access", f"{where} {side}")
                continue
            allowed = QUEUE_LAYOUTS[self.queue]
            if layout not in allowed:
                self.report("layout-queue", f"{where} {side} {layout.name}")
            if resource.simultaneous and layout != L.COMMON:
                self.report("simultaneous-layout", f"{where} {side}")
            plain = Access(int(access) & ~int(A.NO_ACCESS))
            permitted = SIMULTANEOUS_COMMON if resource.simultaneous else LAYOUT_ACCESS.get(layout, Access(0))
            if access != A.NO_ACCESS and int(plain) & ~int(permitted):
                self.report("layout-access", f"{where} {side} {layout.name}")
        accessible = L.DIRECT_QUEUE_GENERIC_READ_COMPUTE_QUEUE_ACCESSIBLE
        if self.queue != Queue.DIRECT and before != after and accessible in (before, after):
            self.report("layout-queue", f"{where} transition {accessible.name}")
        if barrier.discard and before != L.UNDEFINED:
            self.report("discard-layout", where)

    def sequence(self, barrier, resource, indices, where):
        phase = split_phase(barrier)
        for index in indices:
            key = (resource.name, index)
            pending = self.tracker.splits.get(key)
            if phase == SPLIT_END:
                if pending is None:
                    self.report("split-unmatched", where)
                elif not same_transition(pending[1], barrier):
                    self.report("split-mismatch", where)
                self.tracker.splits.pop(key, None)
            elif pending is not None:
                self.report("split-interrupted", where)
                self.tracker.splits.pop(key, None)
            if key in self.tracker.ended:
                self.report("sync-none-followed", where)
            previous = self.tracker.last_sync_after.get(key)
            if barrier.sync_before == S.NONE and previous is not None:
                self.report("sync-none-preceded", where)
            if (previous is not None and phase != SPLIT_END and barrier.sync_before not in (S.NONE, S.SPLIT)
                    and previous not in (S.NONE, S.SPLIT) and expand(previous) & ~expand(barrier.sync_before)):
                self.report("sync-chain", where)
            legacy = self.tracker.legacy.get(key)
            if legacy is not None and legacy != State.COMMON:
                self.report("legacy-not-common", where)
            if resource.kind == Kind.TEXTURE and not resource.simultaneous:
                known = self.tracker.layouts.get(key)
                if (barrier.layout_before != L.UNDEFINED and known is not None
                        and known != barrier.layout_before and phase != SPLIT_END):
                    self.report("layout-mismatch", f"{where} subresource {index}")
                if phase != SPLIT_BEGIN:
                    self.tracker.layouts[key] = barrier.layout_after
            if phase == SPLIT_BEGIN:
                self.tracker.splits[key] = (resource, barrier)
            self.tracker.last_sync_after[key] = barrier.sync_after
            if barrier.sync_after == S.NONE:
                self.tracker.ended.add(key)
            self.tracker.legacy.pop(key, None)

    def legacy(self, command, where):
        indices = list(range(command.resource.count)) if command.subresource == ALL_SUBRESOURCES \
            else [command.subresource]
        for index in indices:
            key = (command.resource.name, index)
            layout = self.tracker.layouts.get(key)
            if command.resource.kind == Kind.TEXTURE and layout is not None and layout not in COMMON_LAYOUTS:
                self.report("enhanced-not-common", where)
            current = self.tracker.legacy.get(key, State.COMMON)
            if current != command.before:
                self.report("legacy-state-mismatch", where)
            self.tracker.legacy[key] = command.after
            self.tracker.layouts.pop(key, None)


def same_transition(first, second):
    return (first.layout_before, first.layout_after, first.access_before, first.access_after) == \
        (second.layout_before, second.layout_after, second.access_before, second.access_after)


def required_state(access):
    state = State.COMMON
    for bit in bits(Access(int(access) & ~int(A.NO_ACCESS | A.GLOBAL))):
        state |= ACCESS_STATE.get(bit, State.COMMON)
    return state


class Translator:
    """Legacy ResourceBarrier records for a host without enhanced barriers."""

    def __init__(self):
        self.states = {}

    def state(self, resource, index):
        return self.states.get((resource.name, index), State.COMMON)

    def translate(self, groups):
        records = []
        deactivated = []
        for group in groups:
            for barrier in group.barriers:
                if group.kind == Kind.GLOBAL:
                    if barrier.access_before & UAV_LIKE or barrier.access_before == A.COMMON:
                        records.append(("uav", None))
                    if barrier.access_before & (WRITE_ACCESS & ~UAV_LIKE):
                        records.append(("tracked-writes", None))
                    continue
                resource = barrier.resource
                if barrier.access_after == A.NO_ACCESS and barrier.access_before != A.NO_ACCESS:
                    deactivated.append(resource)
                if barrier.access_before == A.NO_ACCESS and barrier.access_after != A.NO_ACCESS and deactivated:
                    records.append(("aliasing", deactivated[-1].name, resource.name))
                if group.kind == Kind.TEXTURE:
                    records.extend(self.texture(barrier))
                else:
                    records.extend(self.buffer(barrier))
        return records

    def flags(self, barrier):
        phase = split_phase(barrier)
        return {SPLIT_BEGIN: "begin", SPLIT_END: "end"}.get(phase, "")

    def texture(self, barrier):
        resource = barrier.resource
        indices, _ = subresources(resource, barrier.range)
        whole = len(indices) == resource.count
        if barrier.layout_after == L.UNDEFINED:
            if barrier.layout_before == L.UNDEFINED and barrier.access_before & UAV_LIKE:
                return [("uav", resource.name)]
            return []
        target = LAYOUT_STATE[barrier.layout_after]
        records = []
        changed = [index for index in indices if self.state(resource, index) != target]
        flag = self.flags(barrier)
        if changed:
            if whole and len(changed) == resource.count and len({self.state(resource, i) for i in changed}) == 1:
                records.append(("transition", resource.name, ALL_SUBRESOURCES,
                                self.state(resource, changed[0]), target, flag))
            else:
                records.extend(("transition", resource.name, index, self.state(resource, index), target, flag)
                               for index in changed)
        elif barrier.access_before & A.UNORDERED_ACCESS and barrier.access_after & A.UNORDERED_ACCESS:
            records.append(("uav", resource.name))
        if split_phase(barrier) != SPLIT_BEGIN:
            for index in indices:
                self.states[(resource.name, index)] = target
        if barrier.discard and target in DISCARDABLE_STATES and split_phase(barrier) != SPLIT_BEGIN:
            records.append(("discard", resource.name, ALL_SUBRESOURCES if whole else tuple(indices)))
        return records

    def buffer(self, barrier):
        resource = barrier.resource
        if barrier.access_after == A.NO_ACCESS:
            return []
        current = self.state(resource, 0)
        target = required_state(barrier.access_after)
        if barrier.access_after == A.COMMON:
            target = State.COMMON
        if current == target or (target != State.COMMON and target & current == target
                                 and not target & State.UNORDERED_ACCESS):
            if barrier.access_before & UAV_LIKE and barrier.access_after & UAV_LIKE:
                return [("uav", resource.name)]
            return []
        self.states[(resource.name, 0)] = target
        return [("transition", resource.name, 0, current, target, self.flags(barrier))]
