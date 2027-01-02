<p align="center">
  <img src="crates/roomio-ui/assets/icon.svg" alt="Roomio icon" width="128">
</p>

<h1 align="center">Roomio</h1>

<p align="center">
  Draw an apartment plan in 2D, see it in 3D, furnish it.
</p>

Roomio is a native, Linux-first interior design app written in Rust, with
[GPUI](https://www.gpui.rs) for the interface and its own
[wgpu](https://wgpu.rs) engine for 3D. Everything can also be done from the
command line, by people and AI agents; changes show up in the open app at once.

## Run

You need [Rust](https://rustup.rs), a GPU driver that wgpu supports and, for the app, Wayland.

```sh
cargo run --release -p roomio-app -- home.roomio
```

## Command line

```sh
cargo build --release -p roomio-cli
alias roomio=target/release/roomio

roomio new home.roomio --name "My home"
roomio room add home.roomio --name Kitchen --size 4m,3.2m
roomio render home.roomio kitchen.png --room Kitchen --realistic
roomio --help
```

## Develop

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

[CLAUDE.md](CLAUDE.md) describes the crates and the rules of the code,
[docs/design.md](docs/design.md) the design.
