#include <windows.h>
#include <array>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>

#include "addrinterface.h"

namespace {
constexpr uint64_t gib = 1ull << 30;

void* ADDR_API allocate(const ADDR_ALLOCSYSMEM_INPUT* input) {
    return std::malloc(input->sizeInBytes);
}

ADDR_E_RETURNCODE ADDR_API release(const ADDR_FREESYSMEM_INPUT* input) {
    std::free(input->pVirtAddr);
    return ADDR_OK;
}

struct Library {
    ADDR_HANDLE handle = nullptr;

    Library() {
        ADDR_CREATE_INPUT input{};
        input.size = sizeof(input);
        input.chipEngine = 0x0d;
        input.chipFamily = 0x8f;
        input.chipRevision = 0x28;
        input.callbacks.allocSysMem = allocate;
        input.callbacks.freeSysMem = release;
        input.createFlags.fillSizeFields = 1;
        input.minPitchAlignPixels = 1;
        ADDR_CREATE_OUTPUT output{};
        output.size = sizeof(output);
        if (AddrCreate(&input, &output) == ADDR_OK) {
            handle = output.hLib;
        }
    }

    ~Library() {
        if (handle != nullptr) {
            AddrDestroy(handle);
        }
    }
};

struct SparseAllocation {
    unsigned char* base;
    DWORD page_size;

    explicit SparseAllocation(uint64_t size) : base(static_cast<unsigned char*>(
        VirtualAlloc(nullptr, static_cast<SIZE_T>(size), MEM_RESERVE, PAGE_NOACCESS))) {
        SYSTEM_INFO info{};
        GetSystemInfo(&info);
        page_size = info.dwPageSize;
    }

    ~SparseAllocation() {
        if (base != nullptr) {
            VirtualFree(base, 0, MEM_RELEASE);
        }
    }

    unsigned char* commit(uint64_t offset, size_t size) const {
        if (base == nullptr) {
            return nullptr;
        }
        const uint64_t page_start = offset - offset % page_size;
        const size_t page_count = static_cast<size_t>(
            (offset - page_start + size + page_size - 1) / page_size);
        if (VirtualAlloc(base + page_start, page_count * page_size,
                         MEM_COMMIT, PAGE_READWRITE) == nullptr) {
            return nullptr;
        }
        return base + offset;
    }
};

bool expect(bool condition, const char* message) {
    if (!condition) {
        std::fprintf(stderr, "%s\n", message);
    }
    return condition;
}

ADDR2_COMPUTE_SURFACE_INFO_INPUT surface(AddrResourceType resource_type,
                                        AddrSwizzleMode mode,
                                        uint32_t width, uint32_t height,
                                        uint32_t depth, uint32_t mips) {
    ADDR2_COMPUTE_SURFACE_INFO_INPUT input{};
    input.size = sizeof(input);
    input.flags.texture = 1;
    input.flags.noMetadata = 1;
    input.resourceType = resource_type;
    input.swizzleMode = mode;
    input.format = ADDR_FMT_32_32_32_32;
    input.bpp = 128;
    input.width = width;
    input.height = height;
    input.numSlices = depth;
    input.numMipLevels = mips;
    input.numSamples = 1;
    input.numFrags = 1;
    return input;
}

bool check_micro_tiled_mips(ADDR_HANDLE handle, AddrSwizzleMode mode) {
    const auto input = surface(ADDR_RSRC_TEX_2D, mode, 16384, 16384, 1, 2);
    ADDR2_MIP_INFO mips[2]{};
    ADDR2_COMPUTE_SURFACE_INFO_OUTPUT output{};
    output.size = sizeof(output);
    output.pMipInfo = mips;
    return expect(Addr2ComputeSurfaceInfo(handle, &input, &output) == ADDR_OK,
                  "micro-tiled surface query failed") &&
           expect(output.surfSize == 5 * gib && output.sliceSize == 5 * gib,
                  "micro-tiled 4 GiB base mip was lost from the 5 GiB chain") &&
           expect(mips[0].macroBlockOffset == gib && mips[0].pitch == 16384 &&
                      mips[0].height == 16384 && mips[1].macroBlockOffset == 0,
                  "micro-tiled mip placement differs from the aligned geometry");
}

bool check_sparse_large_copy(ADDR_HANDLE handle) {
    const auto input = surface(ADDR_RSRC_TEX_3D, ADDR_SW_64KB_S, 8192, 8192, 16, 1);
    ADDR2_COMPUTE_SURFACE_INFO_OUTPUT layout{};
    layout.size = sizeof(layout);
    if (!expect(Addr2ComputeSurfaceInfo(handle, &input, &layout) == ADDR_OK &&
                    layout.surfSize == 16 * gib && layout.blockSlices == 16,
                "large thick surface geometry differs from expected 16 GiB slab")) {
        return false;
    }

    ADDR2_COMPUTE_SURFACE_ADDRFROMCOORD_INPUT coordinate{};
    coordinate.size = sizeof(coordinate);
    coordinate.x = 8191;
    coordinate.y = 8191;
    coordinate.flags = input.flags;
    coordinate.swizzleMode = input.swizzleMode;
    coordinate.resourceType = input.resourceType;
    coordinate.bpp = input.bpp;
    coordinate.unalignedWidth = input.width;
    coordinate.unalignedHeight = input.height;
    coordinate.numSlices = input.numSlices;
    coordinate.numMipLevels = input.numMipLevels;
    coordinate.numSamples = input.numSamples;
    coordinate.numFrags = input.numFrags;
    ADDR2_COMPUTE_SURFACE_ADDRFROMCOORD_OUTPUT address{};
    address.size = sizeof(address);
    constexpr uint64_t expected_address = 0x3ffffdb60ull;
    if (!expect(Addr2ComputeSurfaceAddrFromCoord(handle, &coordinate, &address) == ADDR_OK &&
                    address.addr == expected_address,
                "large surface address differs from the verified GFX10 non-XOR pattern")) {
        return false;
    }

    std::array<unsigned char, 16> marker{};
    marker.fill(0x5a);
    SparseAllocation allocation(layout.surfSize);
    auto* far_bytes = allocation.commit(expected_address, marker.size());
    auto* wrapped = allocation.commit(static_cast<uint32_t>(expected_address), marker.size());
    if (!expect(far_bytes != nullptr && wrapped != nullptr, "sparse virtual allocation failed")) {
        return false;
    }
    std::memset(far_bytes, 0xc3, marker.size());
    std::memset(wrapped, 0xa7, marker.size());
    std::array<unsigned char, 16> wrapped_sentinel{};
    wrapped_sentinel.fill(0xa7);

    ADDR2_COPY_MEMSURFACE_INPUT copy{};
    copy.size = sizeof(copy);
    copy.flags = input.flags;
    copy.resourceType = input.resourceType;
    copy.swizzleMode = input.swizzleMode;
    copy.format = input.format;
    copy.bpp = input.bpp;
    copy.unAlignedDims = {input.width, input.height, input.numSlices};
    copy.numMipLevels = input.numMipLevels;
    copy.numSamples = input.numSamples;
    copy.pMappedSurface = allocation.base;
    ADDR2_COPY_MEMSURFACE_REGION region{};
    region.size = sizeof(region);
    region.x = coordinate.x;
    region.y = coordinate.y;
    region.copyDims = {1, 1, 1};
    region.pMem = marker.data();
    region.memRowPitch = marker.size();
    region.memSlicePitch = marker.size();
    if (!expect(Addr2CopyMemToSurface(handle, &copy, &region, 1) == ADDR_OK &&
                    std::memcmp(far_bytes, marker.data(), marker.size()) == 0 &&
                    std::memcmp(wrapped, wrapped_sentinel.data(), wrapped_sentinel.size()) == 0,
                "large-surface upload used a truncated block offset")) {
        return false;
    }

    std::array<unsigned char, 16> restored{};
    region.pMem = restored.data();
    return expect(Addr2CopySurfaceToMem(handle, &copy, &region, 1) == ADDR_OK &&
                      restored == marker &&
                      std::memcmp(wrapped, wrapped_sentinel.data(), wrapped_sentinel.size()) == 0,
                  "large-surface readback used a truncated block offset");
}
}

int main() {
    Library library;
    if (!expect(library.handle != nullptr, "GFX10 address context unavailable")) {
        return 1;
    }
    const bool standard = check_micro_tiled_mips(library.handle, ADDR_SW_256B_S);
    const bool display = check_micro_tiled_mips(library.handle, ADDR_SW_256B_D);
    const bool sparse_copy = check_sparse_large_copy(library.handle);
    const bool passed = standard && display && sparse_copy;
    if (passed) {
        std::puts("XG native large-layout and sparse-copy regressions passed");
    }
    return passed ? 0 : 1;
}
