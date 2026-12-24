#include "address.h"

#include "addrinterface.h"

#include <cstdlib>

namespace {
constexpr int32_t success = 0;
constexpr int32_t invalid = 1;
constexpr int32_t unsupported = 2;
constexpr int32_t backend_failure = 3;
constexpr uint32_t max_extent = 16384;
constexpr uint32_t max_mips = 15;

void* ADDR_API allocate(const ADDR_ALLOCSYSMEM_INPUT* input) {
    return std::malloc(input->sizeInBytes);
}

ADDR_E_RETURNCODE ADDR_API deallocate(const ADDR_FREESYSMEM_INPUT* input) {
    std::free(input->pVirtAddr);
    return ADDR_OK;
}

class AddressContext {
public:
    AddressContext() noexcept {
        ADDR_CREATE_INPUT input{};
        input.size = sizeof(input);
        input.chipEngine = 0x0d;
        input.chipFamily = 0x8f;
        input.chipRevision = 0x28;
        input.callbacks.allocSysMem = allocate;
        input.callbacks.freeSysMem = deallocate;
        input.createFlags.fillSizeFields = 1;
        input.minPitchAlignPixels = 1;

        ADDR_CREATE_OUTPUT output{};
        output.size = sizeof(output);
        if (AddrCreate(&input, &output) == ADDR_OK) {
            handle_ = output.hLib;
        }
    }

    ~AddressContext() {
        if (handle_ != nullptr) {
            AddrDestroy(handle_);
        }
    }

    AddressContext(const AddressContext&) = delete;
    AddressContext& operator=(const AddressContext&) = delete;

    ADDR_HANDLE get() const noexcept { return handle_; }

private:
    ADDR_HANDLE handle_ = nullptr;
};

ADDR_HANDLE library() noexcept {
    thread_local AddressContext context;
    return context.get();
}

uint32_t ceil_div(uint32_t value, uint32_t divisor) noexcept {
    return (value + divisor - 1) / divisor;
}

uint32_t active_extent(uint32_t value, uint32_t mip, uint32_t block_side) noexcept {
    const uint32_t level = value >> mip;
    return ceil_div(level == 0 ? 1 : level, block_side);
}

AddrFormat element_format(uint32_t bytes) noexcept {
    switch (bytes) {
        case 1: return ADDR_FMT_8;
        case 2: return ADDR_FMT_16;
        case 4: return ADDR_FMT_32;
        case 8: return ADDR_FMT_32_32;
        case 16: return ADDR_FMT_32_32_32_32;
        default: return ADDR_FMT_INVALID;
    }
}

bool volume(const NativeSurfaceDesc& desc) noexcept {
    return desc.dimension == 4;
}

int32_t validate(const NativeSurfaceDesc* desc) noexcept {
    if (desc == nullptr || desc->dimension < 2 || desc->dimension > 4 ||
        desc->width == 0 || desc->width > max_extent ||
        desc->height == 0 || desc->height > max_extent ||
        desc->depth_or_array == 0 || desc->depth_or_array > max_extent ||
        desc->mip_count == 0 || desc->mip_count > max_mips ||
        element_format(desc->element_bytes) == ADDR_FMT_INVALID ||
        (desc->block_side != 1 && desc->block_side != 4) ||
        (desc->block_side == 4 && desc->element_bytes != 8 && desc->element_bytes != 16) ||
        (desc->dimension == 2 && desc->height != 1)) {
        return invalid;
    }
    if (desc->samples != 1 &&
        ((desc->samples != 2 && desc->samples != 4 && desc->samples != 8) ||
         desc->dimension != 3 || desc->mip_count != 1 ||
         (desc->swizzle != 24 && desc->swizzle != 27))) {
        return unsupported;
    }
    switch (desc->swizzle) {
        case 5: case 9:
            return success;
        case 1: case 2: case 6: case 10:
            return volume(*desc) ? unsupported : success;
        case 24:
            return desc->block_side == 1 && desc->element_bytes <= 8 ? success : unsupported;
        case 27:
            return desc->block_side == 1 ? success : unsupported;
        default:
            return unsupported;
    }
}

int32_t status(ADDR_E_RETURNCODE result) noexcept {
    switch (result) {
        case ADDR_OK: return success;
        case ADDR_INVALIDPARAMS: return invalid;
        case ADDR_NOTSUPPORTED: case ADDR_NOTIMPLEMENTED: return unsupported;
        default: return backend_failure;
    }
}

bool addressable(const NativeSurfaceDesc& desc) noexcept {
    return desc.swizzle < 16;
}

uint32_t mip_padded_depth(const NativeSurfaceDesc& desc, const NativeSurface& layout,
                          uint32_t mip) noexcept {
    if (!volume(desc)) {
        return 1;
    }
    if (desc.mip_count == 1) {
        return ceil_div(desc.depth_or_array, layout.block_depth) * layout.block_depth;
    }
    if (layout.block_depth == 1) {
        return 1;
    }
    const uint32_t padded = ceil_div(desc.depth_or_array, 1u << mip);
    const uint32_t align = mip < layout.first_tail ? layout.block_depth :
        (desc.element_bytes <= 2 ? 8 : 4);
    return ceil_div(padded, align) * align;
}

ADDR2_SURFACE_FLAGS flags(const NativeSurfaceDesc& desc) noexcept {
    ADDR2_SURFACE_FLAGS result{};
    result.texture = 1;
    result.depth = desc.swizzle == 24;
    result.color = desc.swizzle == 27;
    result.noMetadata = 1;
    return result;
}

ADDR2_COMPUTE_SURFACE_INFO_INPUT surface_input(const NativeSurfaceDesc& desc) noexcept {
    ADDR2_COMPUTE_SURFACE_INFO_INPUT input{};
    input.size = sizeof(input);
    input.flags = flags(desc);
    input.swizzleMode = static_cast<AddrSwizzleMode>(desc.swizzle);
    input.resourceType = volume(desc) ? ADDR_RSRC_TEX_3D : ADDR_RSRC_TEX_2D;
    input.format = element_format(desc.element_bytes);
    input.bpp = desc.element_bytes * 8;
    input.width = ceil_div(desc.width, desc.block_side);
    input.height = ceil_div(desc.height, desc.block_side);
    input.numSlices = desc.depth_or_array;
    input.numMipLevels = desc.mip_count;
    input.numSamples = desc.samples;
    input.numFrags = desc.samples;
    return input;
}
}

extern "C" int32_t sxng_addr_query(const NativeSurfaceDesc* desc, NativeSurface* out) noexcept {
    if (out == nullptr) {
        return invalid;
    }
    *out = {};
    const int32_t valid = validate(desc);
    if (valid != success) {
        return valid;
    }
    ADDR_HANDLE handle = library();
    if (handle == nullptr) {
        return backend_failure;
    }

    const auto input = surface_input(*desc);
    ADDR2_MIP_INFO mips[max_mips]{};
    ADDR2_COMPUTE_SURFACE_INFO_OUTPUT result{};
    result.size = sizeof(result);
    result.pMipInfo = mips;
    const int32_t computed = status(Addr2ComputeSurfaceInfo(handle, &input, &result));
    if (computed != success) {
        return computed;
    }
    if (result.blockSlices == 0 || result.blockWidth == 0 || result.blockHeight == 0 ||
        result.surfSize == 0 || result.firstMipIdInTail > desc->mip_count) {
        return backend_failure;
    }
    const uint64_t slabs = ceil_div(desc->depth_or_array, result.blockSlices);
    if (result.surfSize % slabs != 0) {
        return backend_failure;
    }
    out->size = result.surfSize;
    out->slice_size = result.surfSize / slabs;
    out->alignment = result.baseAlign;
    out->block_width = result.blockWidth;
    out->block_height = result.blockHeight;
    out->block_depth = result.blockSlices;
    out->first_tail = result.firstMipIdInTail;
    for (uint32_t i = 0; i < desc->mip_count; ++i) {
        const auto& m = mips[i];
        out->mips[i] = {m.macroBlockOffset, m.mipTailOffset, m.pitch, m.height,
                        mip_padded_depth(*desc, *out, i),
                        m.mipTailCoordX, m.mipTailCoordY, m.mipTailCoordZ};
    }
    return success;
}

extern "C" int32_t sxng_addr_offset(const NativeSurfaceDesc* desc, uint32_t mip,
                                    uint32_t x, uint32_t y, uint32_t z,
                                    uint64_t* out) noexcept {
    if (out == nullptr) {
        return invalid;
    }
    *out = 0;
    const int32_t valid = validate(desc);
    if (valid != success) {
        return valid;
    }
    if (!addressable(*desc)) {
        return unsupported;
    }
    if (mip >= desc->mip_count || x >= active_extent(desc->width, mip, desc->block_side) ||
        y >= active_extent(desc->height, mip, desc->block_side) ||
        z >= (volume(*desc) ? active_extent(desc->depth_or_array, mip, 1) : desc->depth_or_array)) {
        return invalid;
    }
    ADDR_HANDLE handle = library();
    if (handle == nullptr) {
        return backend_failure;
    }

    const auto surface = surface_input(*desc);
    ADDR2_COMPUTE_SURFACE_ADDRFROMCOORD_INPUT input{};
    input.size = sizeof(input);
    input.x = x;
    input.y = y;
    input.slice = z;
    input.mipId = mip;
    input.swizzleMode = surface.swizzleMode;
    input.flags = surface.flags;
    input.resourceType = surface.resourceType;
    input.bpp = surface.bpp;
    input.unalignedWidth = surface.width;
    input.unalignedHeight = surface.height;
    input.numSlices = surface.numSlices;
    input.numMipLevels = surface.numMipLevels;
    input.numSamples = 1;
    input.numFrags = 1;

    ADDR2_COMPUTE_SURFACE_ADDRFROMCOORD_OUTPUT result{};
    result.size = sizeof(result);
    const int32_t computed = status(Addr2ComputeSurfaceAddrFromCoord(handle, &input, &result));
    if (computed == success) {
        *out = result.addr;
    }
    return computed;
}

extern "C" int32_t sxng_addr_copy(const NativeSurfaceDesc* desc, uint32_t mip,
                                  uint32_t first_slice, uint8_t* tiled,
                                  uint8_t* linear, uint32_t row_pitch,
                                  uint32_t depth_pitch, uint32_t detile) noexcept {
    const int32_t valid = validate(desc);
    if (valid != success) {
        return valid;
    }
    if (!addressable(*desc)) {
        return unsupported;
    }
    if (mip >= desc->mip_count || tiled == nullptr || linear == nullptr || detile > 1 ||
        first_slice >= desc->depth_or_array || (volume(*desc) && first_slice != 0)) {
        return invalid;
    }
    const uint32_t width = active_extent(desc->width, mip, desc->block_side);
    const uint32_t height = active_extent(desc->height, mip, desc->block_side);
    const uint32_t depth = volume(*desc) ? active_extent(desc->depth_or_array, mip, 1) : 1;
    const uint32_t row_bytes = width * desc->element_bytes;
    const uint64_t slice_bytes = uint64_t(height - 1) * row_pitch + row_bytes;
    if (row_pitch < row_bytes || (depth > 1 && depth_pitch < slice_bytes)) {
        return invalid;
    }
    ADDR_HANDLE handle = library();
    if (handle == nullptr) {
        return backend_failure;
    }
    NativeSurface layout{};
    const int32_t geometry = sxng_addr_query(desc, &layout);
    if (geometry != success) {
        return geometry;
    }
    const auto surface = surface_input(*desc);
    ADDR2_COPY_MEMSURFACE_INPUT input{};
    input.size = sizeof(input);
    input.flags = surface.flags;
    input.resourceType = surface.resourceType;
    input.swizzleMode = surface.swizzleMode;
    input.format = surface.format;
    input.bpp = surface.bpp;
    input.unAlignedDims = {surface.width, surface.height, surface.numSlices};
    input.numMipLevels = surface.numMipLevels;
    input.numSamples = 1;
    input.pMappedSurface = tiled;

    ADDR2_COPY_MEMSURFACE_REGION region{};
    region.size = sizeof(region);
    region.slice = first_slice;
    region.mipId = mip;
    region.copyDims = {width, height, depth};
    region.pMem = linear;
    region.memRowPitch = row_pitch;
    region.memSlicePitch = depth_pitch;
    return status(detile != 0 ? Addr2CopySurfaceToMem(handle, &input, &region, 1)
                             : Addr2CopyMemToSurface(handle, &input, &region, 1));
}
