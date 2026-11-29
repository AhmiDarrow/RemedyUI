#!/bin/sh
set -eu

usage() {
    echo "usage: $0 native|android|wasm /path/to/ffmpeg-9.1 /path/to/output" >&2
    exit 2
}

[ "$#" -eq 3 ] || usage
mode=$1
case "$mode" in native|android|wasm) ;; *) usage ;; esac
source_dir=$(cd "$2" && pwd -P)
mkdir -p "$3"
output_dir=$(cd "$3" && pwd -P)
shim_dir=$(cd "$(dirname "$0")" && pwd -P)
[ "$(cat "$source_dir/FF_VERSION")" = '9.1' ] || {
    echo 'Expected the verified FFmpeg 9.1 source release' >&2
    exit 2
}
build_dir="$output_dir/ffmpeg-$mode"
mkdir -p "$build_dir"
cd "$build_dir"

# The player demuxes and fetches media. Only the elementary decoders and their
# utility library are included in this build.
set -- --disable-everything --disable-programs --disable-doc --disable-network \
    --disable-autodetect --disable-avdevice --disable-avfilter --disable-avformat \
    --disable-swresample --disable-swscale --disable-hwaccels \
    --enable-avcodec --enable-avutil \
    --enable-decoder=h264,aac,mp3float --enable-static --disable-shared --enable-pic

if [ "$mode" = wasm ]; then
    command -v emcc >/dev/null
    "$source_dir/configure" "$@" --enable-cross-compile --arch=wasm --target-os=none \
        --cc=emcc --ar=emar --ranlib=emranlib --nm=emnm --disable-stripping \
        --disable-pthreads --disable-w32threads --disable-asm --extra-cflags=-msimd128
elif [ "$mode" = android ]; then
    ndk=$(cd "${ANDROID_NDK_HOME:?set ANDROID_NDK_HOME to the Android NDK}" && pwd -P)
    target=${TARGET:-aarch64-linux-android}
    case "$target" in
        aarch64-linux-android) arch=aarch64; triple=$target ;;
        armv7-linux-androideabi) arch=arm; triple=armv7a-linux-androideabi ;;
        x86_64-linux-android) arch=x86_64; triple=$target ;;
        *) echo "Unsupported Android target: $target" >&2; exit 2 ;;
    esac
    api=${ANDROID_API:-26}
    case "$api" in ''|*[!0-9]*) echo "Invalid Android API level: $api" >&2; exit 2 ;; esac
    for bin in "$ndk"/toolchains/llvm/prebuilt/*/bin; do break; done
    cc="$bin/$triple$api-clang"
    # The NDK's Windows compiler launcher needs cmd.exe. Clang itself accepts the same target.
    if [ -f "$bin/clang.exe" ]; then
        cc="$bin/clang.exe"
        target_flag="--target=$triple$api"
        suffix=.exe
    else
        target_flag=
        suffix=
    fi
    [ -x "$cc" ] || { echo "Android compiler missing: $cc" >&2; exit 2; }
    "$source_dir/configure" "$@" --enable-cross-compile --arch="$arch" --target-os=android \
        --cc="$cc" --ar="$bin/llvm-ar$suffix" --ranlib="$bin/llvm-ranlib$suffix" \
        --nm="$bin/llvm-nm$suffix" --disable-stripping --disable-asm \
        --extra-cflags="$target_flag" --extra-ldflags="$target_flag"
else
    "$source_dir/configure" "$@" --cc="${CC:-cc}" --disable-asm
fi
make -j "${JOBS:-4}" libavcodec/libavcodec.a libavutil/libavutil.a

if [ "$mode" = android ]; then
    set --
    [ -z "$target_flag" ] || set -- "$target_flag"
    "$cc" "$@" -std=c11 -Wall -Wextra -Werror -O3 -fPIC -I. -I"$source_dir" \
        "$shim_dir/remedy_avcodec.c" libavcodec/libavcodec.a libavutil/libavutil.a \
        -shared -Wl,-z,defs,-z,max-page-size=16384 -lm -o "$output_dir/libremedy_avcodec.so"
elif [ "$mode" = wasm ]; then
    exports='["_malloc","_free","_ru_av_open","_ru_av_close","_ru_av_submit","_ru_av_drain","_ru_av_flush","_ru_av_receive","_ru_av_timestamp","_ru_av_get_video","_ru_av_get_audio","_ru_av_copy_plane","_ru_av_copy_audio"]'
    emcc -std=c11 -Wall -Wextra -Werror -O3 -msimd128 -I. -I"$source_dir" \
        "$shim_dir/remedy_avcodec.c" libavcodec/libavcodec.a libavutil/libavutil.a \
        --no-entry -sENVIRONMENT=worker -sMODULARIZE=1 -sEXPORT_ES6=1 \
        -sALLOW_MEMORY_GROWTH=1 -sWASM_BIGINT=1 -sEXPORTED_FUNCTIONS="$exports" \
        '-sEXPORTED_RUNTIME_METHODS=["HEAPU8","HEAPF32"]' \
        -o "$output_dir/remedy_avcodec.mjs"
    cp "$shim_dir/worker.mjs" "$output_dir/remedy-portable-codec-worker.mjs"
else
    set --
    case "$(uname -s)" in
        Darwin) library=libremedy_avcodec.dylib; shared=-dynamiclib ;;
        MINGW*|MSYS*|CYGWIN*)
            library=remedy_avcodec.dll
            shared=-shared
            set -- -lbcrypt
            # POSIX-threaded MinGW may use winpthreads. Link the archive when
            # available so the shim does not need a compiler DLL at runtime.
            if [ "$("${CC:-cc}" -print-file-name=libwinpthread.a)" != libwinpthread.a ]; then
                set -- "$@" -Wl,-Bstatic -lwinpthread -Wl,-Bdynamic
            fi
            ;;
        *) library=libremedy_avcodec.so; shared=-shared ;;
    esac
    "${CC:-cc}" -std=c11 -Wall -Wextra -Werror -O3 -fPIC -I. -I"$source_dir" \
        "$shim_dir/remedy_avcodec.c" libavcodec/libavcodec.a libavutil/libavutil.a \
        "$shared" -lm "$@" -o "$output_dir/$library"
fi
