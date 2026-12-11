# Build the hobbes SD card image inside Docker.
#
#   make image        build out/sdcard.img
#   make menuconfig   change Buildroot options, then `make savedefconfig`
#   make shell        open a shell in the build container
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

.PHONY: image builder menuconfig linux-menuconfig savedefconfig shell clean

image: builder
	$(RUN) /src/scripts/build.sh

builder:
	docker build -q -t $(BUILDER) docker >/dev/null

menuconfig linux-menuconfig savedefconfig: builder
	$(RUN) /src/scripts/build.sh $@

shell: builder
	$(RUN) bash

clean: builder
	$(RUN) rm -rf /work/output
