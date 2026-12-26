# Source this file before running Android builds:  . scripts/android-env.sh
# Existing values win, so CI or another machine can override them.
export JAVA_HOME="${TOOLS_JAVA_HOME:-$HOME/android-studio/jbr}"
# Without Android Studio, the one that scripts/setup.sh installs.
[ -d "$JAVA_HOME" ] || export JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64
export ANDROID_HOME="${ANDROID_HOME:-$HOME/Android/Sdk}"
export NDK_HOME="${NDK_HOME:-$ANDROID_HOME/ndk/30.0.16248370}"

# The script engine of the video tool generates its Android bindings with the NDK's clang.
_ndk_llvm="$NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64"
export LIBCLANG_PATH="${LIBCLANG_PATH:-$_ndk_llvm/lib}"
export BINDGEN_EXTRA_CLANG_ARGS_aarch64_linux_android="--sysroot=$_ndk_llvm/sysroot --target=aarch64-linux-android24"
export BINDGEN_EXTRA_CLANG_ARGS_x86_64_linux_android="--sysroot=$_ndk_llvm/sysroot --target=x86_64-linux-android24"
export BINDGEN_EXTRA_CLANG_ARGS_armv7_linux_androideabi="--sysroot=$_ndk_llvm/sysroot --target=armv7a-linux-androideabi24"
export BINDGEN_EXTRA_CLANG_ARGS_i686_linux_android="--sysroot=$_ndk_llvm/sysroot --target=i686-linux-android24"
unset _ndk_llvm
