#ifndef SXNG_XMA_CODEC_H
#define SXNG_XMA_CODEC_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#ifdef SXNG_XMA_CODEC_BUILD
#define SXNG_XMA_EXPORT __declspec(dllexport)
#else
#define SXNG_XMA_EXPORT __declspec(dllimport)
#endif

#define SXNG_XMA_ABI_VERSION 1u
#define SXNG_XMA_PACKET_SIZE 2048u

enum sxng_xma_status {
    SXNG_XMA_OK = 0,
    SXNG_XMA_UNAVAILABLE = 1,
    SXNG_XMA_INVALID_DATA = 2,
    SXNG_XMA_OUTPUT_LIMIT = 3,
    SXNG_XMA_FAILURE = 4
};

SXNG_XMA_EXPORT uint32_t sxng_xma_abi_version(void);
SXNG_XMA_EXPORT int32_t sxng_xma_create(uint32_t sample_rate, uint32_t channels, void **handle);
SXNG_XMA_EXPORT int32_t sxng_xma_decode_packet(void *handle, const uint8_t *packet,
                                              uint32_t packet_size, int16_t *output,
                                              uint32_t capacity, uint32_t *written);
SXNG_XMA_EXPORT int32_t sxng_xma_receive(void *handle, int16_t *output, uint32_t capacity,
                                        uint32_t *written);
SXNG_XMA_EXPORT int32_t sxng_xma_flush(void *handle, int16_t *output, uint32_t capacity,
                                      uint32_t *written);
SXNG_XMA_EXPORT int32_t sxng_xma_reset(void *handle);
SXNG_XMA_EXPORT void sxng_xma_destroy(void *handle);

#ifdef __cplusplus
}
#endif

#endif
