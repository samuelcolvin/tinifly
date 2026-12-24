.DEFAULT_GOAL := help

.PHONY: .cargo
.cargo: ## Check that cargo is installed
	@cargo --version || echo 'Please install cargo: https://github.com/rust-lang/cargo'

.PHONY: .uv
.uv: ## Check that uv is installed
	@uv --version || echo 'Please install uv: https://docs.astral.sh/uv/getting-started/installation/'

.PHONY: install
install: .cargo .uv ## Fetch the dependencies and check that the crate compiles
	cargo check --all-targets

.PHONY: format
format: ## Format Rust code with cargo fmt
	cargo fmt

.PHONY: lint
lint: ## Check formatting, lint with clippy, and check the dependencies with cargo-deny
	cargo fmt --check
	cargo clippy --all-targets -- -D warnings
	cargo deny check

.PHONY: test
test: ## Run the tests with nextest
	cargo nextest run

.PHONY: build-py
build-py: .uv ## Build the PyPI wheel, which holds only the binary, into ./dist
	uvx maturin build --release --locked --out dist

.PHONY: all
all: lint test ## Lint and test

# (must stay last!)
.PHONY: help
help: ## Show this help (usage: make help)
	@echo "Usage: make [recipe]"
	@echo "Recipes:"
	@awk '/^[a-zA-Z0-9_-]+:.*?##/ { \
	    helpMessage = match($$0, /## (.*)/); \
	        if (helpMessage) { \
	            recipe = $$1; \
	            sub(/:/, "", recipe); \
	            printf "  \033[36mmake %-20s\033[0m %s\n", recipe, substr($$0, RSTART + 3, RLENGTH); \
	    } \
	}' $(MAKEFILE_LIST)
