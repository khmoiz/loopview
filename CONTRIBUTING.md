# Contributing

## Local setup

1. Install the pinned tools: `mise install` (reads `mise.toml` and `rust-toolchain.toml`).
2. Run the checks:

```sh
cargo deny check
cargo test --locked
```

`cargo deny check` enforces the licence, advisory, ban and source policy in `deny.toml`. `cargo test --locked` requires `Cargo.lock` to be up to date.

Pull requests go to `main`. See the Checks section of the README for the git hooks.
