.PHONY: check ui test build install clean

check:
	@cargo_ver=$$(awk '/^\[package\]/{p=1;next} /^\[/{p=0} p&&/^version[[:space:]]*=/{sub(/^[^"]*"/,"");sub(/".*$$/,"");print;exit}' Cargo.toml); \
	manifest_ver=$$(sed -n 's/^[[:space:]]*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' plugin/plugin.json | head -n 1); \
	ui_ver=$$(sed -n 's/^[[:space:]]*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' ui/package.json | head -n 1); \
	if [ "$$cargo_ver" != "$$manifest_ver" ] || [ "$$cargo_ver" != "$$ui_ver" ]; then \
		echo "version mismatch: Cargo.toml ($$cargo_ver), plugin/plugin.json ($$manifest_ver), ui/package.json ($$ui_ver)" >&2; exit 1; \
	fi; \
	echo "version ok: v$$cargo_ver"
ifeq ($(SKIP_UI),1)
	@test -f dist/app.html || { echo "SKIP_UI=1 set but dist/app.html is missing" >&2; exit 1; }
else
	npm --prefix ui run typecheck
	npm --prefix ui run build
endif
	cargo test
	python3 -m unittest discover -s tests/python -v

ui:
	npm --prefix ui run typecheck
	npm --prefix ui run build

test:
	cargo test
	python3 -m unittest discover -s tests/python -v

build:
ifneq ($(SKIP_UI),1)
	npm --prefix ui run build
endif
	cargo build --release

install:
	./install.sh $(if $(filter 1,$(SKIP_UI)),--skip-ui,)

clean:
	rm -rf target worker/__pycache__ tests/python/__pycache__
