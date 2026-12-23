#pragma once

#include <cstdint>

struct NativeSurfaceDesc {
    uint32_t dimension;
    uint32_t width;
    uint32_t height;
    uint32_t depth_or_array;
    uint32_t mip_count;
    uint32_t element_bytes;
    uint32_t block_side;
    uint32_t samples;
    uint32_t swizzle;
};

struct NativeMip {
    uint64_t macro_offset;
    uint32_t tail_offset;
    uint32_t pitch;
    uint32_t rows;
    uint32_t padded_depth;
    uint32_t tail_x;
    uint32_t tail_y;
    uint32_t tail_z;
};

struct NativeSurface {
    uint64_t size;
    uint64_t slice_size;
    uint32_t alignment;
    uint32_t block_width;
    uint32_t block_height;
    uint32_t block_depth;
    uint32_t first_tail;
    NativeMip mips[15];
};

static_assert(sizeof(NativeSurfaceDesc) == 36);
static_assert(sizeof(NativeMip) == 40);
static_assert(sizeof(NativeSurface) == 640);

extern "C" {
int32_t sxng_addr_query(const NativeSurfaceDesc* desc, NativeSurface* out) noexcept;
int32_t sxng_addr_offset(const NativeSurfaceDesc* desc, uint32_t mip, uint32_t x,
                        uint32_t y, uint32_t z, uint64_t* out) noexcept;
int32_t sxng_addr_copy(const NativeSurfaceDesc* desc, uint32_t mip, uint32_t first_slice,
                      uint8_t* tiled, uint8_t* linear, uint32_t row_pitch,
                      uint32_t depth_pitch, uint32_t detile) noexcept;
}
