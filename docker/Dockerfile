# Build environment for the hobbes Buildroot image.
# Runs natively on Apple Silicon (linux/arm64) as well as x86_64.
FROM debian:trixie

ENV DEBIAN_FRONTEND=noninteractive

RUN apt-get update && apt-get install -y --no-install-recommends \
        bc bison build-essential bzip2 ca-certificates cpio curl file flex \
        git gzip libncurses-dev locales make patch perl python3 rsync sed \
        tar unzip wget which xz-utils \
        libfontconfig-dev pkg-config \
    && rm -rf /var/lib/apt/lists/* \
    && sed -i 's/^# *en_US.UTF-8/en_US.UTF-8/' /etc/locale.gen && locale-gen

ENV LANG=en_US.UTF-8

# Buildroot should not run as root. /work is a named Docker volume
# (case-sensitive, fast) holding the Buildroot tree, downloads and output;
# Docker copies this directory's ownership into the volume on first use.
RUN useradd -m -u 1000 builder && mkdir /work && chown builder:builder /work
USER builder
WORKDIR /work
