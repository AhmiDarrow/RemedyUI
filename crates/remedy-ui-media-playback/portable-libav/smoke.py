"""Exercise the standalone shim with the repository's elementary streams."""

import argparse
import base64
import ctypes as c
import json
from pathlib import Path
import subprocess


class Video(c.Structure):
    _fields_ = [(name, c.c_uint32) for name in ("width", "height", "format", "full_range", "matrix")]


class Audio(c.Structure):
    _fields_ = [(name, c.c_uint32) for name in ("sample_rate", "channels", "frames")]


def load(path):
    dll = c.CDLL(str(path))
    handle = c.c_void_p
    u32 = c.c_uint32
    bytes_in = c.POINTER(c.c_uint8)
    functions = {
        "open": (c.c_int, (u32, bytes_in, u32, c.POINTER(handle))),
        "close": (None, (handle,)),
        "submit": (c.c_int, (handle, bytes_in, u32, c.c_int64, c.c_int64)),
        "drain": (c.c_int, (handle,)),
        "flush": (None, (handle,)),
        "receive": (c.c_int, (handle,)),
        "timestamp": (c.c_int64, (handle,)),
        "get_video": (c.c_int, (handle, c.POINTER(Video))),
        "get_audio": (c.c_int, (handle, c.POINTER(Audio))),
        "copy_plane": (c.c_int, (handle, u32, bytes_in, u32)),
        "copy_audio": (c.c_int, (handle, c.POINTER(c.c_float), u32)),
    }
    for name, (result, args) in functions.items():
        function = getattr(dll, "ru_av_" + name)
        function.argtypes = args
        function.restype = result
    return dll


def pack(data):
    return (c.c_uint8 * len(data)).from_buffer_copy(data)


def read_packets(path):
    packet_json = subprocess.check_output(
        ["ffprobe", "-v", "error", "-show_entries", "packet=pos,size", "-of", "json", str(path)]
    )
    data = path.read_bytes()
    return [data[int(p["pos"]): int(p["pos"]) + int(p["size"])] for p in json.loads(packet_json)["packets"]]


def strip_adts(packets):
    head = packets[0]
    object_type = (head[2] >> 6) + 1
    rate = (head[2] >> 2) & 15
    channels = ((head[2] & 1) << 2) | (head[3] >> 6)
    extra = ((object_type << 11) | (rate << 7) | (channels << 3)).to_bytes(2, "big")
    raw = [packet[(7 if packet[1] & 1 else 9):] for packet in packets]
    return extra, raw


def decode(dll, codec, packets, extra):
    decoder = c.c_void_p()
    assert dll.ru_av_open(codec, pack(extra), len(extra), c.byref(decoder)) == 0
    try:
        assert dll.ru_av_get_video(decoder, c.byref(Video())) == -1
        count = 0

        def receive():
            nonlocal count
            while True:
                status = dll.ru_av_receive(decoder)
                if status in (1, 2):
                    return status
                assert status == 0
                assert dll.ru_av_timestamp(decoder) >= 0
                if codec == 1:
                    info = Video()
                    assert dll.ru_av_get_video(decoder, c.byref(info)) == 0
                    assert (info.width, info.height, info.format) == (176, 100, 1)
                    for plane in range(3):
                        length = info.width * info.height if plane == 0 else 88 * 50
                        dst = (c.c_uint8 * length)()
                        assert dll.ru_av_copy_plane(decoder, plane, dst, length - 1) == -1
                        assert dll.ru_av_copy_plane(decoder, plane, dst, length) == 0
                else:
                    info = Audio()
                    assert dll.ru_av_get_audio(decoder, c.byref(info)) == 0
                    assert info.sample_rate > 0 and info.channels > 0 and info.frames > 0
                    samples = info.frames * info.channels
                    dst = (c.c_float * samples)()
                    assert dll.ru_av_copy_audio(decoder, dst, samples - 1) == -1
                    assert dll.ru_av_copy_audio(decoder, dst, samples) == 0
                count += 1

        for i, packet in enumerate(packets):
            timestamp = i * 40000
            data = pack(packet)
            result = dll.ru_av_submit(decoder, data, len(packet), timestamp, timestamp)
            if result == 1:
                receive()
                result = dll.ru_av_submit(decoder, data, len(packet), timestamp, timestamp)
            assert result == 0
            assert receive() == 1
        assert dll.ru_av_drain(decoder) == 0
        assert receive() == 2

        dll.ru_av_flush(decoder)
        assert dll.ru_av_timestamp(decoder) == -(1 << 63)
        packet = packets[0]
        assert dll.ru_av_submit(decoder, pack(packet), len(packet), 0, 0) == 0
        return count
    finally:
        dll.ru_av_close(decoder)


def main():
    parser = argparse.ArgumentParser()
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--native", type=Path, metavar="LIBRARY")
    source.add_argument("--packets", type=Path, metavar="JSON")
    args = parser.parse_args()
    fixtures = Path(__file__).resolve().parent.parent / "tests" / "fixtures"
    aac_extra, aac_packets = strip_adts(read_packets(fixtures / "clip.aac"))
    streams = [
        (1, read_packets(fixtures / "clip.h264"), b""),
        (2, aac_packets, aac_extra),
        (3, read_packets(fixtures / "clip.mp3"), b""),
    ]
    if args.packets:
        def encoded(data):
            return base64.b64encode(data).decode("ascii")

        args.packets.write_text(json.dumps([
            {"codec": codec, "packets": list(map(encoded, packets)), "extra": encoded(extra)}
            for codec, packets, extra in streams
        ]), encoding="utf-8")
        return
    dll = load(args.native.resolve())
    video, aac, mp3 = (decode(dll, *stream) for stream in streams)
    assert video == 75 and aac > 0 and mp3 > 0
    print(f"{video} H.264 pictures, {aac} AAC frames, {mp3} MP3 frames")


if __name__ == "__main__":
    main()
