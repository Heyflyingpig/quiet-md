#!/bin/zsh
# Builds the app as the shared library the Activity loads (libquiet_md.so) for each ABI in
# $ABIS (default arm64-v8a; the emulator on Intel wants x86_64) and puts it in the Gradle
# project's jniLibs. The root crate is a binary (rustc won't make a cdylib of it beside the bin):
# it is linked with -shared instead, a library whose exports are the JNI entry points
# (src/android.rs, vendor/gpui_android). 16 KB pages, as
# Android 15+ devices require. PROFILE: release (default) or dist (what ships).
set -e
cd "${0:A:h}/../.."
source packaging/android/env.sh
profile=${PROFILE:-release}
abis=(${=ABIS:-arm64-v8a})
for abi in $abis; do
  case $abi in
    arm64-v8a) target=aarch64-linux-android ;;
    x86_64) target=x86_64-linux-android ;;
    *) echo "unknown ABI $abi" >&2; exit 1 ;;
  esac
  CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-6} nice -n 10 cargo rustc -p quiet_md --bin quiet_md --target $target --profile $profile --locked -- \
    -C link-arg=-shared -C 'link-arg=-Wl,--export-dynamic-symbol=Java_*' -C link-arg=-Wl,-z,max-page-size=16384 -C link-arg=-Wl,-z,common-page-size=16384 -C link-arg=-Wl,-soname,libquiet_md.so -C link-arg=-Wno-unused-command-line-argument
  dir=target/$target/$profile
  lib=$dir/quiet_md
  out=packaging/android/app/src/main/jniLibs/$abi
  mkdir -p $out
  cp $lib $out/libquiet_md.so
  # The shipped library goes without its symbol table (a release's is kept beside the APK).
  if [[ $profile == dist ]]; then cp $lib $dir/libquiet_md.full.so; $STRIP_ANDROID --strip-all $out/libquiet_md.so; fi
  # Every symbol it takes from the system must be there on the oldest Android it installs on:
  # bionic grows by API level, and a name from a newer one (libc's `backtrace`, API 33) fails the
  # library's load, the app closing at once (#663).
  sysroot=$NDK/toolchains/llvm/prebuilt/$host/sysroot/usr/lib/$target/$API
  have=$(for so in $($READELF -d $out/libquiet_md.so | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p'); do [[ -f $sysroot/$so ]] && $bin/llvm-nm -D --defined-only $sysroot/$so | awk '{print $NF}'; done | sed 's/@.*//' | sort -u)
  # (weak ones, `w`, may be missing: Rust's std looks before it calls `copy_file_range`)
  missing=$(comm -23 <($bin/llvm-nm -D --undefined-only $out/libquiet_md.so | awk '$1 == "U" {print $2}' | sed 's/@.*//' | sort -u) <(echo $have))
  if [[ -n $missing ]]; then echo "libquiet_md.so needs symbols Android API $API doesn't have:" >&2; echo $missing >&2; exit 1; fi
  ls -l $out/libquiet_md.so
done
