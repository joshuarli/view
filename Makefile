.PHONY: build test lint package install bench toolchain clean

APP := View.app
INSTALL_DIR ?= /Applications

build:
	cargo build --profile dist --bin app --features app

test:
	cargo test --profile dist --features app

lint:
	CARGO_BUILD_WARNINGS=deny cargo check --profile dist --lib --all-features --locked

package:
	sh scripts/package-app.sh

install: package
	mkdir -p $(INSTALL_DIR)
	cp -R $(APP) $(INSTALL_DIR)/
	echo "installed $(INSTALL_DIR)/$(APP)"

bench:
	sh scripts/bench.sh $(BENCH) $(BENCH_ARGS)

toolchain:
	sh scripts/install-gluon.sh

clean:
	cargo clean
	rm -rf $(APP)
