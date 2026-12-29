# To compile the listener: with the glibc of Ubuntu 24.04, so that it also runs in systems that are not the newest.
FROM ubuntu:24.04
RUN apt-get update && apt-get install -y --no-install-recommends \
        g++ cmake make git ca-certificates pkg-config \
        glslc libvulkan-dev spirv-headers \
    && rm -rf /var/lib/apt/lists/*
# For the bindings of whisper.cpp with Vulkan.
RUN apt-get update && apt-get install -y --no-install-recommends libclang1-18 libclang-common-18-dev \
    && rm -rf /var/lib/apt/lists/*
