#include "remedy_avcodec.h"

#include <errno.h>
#include <stddef.h>
#include <string.h>

#include <libavcodec/avcodec.h>
#include <libavutil/error.h>
#include <libavutil/mem.h>
#include <libavutil/pixfmt.h>
#include <libavutil/samplefmt.h>

#define MAX_WIDTH 4096
#define MAX_HEIGHT 4096
#define MAX_EXTRA_BYTES (1024u * 1024u)
#define MAX_PACKET_BYTES (16u * 1024u * 1024u)
#define MAX_AUDIO_CHANNELS 32
#define MAX_AUDIO_FRAMES 65536

struct ru_av_decoder {
    AVCodecContext *codec;
    AVPacket *packet;
    AVFrame *frame;
    int ready;
};

static int status(int result) {
    if (result >= 0)
        return RU_AV_OK;
    if (result == AVERROR(EAGAIN))
        return RU_AV_AGAIN;
    if (result == AVERROR_EOF)
        return RU_AV_END;
    if (result == AVERROR(ENOMEM))
        return RU_AV_MEMORY;
    return RU_AV_DECODE;
}

void ru_av_close(ru_av_decoder *decoder) {
    if (!decoder)
        return;
    avcodec_free_context(&decoder->codec);
    av_packet_free(&decoder->packet);
    av_frame_free(&decoder->frame);
    av_free(decoder);
}

int ru_av_open(uint32_t codec, const uint8_t *extra, uint32_t length, ru_av_decoder **out) {
    if (!out)
        return RU_AV_INVALID;
    *out = NULL;
    if (length > MAX_EXTRA_BYTES || (length && !extra))
        return RU_AV_INVALID;

    const char *name;
    switch (codec) {
    case RU_AV_H264:
        name = "h264";
        break;
    case RU_AV_AAC:
        name = "aac";
        break;
    case RU_AV_MP3:
        name = "mp3float";
        break;
    default:
        return RU_AV_UNSUPPORTED;
    }
    const AVCodec *definition = avcodec_find_decoder_by_name(name);
    if (!definition)
        return RU_AV_UNSUPPORTED;
    ru_av_decoder *decoder = av_mallocz(sizeof(*decoder));
    if (!decoder)
        return RU_AV_MEMORY;
    decoder->codec = avcodec_alloc_context3(definition);
    decoder->packet = av_packet_alloc();
    decoder->frame = av_frame_alloc();
    if (!decoder->codec || !decoder->packet || !decoder->frame) {
        ru_av_close(decoder);
        return RU_AV_MEMORY;
    }

    AVCodecContext *ctx = decoder->codec;
    ctx->pkt_timebase = (AVRational){1, 1000000};
    ctx->max_pixels = (int64_t)MAX_WIDTH * MAX_HEIGHT;
    ctx->thread_count = 1;
    if (length) {
        ctx->extradata = av_mallocz((size_t)length + AV_INPUT_BUFFER_PADDING_SIZE);
        if (!ctx->extradata) {
            ru_av_close(decoder);
            return RU_AV_MEMORY;
        }
        memcpy(ctx->extradata, extra, length);
        ctx->extradata_size = (int)length;
    }
    int opened = avcodec_open2(ctx, definition, NULL);
    if (opened < 0) {
        ru_av_close(decoder);
        return status(opened);
    }
    *out = decoder;
    return RU_AV_OK;
}

int ru_av_submit(ru_av_decoder *decoder, const uint8_t *data, uint32_t length, int64_t pts,
                 int64_t dts) {
    if (!decoder || !data || !length || length > MAX_PACKET_BYTES)
        return RU_AV_INVALID;
    AVPacket *packet = decoder->packet;
    int result = av_new_packet(packet, (int)length);
    if (result < 0)
        return status(result);

    /* av_new_packet reserves and zeroes the padding the bitstream readers need. */
    memcpy(packet->data, data, length);
    packet->pts = pts;
    packet->dts = dts;
    result = avcodec_send_packet(decoder->codec, packet);
    av_packet_unref(packet);
    return status(result);
}

int ru_av_drain(ru_av_decoder *decoder) {
    return decoder ? status(avcodec_send_packet(decoder->codec, NULL)) : RU_AV_INVALID;
}

void ru_av_flush(ru_av_decoder *decoder) {
    if (!decoder)
        return;
    avcodec_flush_buffers(decoder->codec);
    av_packet_unref(decoder->packet);
    av_frame_unref(decoder->frame);
    decoder->ready = 0;
}

int ru_av_receive(ru_av_decoder *decoder) {
    if (!decoder)
        return RU_AV_INVALID;
    int result = avcodec_receive_frame(decoder->codec, decoder->frame);
    decoder->ready = result >= 0;
    return status(result);
}

int64_t ru_av_timestamp(const ru_av_decoder *decoder) {
    if (!decoder || !decoder->ready)
        return INT64_MIN;
    const AVFrame *frame = decoder->frame;
    return frame->best_effort_timestamp == AV_NOPTS_VALUE ? frame->pts : frame->best_effort_timestamp;
}

int ru_av_get_video(const ru_av_decoder *decoder, ru_av_video_info *out) {
    if (!decoder || !decoder->ready || !out)
        return RU_AV_INVALID;
    const AVFrame *frame = decoder->frame;
    if (frame->width <= 0 || frame->height <= 0 || frame->width > MAX_WIDTH ||
        frame->height > MAX_HEIGHT) {
        return RU_AV_UNSUPPORTED;
    }

    uint32_t format;
    switch (frame->format) {
    case AV_PIX_FMT_YUV420P:
    case AV_PIX_FMT_YUVJ420P:
        format = RU_AV_I420;
        break;
    case AV_PIX_FMT_NV12:
        format = RU_AV_NV12;
        break;
    default:
        return RU_AV_UNSUPPORTED;
    }
    *out = (ru_av_video_info){
        .width = (uint32_t)frame->width,
        .height = (uint32_t)frame->height,
        .format = format,
        .full_range = frame->color_range == AVCOL_RANGE_JPEG || frame->format == AV_PIX_FMT_YUVJ420P,
        .matrix = (frame->colorspace == AVCOL_SPC_BT470BG || frame->colorspace == AVCOL_SPC_SMPTE170M)
                      ? 601
                      : 709,
    };
    return RU_AV_OK;
}

int ru_av_get_audio(const ru_av_decoder *decoder, ru_av_audio_info *out) {
    if (!decoder || !decoder->ready || !out)
        return RU_AV_INVALID;
    const AVFrame *frame = decoder->frame;
    if ((frame->format != AV_SAMPLE_FMT_FLT && frame->format != AV_SAMPLE_FMT_FLTP) ||
        frame->sample_rate <= 0 || frame->ch_layout.nb_channels <= 0 ||
        frame->ch_layout.nb_channels > MAX_AUDIO_CHANNELS || frame->nb_samples <= 0 ||
        frame->nb_samples > MAX_AUDIO_FRAMES) {
        return RU_AV_UNSUPPORTED;
    }
    *out = (ru_av_audio_info){
        .sample_rate = (uint32_t)frame->sample_rate,
        .channels = (uint32_t)frame->ch_layout.nb_channels,
        .frames = (uint32_t)frame->nb_samples,
    };
    return RU_AV_OK;
}

int ru_av_copy_plane(const ru_av_decoder *decoder, uint32_t plane, uint8_t *dst, uint32_t capacity) {
    ru_av_video_info info;
    int result = ru_av_get_video(decoder, &info);
    if (result != RU_AV_OK)
        return result;
    if (!dst || plane >= (info.format == RU_AV_I420 ? 3u : 2u))
        return RU_AV_INVALID;
    const AVFrame *frame = decoder->frame;
    uint32_t row_bytes = plane == 0 ? info.width : (info.width + 1) / 2;
    uint32_t rows = plane == 0 ? info.height : (info.height + 1) / 2;
    if (plane != 0 && info.format == RU_AV_NV12)
        row_bytes *= 2;
    int stride = frame->linesize[plane];
    if (!frame->data[plane] || capacity < row_bytes * rows ||
        (int64_t)stride < -(int64_t)PTRDIFF_MAX / rows ||
        (int64_t)stride > (int64_t)PTRDIFF_MAX / rows ||
        ((int64_t)stride >= 0 ? (int64_t)stride : -(int64_t)stride) < row_bytes) {
        return RU_AV_INVALID;
    }
    for (uint32_t row = 0; row < rows; ++row) {
        memcpy(dst + (size_t)row_bytes * row, frame->data[plane] + (ptrdiff_t)stride * (ptrdiff_t)row,
               row_bytes);
    }
    return RU_AV_OK;
}

int ru_av_copy_audio(const ru_av_decoder *decoder, float *dst, uint32_t capacity) {
    ru_av_audio_info info;
    int result = ru_av_get_audio(decoder, &info);
    if (result != RU_AV_OK)
        return result;
    const AVFrame *frame = decoder->frame;
    uint32_t samples = info.frames * info.channels;
    if (!dst || capacity < samples || !frame->extended_data || frame->linesize[0] <= 0) {
        return RU_AV_INVALID;
    }
    if (frame->format == AV_SAMPLE_FMT_FLT) {
        size_t size = (size_t)samples * sizeof(*dst);
        if (!frame->extended_data[0] || (size_t)frame->linesize[0] < size)
            return RU_AV_INVALID;
        memcpy(dst, frame->extended_data[0], size);
    } else {
        if ((size_t)frame->linesize[0] < (size_t)info.frames * sizeof(*dst))
            return RU_AV_INVALID;
        for (uint32_t channel = 0; channel < info.channels; ++channel) {
            if (!frame->extended_data[channel])
                return RU_AV_INVALID;
        }
        for (uint32_t channel = 0; channel < info.channels; ++channel) {
            const float *src = (const float *)frame->extended_data[channel];
            for (uint32_t sample = 0; sample < info.frames; ++sample) {
                dst[(size_t)sample * info.channels + channel] = src[sample];
            }
        }
    }
    return RU_AV_OK;
}
