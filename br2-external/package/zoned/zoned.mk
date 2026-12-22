################################################################################
#
# zoned
#
################################################################################

ZONED_VERSION = 0.1.0
ZONED_SITE = $(BR2_EXTERNAL_SPRINKLER_PATH)/../zoned
ZONED_SITE_METHOD = local
ZONED_LICENSE = MIT
ZONED_OVERRIDE_SRCDIR_RSYNC_EXCLUSIONS = --exclude target

# Buildroot vendors a cargo package's crates when it downloads the source,
# which doesn't happen for a local package. Vendor them here instead, so the
# build itself still runs offline against Cargo.lock.
define ZONED_VENDOR_CRATES
	cd $(@D) && \
	$(HOST_MAKE_ENV) CARGO_HOME=$(BR_CARGO_HOME) \
		cargo vendor --locked --versioned-dirs VENDOR > $(@D)/cargo-vendor.toml && \
	mkdir -p .cargo && mv cargo-vendor.toml .cargo/config.toml
endef
ZONED_PRE_CONFIGURE_HOOKS += ZONED_VENDOR_CRATES

$(eval $(cargo-package))
