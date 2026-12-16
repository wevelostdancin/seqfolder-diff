.PHONY: check fast fix hooks run bench

check:
	./scripts/check.sh check

fast:
	./scripts/check.sh fast

fix:
	./scripts/check.sh fix

hooks:
	bash scripts/install-hooks.sh

run:
	cargo run --release

bench:
	cargo run --release --example bench -- $(ARGS)
