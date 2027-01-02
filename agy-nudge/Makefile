.PHONY: check test build install clean

check:
	@cargo_ver=$$(awk '/^\[package\]/{p=1;next} /^\[/{p=0} p&&/^version[[:space:]]*=/{sub(/^[^"]*"/,"");sub(/".*$$/,"");print;exit}' Cargo.toml); \
	manifest_ver=$$(sed -n 's/^[[:space:]]*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' plugin/plugin.json | head -n 1); \
	if [ "$$cargo_ver" != "$$manifest_ver" ]; then \
		echo "version mismatch: Cargo.toml ($$cargo_ver) != plugin/plugin.json ($$manifest_ver)" >&2; exit 1; \
	fi; \
	echo "version ok: v$$cargo_ver"
	cargo test

test:
	cargo test

build:
	cargo build --release

install:
	./install.sh $(if $(FORCE),--force,)

clean:
	rm -rf target
