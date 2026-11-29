#ifndef REMEDY_AVCODEC_H
#define REMEDY_AVCODEC_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* The ABI does not expose libavcodec types or library-owned buffers. */
typedef struct ru_av_decoder ru_av_decoder;

enum ru_av_status {
    RU_AV_OK = 0,
    RU_AV_AGAIN = 1,
    RU_AV_END = 2,
    RU_AV_INVALID = -1,
    RU_AV_UNSUPPORTED = -2,
    RU_AV_MEMORY = -3,
    RU_AV_DECODE = -4
};

enum ru_av_codec { RU_AV_H264 = 1, RU_AV_AAC = 2, RU_AV_MP3 = 3 };

enum ru_av_picture_format { RU_AV_I420 = 1, RU_AV_NV12 = 2 };

typedef struct ru_av_video_info {
    uint32_t width;
    uint32_t height;
    uint32_t format;
    uint32_t full_range;
    uint32_t matrix; /* 601 or 709 */
} ru_av_video_info;

typedef struct ru_av_audio_info {
    uint32_t sample_rate;
    uint32_t channels;
    uint32_t frames;
} ru_av_audio_info;

/* Optional extra data, such as AAC AudioSpecificConfig, is copied. */
int ru_av_open(uint32_t codec, const uint8_t *extra, uint32_t length, ru_av_decoder **out);
void ru_av_close(ru_av_decoder *decoder);

/* Send one complete access unit. All timestamps are in microseconds. INT64_MIN means
 * unknown. RU_AV_AGAIN tells the caller to receive and then retry the same packet. */
int ru_av_submit(ru_av_decoder *decoder, const uint8_t *data, uint32_t length, int64_t pts, int64_t dts);
/* Signal end of input. Retry after receiving if this returns RU_AV_AGAIN. */
int ru_av_drain(ru_av_decoder *decoder);
/* Discard queued samples after seek or discontinuity. */
void ru_av_flush(ru_av_decoder *decoder);

/* Read one frame. Metadata and copy calls refer to this frame until the next receive,
 * flush or close. Nothing is exposed after an unsuccessful receive. */
int ru_av_receive(ru_av_decoder *decoder);
int64_t ru_av_timestamp(const ru_av_decoder *decoder);
int ru_av_get_video(const ru_av_decoder *decoder, ru_av_video_info *out);
int ru_av_get_audio(const ru_av_decoder *decoder, ru_av_audio_info *out);

/* The copy destinations are caller-owned. Video rows are packed without padding.
 * For NV12 the second plane holds interleaved chroma. Audio is interleaved float32.
 * The capacity argument is bytes for video and individual samples for audio. */
int ru_av_copy_plane(const ru_av_decoder *decoder, uint32_t plane, uint8_t *dst, uint32_t capacity);
int ru_av_copy_audio(const ru_av_decoder *decoder, float *dst, uint32_t capacity);

#ifdef __cplusplus
}
#endif

#endif
