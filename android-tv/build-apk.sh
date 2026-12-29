#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ANDROID_DIR="$ROOT_DIR/android-tv"
JNI_DIR="$ANDROID_DIR/rust-jni"
JNILIBS_DIR="$ANDROID_DIR/app/src/main/jniLibs"
OUT_DIR="$ROOT_DIR/dist_release"

NDK_ROOT="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}"
if [ -z "$NDK_ROOT" ] && [ -n "${ANDROID_HOME:-}" ] && [ -d "$ANDROID_HOME/ndk" ]; then
  NDK_ROOT="$(ls -d "$ANDROID_HOME"/ndk/* | sort -V | tail -n1)"
fi
if [ -z "$NDK_ROOT" ]; then
  echo "ERROR: Set ANDROID_NDK_HOME or install NDK inside ANDROID_HOME/ndk" >&2
  exit 1
fi

HOST_TAG="linux-x86_64"
if [ "$(uname -s)" = "Darwin" ]; then
  HOST_TAG="darwin-x86_64"
fi
LLVM_BIN="$NDK_ROOT/toolchains/llvm/prebuilt/$HOST_TAG/bin"
if [ ! -d "$LLVM_BIN" ]; then
  echo "ERROR: NDK LLVM bin not found at $LLVM_BIN" >&2
  exit 1
fi

echo "Using NDK: $NDK_ROOT"
mkdir -p "$JNILIBS_DIR/arm64-v8a" "$JNILIBS_DIR/armeabi-v7a" "$JNILIBS_DIR/x86_64" "$OUT_DIR"

export AR_aarch64_linux_android="$LLVM_BIN/llvm-ar"
export CC_aarch64_linux_android="$LLVM_BIN/aarch64-linux-android21-clang"
export CXX_aarch64_linux_android="$LLVM_BIN/aarch64-linux-android21-clang++"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$LLVM_BIN/aarch64-linux-android21-clang"

export AR_armv7_linux_androideabi="$LLVM_BIN/llvm-ar"
export CC_armv7_linux_androideabi="$LLVM_BIN/armv7a-linux-androideabi21-clang"
export CXX_armv7_linux_androideabi="$LLVM_BIN/armv7a-linux-androideabi21-clang++"
export CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_LINKER="$LLVM_BIN/armv7a-linux-androideabi21-clang"

export AR_x86_64_linux_android="$LLVM_BIN/llvm-ar"
export CC_x86_64_linux_android="$LLVM_BIN/x86_64-linux-android21-clang"
export CXX_x86_64_linux_android="$LLVM_BIN/x86_64-linux-android21-clang++"
export CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER="$LLVM_BIN/x86_64-linux-android21-clang"

cd "$JNI_DIR"
cargo build --release --target aarch64-linux-android
cargo build --release --target armv7-linux-androideabi
cargo build --release --target x86_64-linux-android

cp "$JNI_DIR/target/aarch64-linux-android/release/libmoviebox_android.so" "$JNILIBS_DIR/arm64-v8a/libmoviebox_android.so"
cp "$JNI_DIR/target/armv7-linux-androideabi/release/libmoviebox_android.so" "$JNILIBS_DIR/armeabi-v7a/libmoviebox_android.so"
cp "$JNI_DIR/target/x86_64-linux-android/release/libmoviebox_android.so" "$JNILIBS_DIR/x86_64/libmoviebox_android.so"

if [ -z "${MOVIEBOX_KEYSTORE:-}" ] && [ ! -f "$ANDROID_DIR/release.jks" ]; then
  echo "Generating Android TV release signing keystore..."
  keytool -genkeypair -noprompt -v \
    -keystore "$ANDROID_DIR/release.jks" \
    -storepass moviebox \
    -keypass moviebox \
    -alias moviebox \
    -keyalg RSA \
    -keysize 2048 \
    -validity 10000 \
    -dname "CN=MovieBox TV,O=MovieBox,C=IN"
fi

cd "$ANDROID_DIR"
GRADLE_BIN="${GRADLE_BIN:-gradle}"
"$GRADLE_BIN" :app:assembleTvRelease :app:assemblePhoneRelease --no-daemon

TV_APK_SRC="$ANDROID_DIR/app/build/outputs/apk/tv/release/app-tv-release.apk"
PHONE_APK_SRC="$ANDROID_DIR/app/build/outputs/apk/phone/release/app-phone-release.apk"
cp "$TV_APK_SRC" "$OUT_DIR/MultiCinema-AndroidTV.apk"
cp "$PHONE_APK_SRC" "$OUT_DIR/MultiCinema-Phone.apk"
ls -lh "$OUT_DIR/MultiCinema-AndroidTV.apk" "$OUT_DIR/MultiCinema-Phone.apk"
