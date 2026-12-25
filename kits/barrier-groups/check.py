"""Grouped enhanced barrier cases: validation verdicts, host translation and structure layout."""

import argparse
import ctypes as c
import sys

from model import (
    ALL_SUBRESOURCES, Access as A, Barrier, Group, Kind, Layout as L, Legacy, Queue, Range, Resource,
    State, Sync as S, Translator, Validator,
)

TEXTURE = Resource("texture", Kind.TEXTURE, mips=4, arrays=2)
DEPTH = Resource("depth", Kind.TEXTURE, planes=2)
SHARED = Resource("shared", Kind.TEXTURE, simultaneous=True)
BUFFER = Resource("buffer", Kind.BUFFER, size=4096)
ALIAS = Resource("alias", Kind.TEXTURE)
STRUCTURE = Resource("structure", Kind.BUFFER, acceleration_structure=True)
RESOURCES = (TEXTURE, DEPTH, SHARED, BUFFER, ALIAS, STRUCTURE)


def texture(sync_before, sync_after, access_before, access_after, layout_before, layout_after,
            resource=TEXTURE, rng=Range(), discard=False):
    return Barrier(sync_before, sync_after, access_before, access_after, layout_before, layout_after,
                   resource, rng, discard)


def buffer(sync_before, sync_after, access_before, access_after, resource=BUFFER, offset=0, size=None):
    return Barrier(sync_before, sync_after, access_before, access_after, resource=resource, offset=offset,
                   size=size if size is not None else 0xFFFFFFFFFFFFFFFF)


def glob(sync_before, sync_after, access_before, access_after):
    return Barrier(sync_before, sync_after, access_before, access_after)


def one(kind, *barriers):
    return [Group(kind, tuple(barriers))]


RT_TO_SRV = texture(S.RENDER_TARGET, S.PIXEL_SHADING, A.RENDER_TARGET, A.SHADER_RESOURCE,
                    L.RENDER_TARGET, L.SHADER_RESOURCE)
WHOLE_RT = {(TEXTURE.name, index): L.RENDER_TARGET for index in range(TEXTURE.count)}
WHOLE_RT_STATE = {(TEXTURE.name, index): State.RENDER_TARGET for index in range(TEXTURE.count)}
SRV = State.NON_PIXEL_SHADER_RESOURCE | State.PIXEL_SHADER_RESOURCE


class Case:
    def __init__(self, name, title, commands, errors=(), warnings=(), queue=Queue.DIRECT, layouts=None,
                 states=None, translation=None, legacy=None):
        self.name, self.title, self.commands = name, title, commands
        self.errors, self.warnings, self.queue = set(errors), set(warnings), queue
        self.layouts, self.states, self.translation, self.legacy = layouts, states, translation, legacy


CASES = [
    Case("V01", "render target to shader resource", [one(Kind.TEXTURE, RT_TO_SRV)], layouts=WHOLE_RT,
         states=WHOLE_RT_STATE,
         translation=[("transition", "texture", ALL_SUBRESOURCES, State.RENDER_TARGET, SRV, "")]),
    Case("V02", "layout before differs from the recorded layout", [one(Kind.TEXTURE, RT_TO_SRV)],
         errors={"layout-mismatch"}, layouts={(TEXTURE.name, 0): L.UNORDERED_ACCESS}),
    Case("V03", "access incompatible with its sync scope",
         [one(Kind.TEXTURE, texture(S.COPY, S.PIXEL_SHADING, A.RENDER_TARGET, A.SHADER_RESOURCE,
                                    L.RENDER_TARGET, L.SHADER_RESOURCE))],
         errors={"access-sync"}, layouts=WHOLE_RT),
    Case("V04", "aggregate DRAW scope covers render target access",
         [one(Kind.TEXTURE, texture(S.DRAW, S.ALL_SHADING, A.RENDER_TARGET, A.SHADER_RESOURCE,
                                    L.RENDER_TARGET, L.SHADER_RESOURCE))], layouts=WHOLE_RT),
    Case("V05", "access incompatible with the layout",
         [one(Kind.TEXTURE, texture(S.RENDER_TARGET, S.COPY, A.RENDER_TARGET, A.COPY_DEST,
                                    L.RENDER_TARGET, L.SHADER_RESOURCE))],
         errors={"layout-access"}, layouts=WHOLE_RT),
    Case("V06", "NO_ACCESS combined with another access",
         [one(Kind.BUFFER, buffer(S.COPY, S.NONE, A.COPY_DEST, A.NO_ACCESS | A.COPY_SOURCE))],
         errors={"no-access-alone", "sync-none-access"}),
    Case("V07", "SYNC_NONE after requires NO_ACCESS",
         [one(Kind.BUFFER, buffer(S.COPY, S.NONE, A.COPY_DEST, A.SHADER_RESOURCE))], errors={"sync-none-access"}),
    Case("V08", "a barrier after SyncAfter NONE on the same buffer",
         [one(Kind.BUFFER, buffer(S.COPY, S.NONE, A.COPY_DEST, A.NO_ACCESS),
              buffer(S.COPY, S.COMPUTE_SHADING, A.COPY_DEST, A.SHADER_RESOURCE))],
         errors={"sync-none-followed"}),
    Case("V09", "SyncBefore NONE after an earlier barrier",
         [one(Kind.BUFFER, buffer(S.COPY, S.COMPUTE_SHADING, A.COPY_DEST, A.SHADER_RESOURCE),
              buffer(S.NONE, S.COPY, A.NO_ACCESS, A.COPY_DEST))],
         errors={"sync-none-preceded"}),
    Case("V10", "later SyncBefore must contain the earlier SyncAfter",
         [one(Kind.BUFFER, buffer(S.COPY, S.COMPUTE_SHADING, A.COPY_DEST, A.SHADER_RESOURCE),
              buffer(S.PIXEL_SHADING, S.COPY, A.SHADER_RESOURCE, A.COPY_DEST))],
         errors={"sync-chain"}),
    Case("V11", "ALL_SHADING contains an earlier COMPUTE_SHADING scope",
         [one(Kind.BUFFER, buffer(S.COPY, S.COMPUTE_SHADING, A.COPY_DEST, A.UNORDERED_ACCESS),
              buffer(S.ALL_SHADING, S.COMPUTE_SHADING, A.UNORDERED_ACCESS, A.UNORDERED_ACCESS))],
         translation=[("transition", "buffer", 0, State.COMMON, State.UNORDERED_ACCESS, ""), ("uav", "buffer")]),
    Case("V12", "subresource range outside the texture",
         [one(Kind.TEXTURE, texture(S.RENDER_TARGET, S.PIXEL_SHADING, A.RENDER_TARGET, A.SHADER_RESOURCE,
                                    L.RENDER_TARGET, L.SHADER_RESOURCE, rng=Range(2, 3, 0, 1, 0, 1)))],
         errors={"subresource-range"}, layouts=WHOLE_RT),
    Case("V13", "subresource index outside the texture",
         [one(Kind.TEXTURE, texture(S.RENDER_TARGET, S.PIXEL_SHADING, A.RENDER_TARGET, A.SHADER_RESOURCE,
                                    L.RENDER_TARGET, L.SHADER_RESOURCE, rng=Range(8)))],
         errors={"subresource-range"}, layouts=WHOLE_RT),
    Case("V14", "mip and array range translates per subresource",
         [one(Kind.TEXTURE, texture(S.RENDER_TARGET, S.PIXEL_SHADING, A.RENDER_TARGET, A.SHADER_RESOURCE,
                                    L.RENDER_TARGET, L.SHADER_RESOURCE, rng=Range(1, 2, 1, 1, 0, 1)))],
         layouts=WHOLE_RT, states=WHOLE_RT_STATE,
         translation=[("transition", "texture", 5, State.RENDER_TARGET, SRV, ""),
                      ("transition", "texture", 6, State.RENDER_TARGET, SRV, "")]),
    Case("V15", "plane range on a depth texture",
         [one(Kind.TEXTURE, texture(S.DEPTH_STENCIL, S.PIXEL_SHADING, A.DEPTH_STENCIL_WRITE, A.SHADER_RESOURCE,
                                    L.DEPTH_STENCIL_WRITE, L.SHADER_RESOURCE, DEPTH, Range(0, 1, 0, 1, 1, 1)))],
         layouts={(DEPTH.name, 0): L.DEPTH_STENCIL_WRITE, (DEPTH.name, 1): L.DEPTH_STENCIL_WRITE},
         states={(DEPTH.name, 0): State.DEPTH_WRITE, (DEPTH.name, 1): State.DEPTH_WRITE},
         translation=[("transition", "depth", 1, State.DEPTH_WRITE, SRV, "")]),
    Case("V16", "discard from UNDEFINED into a render target",
         [one(Kind.TEXTURE, texture(S.NONE, S.RENDER_TARGET, A.NO_ACCESS, A.RENDER_TARGET,
                                    L.UNDEFINED, L.RENDER_TARGET, discard=True))],
         translation=[("transition", "texture", ALL_SUBRESOURCES, State.COMMON, State.RENDER_TARGET, ""),
                      ("discard", "texture", ALL_SUBRESOURCES)]),
    Case("V17", "discard with a defined layout before",
         [one(Kind.TEXTURE, texture(S.PIXEL_SHADING, S.RENDER_TARGET, A.SHADER_RESOURCE, A.RENDER_TARGET,
                                    L.SHADER_RESOURCE, L.RENDER_TARGET, discard=True))],
         errors={"discard-layout"}),
    Case("V18", "UNDEFINED on one side needs NO_ACCESS there",
         [one(Kind.TEXTURE, texture(S.COPY, S.RENDER_TARGET, A.COPY_DEST, A.RENDER_TARGET,
                                    L.UNDEFINED, L.RENDER_TARGET))],
         errors={"undefined-access"}),
    Case("V19", "UNDEFINED on both sides is a memory barrier",
         [one(Kind.TEXTURE, texture(S.COMPUTE_SHADING, S.COMPUTE_SHADING, A.UNORDERED_ACCESS,
                                    A.UNORDERED_ACCESS, L.UNDEFINED, L.UNDEFINED))],
         translation=[("uav", "texture")]),
    Case("V20", "split begin and matching end",
         [one(Kind.TEXTURE, texture(S.RENDER_TARGET, S.SPLIT, A.RENDER_TARGET, A.SHADER_RESOURCE,
                                    L.RENDER_TARGET, L.SHADER_RESOURCE)),
          one(Kind.TEXTURE, texture(S.SPLIT, S.PIXEL_SHADING, A.RENDER_TARGET, A.SHADER_RESOURCE,
                                    L.RENDER_TARGET, L.SHADER_RESOURCE))],
         layouts=WHOLE_RT, states=WHOLE_RT_STATE,
         translation=[("transition", "texture", ALL_SUBRESOURCES, State.RENDER_TARGET, SRV, "begin"),
                      ("transition", "texture", ALL_SUBRESOURCES, State.RENDER_TARGET, SRV, "end")]),
    Case("V21", "split end without a begin",
         [one(Kind.TEXTURE, texture(S.SPLIT, S.PIXEL_SHADING, A.RENDER_TARGET, A.SHADER_RESOURCE,
                                    L.RENDER_TARGET, L.SHADER_RESOURCE))],
         errors={"split-unmatched"}, layouts=WHOLE_RT),
    Case("V22", "split end with another layout",
         [one(Kind.TEXTURE, texture(S.RENDER_TARGET, S.SPLIT, A.RENDER_TARGET, A.SHADER_RESOURCE,
                                    L.RENDER_TARGET, L.SHADER_RESOURCE)),
          one(Kind.TEXTURE, texture(S.SPLIT, S.COPY, A.RENDER_TARGET, A.COPY_SOURCE,
                                    L.RENDER_TARGET, L.COPY_SOURCE))],
         errors={"split-mismatch"}, layouts=WHOLE_RT),
    Case("V23", "another barrier inside a split",
         [one(Kind.TEXTURE, texture(S.RENDER_TARGET, S.SPLIT, A.RENDER_TARGET, A.SHADER_RESOURCE,
                                    L.RENDER_TARGET, L.SHADER_RESOURCE)),
          one(Kind.TEXTURE, texture(S.RENDER_TARGET, S.RENDER_TARGET, A.RENDER_TARGET, A.RENDER_TARGET,
                                    L.RENDER_TARGET, L.RENDER_TARGET))],
         errors={"split-interrupted"}, layouts=WHOLE_RT),
    Case("V24", "global barriers cannot be split",
         [one(Kind.GLOBAL, glob(S.COMPUTE_SHADING, S.SPLIT, A.UNORDERED_ACCESS, A.SHADER_RESOURCE))],
         errors={"global-split"}),
    Case("V25", "an open buffer split at the end of the list",
         [one(Kind.BUFFER, buffer(S.COPY, S.SPLIT, A.COPY_DEST, A.SHADER_RESOURCE))],
         warnings={"split-crosses-execution"}),
    Case("V26", "global UAV barrier",
         [one(Kind.GLOBAL, glob(S.COMPUTE_SHADING, S.COMPUTE_SHADING, A.UNORDERED_ACCESS, A.UNORDERED_ACCESS))],
         translation=[("uav", None)]),
    Case("V27", "global barrier after copy writes needs tracked transitions",
         [one(Kind.GLOBAL, glob(S.COPY, S.COMPUTE_SHADING, A.COPY_DEST, A.SHADER_RESOURCE))],
         translation=[("tracked-writes", None)]),
    Case("V28", "a buffer group naming a texture",
         [one(Kind.BUFFER, buffer(S.COPY, S.COPY, A.COPY_DEST, A.COPY_SOURCE, TEXTURE))],
         errors={"type-resource"}),
    Case("V29", "a texture group naming a buffer",
         [one(Kind.TEXTURE, texture(S.COPY, S.COPY, A.COPY_DEST, A.COPY_SOURCE, L.COPY_DEST, L.COPY_SOURCE,
                                    BUFFER))],
         errors={"type-resource"}),
    Case("V30", "buffer barrier with a partial range",
         [one(Kind.BUFFER, buffer(S.COPY, S.COPY, A.COPY_DEST, A.COPY_SOURCE, offset=256, size=512))],
         errors={"buffer-range"}),
    Case("V31", "buffer barrier with the exact buffer size",
         [one(Kind.BUFFER, buffer(S.COPY, S.COMPUTE_SHADING, A.COPY_DEST, A.SHADER_RESOURCE, size=4096))],
         translation=[("transition", "buffer", 0, State.COMMON, SRV, "")]),
    Case("V32", "empty group list and empty group", [[], one(Kind.BUFFER)], warnings={"empty"}),
    Case("V33", "render target layout on a compute queue",
         [one(Kind.TEXTURE, texture(S.COMPUTE_SHADING, S.COMPUTE_SHADING, A.UNORDERED_ACCESS, A.SHADER_RESOURCE,
                                    L.UNORDERED_ACCESS, L.RENDER_TARGET))],
         errors={"layout-queue", "layout-access"}, queue=Queue.COMPUTE),
    Case("V34", "direct-queue layout on a compute queue",
         [one(Kind.TEXTURE, texture(S.COMPUTE_SHADING, S.COMPUTE_SHADING, A.UNORDERED_ACCESS,
                                    A.UNORDERED_ACCESS, L.UNORDERED_ACCESS, L.DIRECT_QUEUE_UNORDERED_ACCESS))],
         errors={"layout-queue"}, queue=Queue.COMPUTE),
    Case("V35", "compute-queue layouts on a compute queue",
         [one(Kind.TEXTURE, texture(S.COMPUTE_SHADING, S.COPY, A.UNORDERED_ACCESS, A.COPY_SOURCE,
                                    L.COMPUTE_QUEUE_UNORDERED_ACCESS, L.COMPUTE_QUEUE_COPY_SOURCE))],
         queue=Queue.COMPUTE,
         translation=[("transition", "texture", ALL_SUBRESOURCES, State.COMMON, State.COPY_SOURCE, "")]),
    Case("V36", "copy queue accepts only COMMON and copy access",
         [one(Kind.TEXTURE, texture(S.COPY, S.COPY, A.COPY_DEST, A.SHADER_RESOURCE, L.COMMON, L.SHADER_RESOURCE))],
         errors={"layout-queue", "access-queue", "access-sync"}, queue=Queue.COPY),
    Case("V37", "compute-accessible generic read transitions only on direct queues",
         [one(Kind.TEXTURE, texture(S.COMPUTE_SHADING, S.COMPUTE_SHADING, A.SHADER_RESOURCE, A.SHADER_RESOURCE,
                                    L.SHADER_RESOURCE, L.DIRECT_QUEUE_GENERIC_READ_COMPUTE_QUEUE_ACCESSIBLE))],
         errors={"layout-queue"}, queue=Queue.COMPUTE),
    Case("V38", "simultaneous-access texture keeps COMMON",
         [one(Kind.TEXTURE, texture(S.RENDER_TARGET, S.PIXEL_SHADING, A.RENDER_TARGET, A.SHADER_RESOURCE,
                                    L.COMMON, L.SHADER_RESOURCE, SHARED))],
         errors={"simultaneous-layout"}),
    Case("V39", "simultaneous-access texture in COMMON with render target access",
         [one(Kind.TEXTURE, texture(S.RENDER_TARGET, S.PIXEL_SHADING, A.RENDER_TARGET, A.SHADER_RESOURCE,
                                    L.COMMON, L.COMMON, SHARED))]),
    Case("V40", "acceleration structure access on an ordinary buffer",
         [one(Kind.BUFFER, buffer(S.BUILD_RAYTRACING_ACCELERATION_STRUCTURE, S.RAYTRACING,
                                  A.RAYTRACING_ACCELERATION_STRUCTURE_WRITE, A.RAYTRACING_ACCELERATION_STRUCTURE_READ))],
         errors={"rtas-access"}),
    Case("V41", "COMMON access after on an acceleration structure buffer",
         [one(Kind.BUFFER, buffer(S.BUILD_RAYTRACING_ACCELERATION_STRUCTURE, S.ALL,
                                  A.RAYTRACING_ACCELERATION_STRUCTURE_WRITE, A.COMMON, STRUCTURE))],
         errors={"rtas-common-after"}),
    Case("V42", "fence-only GLOBAL access in an ordinary barrier",
         [one(Kind.GLOBAL, glob(S.COPY, S.COPY, A.COPY_DEST | A.GLOBAL, A.COPY_SOURCE))],
         errors={"global-access-fence-only"}),
    Case("V43", "COMMON access before is discouraged",
         [one(Kind.BUFFER, buffer(S.ALL, S.COPY, A.COMMON, A.COPY_DEST))], warnings={"common-access-before"},
         translation=[("transition", "buffer", 0, State.COMMON, State.COPY_DEST, "")]),
    Case("V44", "enhanced barrier on a resource left in a legacy state",
         [Legacy(BUFFER, State.COMMON, State.COPY_DEST),
          one(Kind.BUFFER, buffer(S.COPY, S.COMPUTE_SHADING, A.COPY_DEST, A.SHADER_RESOURCE))],
         errors={"legacy-not-common"}),
    Case("V45", "legacy transition back to COMMON before an enhanced barrier",
         [Legacy(BUFFER, State.COMMON, State.COPY_DEST), Legacy(BUFFER, State.COPY_DEST, State.COMMON),
          one(Kind.BUFFER, buffer(S.COPY, S.COMPUTE_SHADING, A.COPY_DEST, A.SHADER_RESOURCE))]),
    Case("V46", "legacy transition on a texture with an enhanced layout",
         [one(Kind.TEXTURE, RT_TO_SRV), Legacy(TEXTURE, State.COMMON, State.COPY_SOURCE)],
         errors={"enhanced-not-common"}, layouts=WHOLE_RT),
    Case("V47", "legacy transition after returning the texture to COMMON",
         [one(Kind.TEXTURE, texture(S.RENDER_TARGET, S.ALL, A.RENDER_TARGET, A.COPY_SOURCE,
                                    L.RENDER_TARGET, L.COMMON)),
          Legacy(TEXTURE, State.COMMON, State.COPY_SOURCE)], layouts=WHOLE_RT),
    Case("V48", "aliasing hand-off between two placed textures",
         [one(Kind.TEXTURE, texture(S.PIXEL_SHADING, S.NONE, A.SHADER_RESOURCE, A.NO_ACCESS,
                                    L.SHADER_RESOURCE, L.UNDEFINED),
              texture(S.NONE, S.RENDER_TARGET, A.NO_ACCESS, A.RENDER_TARGET, L.UNDEFINED, L.RENDER_TARGET,
                      ALIAS, discard=True))],
         layouts={(TEXTURE.name, index): L.SHADER_RESOURCE for index in range(TEXTURE.count)},
         states={(TEXTURE.name, index): SRV for index in range(TEXTURE.count)},
         translation=[("aliasing", "texture", "alias"),
                      ("transition", "alias", ALL_SUBRESOURCES, State.COMMON, State.RENDER_TARGET, ""),
                      ("discard", "alias", ALL_SUBRESOURCES)]),
    Case("V49", "sync scope not available on a compute queue",
         [one(Kind.BUFFER, buffer(S.DRAW, S.COMPUTE_SHADING, A.UNORDERED_ACCESS, A.SHADER_RESOURCE))],
         errors={"sync-queue"}, queue=Queue.COMPUTE),
    Case("V50", "device without enhanced barriers", [one(Kind.GLOBAL, glob(S.ALL, S.ALL, A.COPY_DEST, A.COPY_SOURCE))],
         errors={"device-support"}, legacy=False),
]


class GlobalBarrier(c.Structure):
    _fields_ = [("sync_before", c.c_uint32), ("sync_after", c.c_uint32),
                ("access_before", c.c_uint32), ("access_after", c.c_uint32)]


class SubresourceRange(c.Structure):
    _fields_ = [("index_or_first_mip", c.c_uint32), ("mips", c.c_uint32), ("first_array", c.c_uint32),
                ("arrays", c.c_uint32), ("first_plane", c.c_uint32), ("planes", c.c_uint32)]


class TextureBarrier(c.Structure):
    _fields_ = [("sync_before", c.c_uint32), ("sync_after", c.c_uint32), ("access_before", c.c_uint32),
                ("access_after", c.c_uint32), ("layout_before", c.c_uint32), ("layout_after", c.c_uint32),
                ("resource", c.c_void_p), ("range", SubresourceRange), ("flags", c.c_uint32)]


class BufferBarrier(c.Structure):
    _fields_ = [("sync_before", c.c_uint32), ("sync_after", c.c_uint32), ("access_before", c.c_uint32),
                ("access_after", c.c_uint32), ("resource", c.c_void_p), ("offset", c.c_uint64),
                ("size", c.c_uint64)]


class BarrierGroup(c.Structure):
    _fields_ = [("kind", c.c_uint32), ("count", c.c_uint32), ("barriers", c.c_void_p)]


LAYOUT = {
    GlobalBarrier: (16, {}),
    TextureBarrier: (64, {"resource": 24, "range": 32, "flags": 56}),
    BufferBarrier: (40, {"resource": 16, "offset": 24, "size": 32}),
    BarrierGroup: (16, {"barriers": 8}),
}
STRUCTURE = {Kind.GLOBAL: GlobalBarrier, Kind.TEXTURE: TextureBarrier, Kind.BUFFER: BufferBarrier}


def encode(groups, handles):
    keep = []
    records = (BarrierGroup * max(len(groups), 1))()
    for index, group in enumerate(groups):
        kind = STRUCTURE[group.kind]
        array = (kind * max(len(group.barriers), 1))()
        for slot, barrier in enumerate(group.barriers):
            fields = dict(sync_before=int(barrier.sync_before), sync_after=int(barrier.sync_after),
                          access_before=int(barrier.access_before), access_after=int(barrier.access_after))
            if group.kind == Kind.TEXTURE:
                fields.update(layout_before=int(barrier.layout_before), layout_after=int(barrier.layout_after),
                              resource=handles.get(barrier.resource), flags=int(barrier.discard),
                              range=SubresourceRange(*barrier.range.__dict__.values()))
            elif group.kind == Kind.BUFFER:
                fields.update(resource=handles.get(barrier.resource), offset=barrier.offset, size=barrier.size)
            array[slot] = kind(**fields)
        keep.append(array)
        records[index] = BarrierGroup(int(group.kind), len(group.barriers), c.addressof(array))
    return records, keep


def decode(records, count, resources):
    groups = []
    for index in range(count):
        record = records[index]
        kind = Kind(record.kind)
        array = c.cast(record.barriers, c.POINTER(STRUCTURE[kind]))
        barriers = []
        for slot in range(record.count):
            item = array[slot]
            common = (S(item.sync_before), S(item.sync_after), A(item.access_before), A(item.access_after))
            if kind == Kind.TEXTURE:
                barriers.append(Barrier(*common, L(item.layout_before), L(item.layout_after),
                                        resources.get(item.resource),
                                        Range(*(getattr(item.range, name) for name, _ in SubresourceRange._fields_)),
                                        bool(item.flags & 1)))
            elif kind == Kind.BUFFER:
                barriers.append(Barrier(*common, resource=resources.get(item.resource), offset=item.offset,
                                        size=item.size))
            else:
                barriers.append(Barrier(*common))
        groups.append(Group(kind, tuple(barriers)))
    return groups


def layout_check():
    for kind, (size, offsets) in LAYOUT.items():
        if c.sizeof(kind) != size:
            return f"{kind.__name__} is {c.sizeof(kind)} bytes, expected {size}"
        for name, offset in offsets.items():
            if getattr(kind, name).offset != offset:
                return f"{kind.__name__}.{name} at {getattr(kind, name).offset}, expected {offset}"
    handles = {resource: 0x10000 + 0x100 * index for index, resource in enumerate(RESOURCES)}
    by_handle = {value: key for key, value in handles.items()}
    round_trips = 0
    for case in CASES:
        for command in case.commands:
            if isinstance(command, list) and command:
                records, keep = encode(command, handles)
                if decode(records, len(command), by_handle) != command:
                    return f"{case.name} does not survive encoding"
                del keep
                round_trips += 1
    return round_trips


def run_case(case):
    validator = Validator(case.queue, enhanced_supported=case.legacy is not False)
    findings = validator.record(case.commands, case.layouts)
    errors = {finding.rule for finding in findings if finding.severity == "error"}
    warnings = {finding.rule for finding in findings if finding.severity == "warning"}
    problems = []
    if errors != case.errors:
        problems.append(f"errors {sorted(errors)}, expected {sorted(case.errors)}")
    if warnings != case.warnings:
        problems.append(f"warnings {sorted(warnings)}, expected {sorted(case.warnings)}")
    if case.translation is not None:
        if case.errors:
            problems.append("translation expected for an invalid case")
        translator = Translator()
        translator.states.update(case.states or {})
        records = []
        for command in case.commands:
            if isinstance(command, list):
                records.extend(translator.translate(command))
        if records != case.translation:
            problems.append(f"translation {records}, expected {case.translation}")
    return problems


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--case")
    arguments = parser.parse_args()
    layout = layout_check()
    if isinstance(layout, str):
        print(f"FAIL layout {layout}")
        return 1
    print(f"layout pass sizes=16/64/40/16 round-trips={layout}")
    failures = 0
    for case in CASES:
        if arguments.case and case.name != arguments.case:
            continue
        problems = run_case(case)
        verdict = "invalid" if case.errors else "valid"
        detail = f"{verdict} {','.join(sorted(case.errors | case.warnings)) or '-'}"
        if case.translation is not None:
            detail += f" legacy={len(case.translation)}"
        if problems:
            failures += 1
            print(f"FAIL {case.name} {case.title}: {'; '.join(problems)}")
        else:
            print(f"pass {case.name} {case.title}: {detail}")
    valid = sum(not case.errors for case in CASES)
    translated = sum(case.translation is not None for case in CASES)
    print(f"cases: {len(CASES)} ({valid} valid, {len(CASES) - valid} invalid, {translated} translated), "
          f"{failures} failed")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
