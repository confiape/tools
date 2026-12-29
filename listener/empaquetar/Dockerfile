# Entorno para compilar: glibc 2.39, para que el ejecutable sirva también en sistemas menos nuevos.
FROM ubuntu:24.04
RUN apt-get update && apt-get install -y --no-install-recommends \
        g++ cmake make git ca-certificates pkg-config \
        glslc libvulkan-dev spirv-headers libfontconfig-dev \
    && rm -rf /var/lib/apt/lists/*
# Para generar los bindings de whisper.cpp con Vulkan.
RUN apt-get update && apt-get install -y --no-install-recommends libclang1-18 libclang-common-18-dev \
    && rm -rf /var/lib/apt/lists/*
# Para el test que dibuja la ventana.
RUN apt-get update && apt-get install -y --no-install-recommends fonts-dejavu-core && rm -rf /var/lib/apt/lists/*
