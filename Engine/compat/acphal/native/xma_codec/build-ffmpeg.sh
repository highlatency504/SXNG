#!/bin/bash
set -eu
export PATH="$PATH:/usr/bin"
chmod +x ../msvc-cl.sh
../ffmpeg-8.1.4/configure \
    --prefix=../ffmpeg-install \
    --toolchain=msvc --cc=../msvc-cl.sh --cxx=../msvc-cl.sh --host-cc=../msvc-cl.sh \
    --target-os=win64 --arch=x86_64 \
    --enable-shared --disable-static --disable-gpl --disable-nonfree --disable-version3 \
    --disable-autodetect --disable-everything --enable-decoder=xma2 \
    --enable-avcodec --enable-avutil --disable-avdevice --disable-avformat \
    --disable-avfilter --disable-swscale --disable-swresample --disable-programs \
    --disable-doc --disable-debug --disable-network --disable-x86asm
make -j"$1"
make install
