# Build the hobbes SD card image inside Docker.
#
#   make image        build out/sdcard.img
#   make menuconfig   change Buildroot options, then `make savedefconfig`
#   make shell        open a shell in the build container
#   make test         run the Rust unit tests (zoned, zoneui) (needs one `make image` first,
#                     for Buildroot's Rust toolchain)
#   make clean        delete the build output (keeps downloads)

BR_VERSION := 2026.02.3
BUILDER    := sprinkler-builder
VOLUME     := sprinkler-work
TTY        := $(shell [ -t 0 ] && echo -it)
RUN        := docker run --rm $(TTY) \
                -v "$(CURDIR)":/src \
                -v $(VOLUME):/work \
                -e BR_VERSION=$(BR_VERSION) \
                $(BUILDER)

.PHONY: image builder test menuconfig linux-menuconfig savedefconfig shell clean

image: builder
	$(RUN) /src/scripts/build.sh

test: builder
	docker run --rm $(TTY) -v "$(CURDIR)":/src -v $(VOLUME):/work -w /src \
		-e CARGO_HOME=/work/dl/br-cargo-home -e CARGO_TARGET_DIR=/work/zoned-target \
		-e PATH=/usr/bin:/bin:/work/output/host/bin $(BUILDER) cargo test --locked

builder:
	docker build -q -t $(BUILDER) docker >/dev/null

menuconfig linux-menuconfig savedefconfig: builder
	$(RUN) /src/scripts/build.sh $@

shell: builder
	$(RUN) bash

clean: builder
	$(RUN) rm -rf /work/output
