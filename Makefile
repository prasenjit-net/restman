.DEFAULT_GOAL := help
.PHONY: help build release run test load-tests lint fmt check bundle icon screenshots bump clean

help: ## Show this help
	@awk -F ':.*## ' '/^[a-z-]+:.*## / {printf "  %-11s %s\n", $$1, $$2}' $(MAKEFILE_LIST)

build: ## Debug build
	cargo build

release: ## Optimized build
	cargo build --release

run: ## Run the app; pass arguments with ARGS="file.json"
	cargo run -- $(ARGS)

test: ## Run all tests but the load tests
	cargo test --workspace

load-tests: ## Run the load tests, which CI does not
	cargo test -p restman-engine -p restman --test load --bin restman -- --ignored --skip acts_as_the_command

lint: ## Clippy with warnings as errors
	cargo clippy --workspace --all-targets -- -D warnings

fmt: ## Format the code
	cargo fmt --all

check: ## Everything CI checks
	cargo fmt --all --check
	$(MAKE) lint test

bundle: ## Build target/Restman.app (macOS)
	cargo xtask bundle --release

icon: ## Regenerate the application icon
	python3 tools/gen_app_icon.py

screenshots: ## Redraw the pictures in the README
	mkdir -p target/screenshots docs/screenshots
	RESTMAN_SCREENSHOTS="$(CURDIR)/target/screenshots" cargo test -p restman --bin restman
	cd target/screenshots && cp showcase.png across.png light.png palette.png load-report.png "$(CURDIR)/docs/screenshots"

bump: ## Bump the version; LEVEL=patch|minor|major
	cargo xtask bump-version $(or $(LEVEL),patch)

clean: ## Remove build output
	cargo clean
