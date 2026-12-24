#include "sxng_xma_codec.h"

#include <errno.h>
#include <math.h>
#include <stdbool.h>
#include <stdlib.h>
#include <string.h>

#include <libavcodec/avcodec.h>
#include <libavutil/avutil.h>
#include <libavutil/channel_layout.h>
#include <libavutil/error.h>
#include <libavutil/frame.h>
#include <libavutil/mem.h>

#if LIBAVCODEC_VERSION_MAJOR != 62 || LIBAVUTIL_VERSION_MAJOR != 60
#error Unsupported FFmpeg ABI
#endif

#define XMA_CONFIG_SIZE 34u
#define XMA_MAX_OUTPUT_FRAMES 65536u

typedef struct xma_decoder {
    AVCodecContext *context;
    AVPacket *packet;
    AVFrame *frame;
    uint32_t sample_rate;
    uint32_t channels;
    uint32_t frame_offset;
    bool frame_available;
    bool submitted;
    bool draining;
    bool eof;
    bool failed;
} xma_decoder;

static bool supported_rate(uint32_t rate)
{
    return rate == 24000 || rate == 32000 || rate == 44100 || rate == 48000;
}

static bool supported_libraries(void)
{
    return (avcodec_version() >> 16) == LIBAVCODEC_VERSION_MAJOR &&
           (avutil_version() >> 16) == LIBAVUTIL_VERSION_MAJOR &&
           strncmp(avcodec_license(), "LGPL", 4) == 0 &&
           strncmp(avutil_license(), "LGPL", 4) == 0;
}

static int32_t decoder_error(int error)
{
    if (error == AVERROR_INVALIDDATA || error == AVERROR(EINVAL))
        return SXNG_XMA_INVALID_DATA;
    return SXNG_XMA_FAILURE;
}

static AVCodecContext *open_decoder(uint32_t sample_rate, uint32_t channels)
{
    const AVCodec *codec = avcodec_find_decoder(AV_CODEC_ID_XMA2);
    if (!codec)
        return NULL;
    AVCodecContext *context = avcodec_alloc_context3(codec);
    if (!context)
        return NULL;

    context->sample_rate = (int)sample_rate;
    context->pkt_timebase = (AVRational){1, (int)sample_rate};
    av_channel_layout_default(&context->ch_layout, (int)channels);
    context->block_align = SXNG_XMA_PACKET_SIZE;
    context->bits_per_coded_sample = 16;
    context->thread_count = 1;
    context->err_recognition = AV_EF_CAREFUL | AV_EF_EXPLODE;

    context->extradata = av_mallocz(XMA_CONFIG_SIZE + AV_INPUT_BUFFER_PADDING_SIZE);
    if (!context->extradata) {
        avcodec_free_context(&context);
        return NULL;
    }
    context->extradata_size = XMA_CONFIG_SIZE;
    context->extradata[0] = 1;
    context->extradata[2] = channels == 1 ? 4 : 3;
    context->extradata[11] = 8;

    if (avcodec_open2(context, codec, NULL) < 0) {
        avcodec_free_context(&context);
        return NULL;
    }
    return context;
}

static void release_decoder(xma_decoder *decoder)
{
    if (!decoder)
        return;
    av_frame_free(&decoder->frame);
    av_packet_free(&decoder->packet);
    avcodec_free_context(&decoder->context);
    free(decoder);
}

uint32_t sxng_xma_abi_version(void)
{
    return supported_libraries() && avcodec_find_decoder(AV_CODEC_ID_XMA2) ? SXNG_XMA_ABI_VERSION : 0;
}

int32_t sxng_xma_create(uint32_t sample_rate, uint32_t channels, void **handle)
{
    if (!handle)
        return SXNG_XMA_INVALID_DATA;
    *handle = NULL;
    if (!supported_rate(sample_rate) || channels < 1 || channels > 2)
        return SXNG_XMA_INVALID_DATA;
    if (!supported_libraries() || !avcodec_find_decoder(AV_CODEC_ID_XMA2))
        return SXNG_XMA_UNAVAILABLE;

    xma_decoder *decoder = calloc(1, sizeof(*decoder));
    if (!decoder)
        return SXNG_XMA_FAILURE;
    decoder->sample_rate = sample_rate;
    decoder->channels = channels;
    decoder->context = open_decoder(sample_rate, channels);
    decoder->frame = av_frame_alloc();
    decoder->packet = av_packet_alloc();
    if (!decoder->context || !decoder->frame || !decoder->packet) {
        release_decoder(decoder);
        return SXNG_XMA_FAILURE;
    }
    *handle = decoder;
    return SXNG_XMA_OK;
}

static int32_t validate_output(xma_decoder *decoder, int16_t *output, uint32_t capacity,
                               uint32_t *written)
{
    if (!written)
        return SXNG_XMA_INVALID_DATA;
    *written = 0;
    if (!decoder || !output)
        return SXNG_XMA_INVALID_DATA;
    if (decoder->failed)
        return SXNG_XMA_FAILURE;
    if (capacity < decoder->channels)
        return SXNG_XMA_OUTPUT_LIMIT;
    return SXNG_XMA_OK;
}

static int32_t next_frame(xma_decoder *decoder)
{
    if (decoder->frame_available || decoder->eof)
        return SXNG_XMA_OK;
    int status = avcodec_receive_frame(decoder->context, decoder->frame);
    if (status == AVERROR(EAGAIN))
        return SXNG_XMA_OK;
    if (status == AVERROR_EOF) {
        decoder->eof = true;
        return SXNG_XMA_OK;
    }
    if (status < 0) {
        decoder->failed = true;
        return decoder_error(status);
    }
    const AVFrame *frame = decoder->frame;
    if (frame->format != AV_SAMPLE_FMT_FLTP ||
        frame->ch_layout.nb_channels != (int)decoder->channels ||
        frame->nb_samples <= 0 || (uint32_t)frame->nb_samples > XMA_MAX_OUTPUT_FRAMES ||
        !frame->extended_data) {
        av_frame_unref(decoder->frame);
        decoder->failed = true;
        return SXNG_XMA_INVALID_DATA;
    }
    for (uint32_t channel = 0; channel < decoder->channels; ++channel) {
        if (!frame->extended_data[channel]) {
            av_frame_unref(decoder->frame);
            decoder->failed = true;
            return SXNG_XMA_INVALID_DATA;
        }
    }
    decoder->frame_offset = 0;
    decoder->frame_available = true;
    return SXNG_XMA_OK;
}

static int16_t sample_to_i16(float sample)
{
    if (sample >= 1.0f)
        return INT16_MAX;
    if (sample <= -1.0f)
        return INT16_MIN;
    float scaled = sample * 32768.0f;
    int value = (int)(scaled >= 0.0f ? scaled + 0.5f : scaled - 0.5f);
    return (int16_t)(value > INT16_MAX ? INT16_MAX : value);
}

static int32_t pull(xma_decoder *decoder, int16_t *output, uint32_t capacity,
                    uint32_t *written)
{
    const uint32_t channels = decoder->channels;
    uint32_t produced = 0;
    while (capacity - produced >= channels) {
        int32_t status = next_frame(decoder);
        if (status != SXNG_XMA_OK)
            return status;
        if (!decoder->frame_available)
            break;

        uint32_t frames = (uint32_t)decoder->frame->nb_samples - decoder->frame_offset;
        uint32_t room = (capacity - produced) / channels;
        if (frames > room)
            frames = room;
        for (uint32_t frame = 0; frame < frames; ++frame) {
            for (uint32_t channel = 0; channel < channels; ++channel) {
                float sample;
                const uint8_t *plane = decoder->frame->extended_data[channel];
                memcpy(&sample, plane + (decoder->frame_offset + frame) * sizeof(sample), sizeof(sample));
                if (!isfinite(sample)) {
                    decoder->failed = true;
                    return SXNG_XMA_INVALID_DATA;
                }
                output[produced++] = sample_to_i16(sample);
            }
        }
        decoder->frame_offset += frames;
        if (decoder->frame_offset == (uint32_t)decoder->frame->nb_samples) {
            av_frame_unref(decoder->frame);
            decoder->frame_available = false;
            decoder->frame_offset = 0;
        }
    }
    *written = produced;
    return SXNG_XMA_OK;
}

static bool packet_header_valid(const uint8_t *packet)
{
    const uint32_t packet_bits = SXNG_XMA_PACKET_SIZE * 8;
    uint32_t frame_starts = packet[0] >> 2;
    uint32_t continuation_bits = ((uint32_t)(packet[0] & 3) << 13) |
                                 ((uint32_t)packet[1] << 5) | (packet[2] >> 3);
    if (frame_starts == 0)
        return continuation_bits != 0;
    uint32_t first_frame = 32 + continuation_bits;
    if (first_frame >= packet_bits)
        return false;
    if (packet_bits - first_frame < 15)
        return true;

    uint32_t length = 0;
    for (uint32_t bit = first_frame; bit < first_frame + 15; ++bit)
        length = (length << 1) | ((packet[bit / 8] >> (7 - bit % 8)) & 1);
    return length > 15 && length != 0x7fff;
}

int32_t sxng_xma_decode_packet(void *handle, const uint8_t *packet, uint32_t packet_size,
                               int16_t *output, uint32_t capacity, uint32_t *written)
{
    xma_decoder *decoder = handle;
    int32_t status = validate_output(decoder, output, capacity, written);
    if (status != SXNG_XMA_OK)
        return status;
    if (!packet || packet_size != SXNG_XMA_PACKET_SIZE || decoder->draining || decoder->eof)
        return SXNG_XMA_INVALID_DATA;

    if (!packet_header_valid(packet))
        return SXNG_XMA_INVALID_DATA;

    status = next_frame(decoder);
    if (status != SXNG_XMA_OK)
        return status;
    if (decoder->frame_available)
        return SXNG_XMA_OUTPUT_LIMIT;
    if (decoder->eof)
        return SXNG_XMA_INVALID_DATA;

    int result = av_new_packet(decoder->packet, SXNG_XMA_PACKET_SIZE);
    if (result < 0)
        return SXNG_XMA_FAILURE;
    memcpy(decoder->packet->data, packet, SXNG_XMA_PACKET_SIZE);
    result = avcodec_send_packet(decoder->context, decoder->packet);
    av_packet_unref(decoder->packet);
    if (result == AVERROR(EAGAIN))
        return SXNG_XMA_OUTPUT_LIMIT;
    if (result < 0) {
        decoder->failed = true;
        return decoder_error(result);
    }

    decoder->submitted = true;
    return pull(decoder, output, capacity, written);
}

int32_t sxng_xma_receive(void *handle, int16_t *output, uint32_t capacity, uint32_t *written)
{
    xma_decoder *decoder = handle;
    int32_t status = validate_output(decoder, output, capacity, written);
    return status == SXNG_XMA_OK ? pull(decoder, output, capacity, written) : status;
}

int32_t sxng_xma_flush(void *handle, int16_t *output, uint32_t capacity, uint32_t *written)
{
    xma_decoder *decoder = handle;
    int32_t status = validate_output(decoder, output, capacity, written);
    if (status != SXNG_XMA_OK)
        return status;
    if (!decoder->submitted) {
        decoder->draining = true;
        decoder->eof = true;
        return SXNG_XMA_OK;
    }
    if (!decoder->draining) {
        status = pull(decoder, output, capacity, written);
        if (status != SXNG_XMA_OK || *written != 0)
            return status;
        const int result = avcodec_send_packet(decoder->context, NULL);
        if (result == AVERROR_EOF) {
            decoder->eof = true;
        } else if (result < 0) {
            decoder->failed = true;
            return decoder_error(result);
        }
        decoder->draining = true;
    }
    status = pull(decoder, output, capacity, written);
    if (status == SXNG_XMA_OK && *written == 0 && !decoder->eof) {
        decoder->failed = true;
        return SXNG_XMA_FAILURE;
    }
    return status;
}

int32_t sxng_xma_reset(void *handle)
{
    xma_decoder *decoder = handle;
    if (!decoder)
        return SXNG_XMA_INVALID_DATA;
    AVCodecContext *context = open_decoder(decoder->sample_rate, decoder->channels);
    if (!context)
        return SXNG_XMA_FAILURE;
    avcodec_free_context(&decoder->context);
    decoder->context = context;
    av_packet_unref(decoder->packet);
    av_frame_unref(decoder->frame);
    decoder->frame_offset = 0;
    decoder->frame_available = false;
    decoder->submitted = false;
    decoder->draining = false;
    decoder->eof = false;
    decoder->failed = false;
    return SXNG_XMA_OK;
}

void sxng_xma_destroy(void *handle)
{
    release_decoder(handle);
}
