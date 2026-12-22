################################################################################
#
# sprinkler: zoned, zonectl and zoneui from this repo's Cargo workspace
#
################################################################################

SPRINKLER_VERSION = 0.1.0
SPRINKLER_SITE = $(BR2_EXTERNAL_SPRINKLER_PATH)/..
SPRINKLER_SITE_METHOD = local
SPRINKLER_LICENSE = MIT (zoned, zonectl), GPL-3.0-only (zoneui)
SPRINKLER_DEPENDENCIES = fontconfig host-pkgconf
# Copy only the workspace, not the build output, backups or secrets.
SPRINKLER_OVERRIDE_SRCDIR_RSYNC_EXCLUSIONS = \
	--exclude target --exclude backup --exclude out --exclude secrets \
	--exclude docs --exclude br2-external --exclude docker

# Buildroot vendors a cargo package's crates when it downloads the source,
# which doesn't happen for a local package. Vendor them here instead, so the
# build itself still runs offline against Cargo.lock.
define SPRINKLER_VENDOR_CRATES
	cd $(@D) && \
	$(HOST_MAKE_ENV) CARGO_HOME=$(BR_CARGO_HOME) \
		cargo vendor --locked --versioned-dirs VENDOR > $(@D)/cargo-vendor.toml && \
	mkdir -p .cargo && mv cargo-vendor.toml .cargo/config.toml
endef
SPRINKLER_PRE_CONFIGURE_HOOKS += SPRINKLER_VENDOR_CRATES

# cargo install can't install from a workspace root, so copy the binaries.
define SPRINKLER_INSTALL_TARGET_CMDS
	for bin in zoned zonectl zoneui zoneweb; do \
		$(INSTALL) -D -m 0755 $(@D)/target/$(RUSTC_TARGET_NAME)/release/$$bin \
			$(TARGET_DIR)/usr/bin/$$bin || exit 1; \
	done
endef

$(eval $(cargo-package))
