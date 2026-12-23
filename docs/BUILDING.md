# Building

| | Packages |
|---|---|
| Arch | `rust gcc pkgconf gtk4 libadwaita 7zip xdg-utils desktop-file-utils python openssl` |
| Ubuntu 26.04 | `cargo gcc pkgconf libgtk-4-dev libadwaita-1-dev 7zip xdg-utils desktop-file-utils python3 openssl` |
| Debian 13 | The same, with `cargo` from trixie-backports (`apt install -t trixie-backports cargo`) |
| Fedora 44 | `cargo rust gcc gtk4-devel libadwaita-devel 7zip xdg-utils desktop-file-utils python3 openssl libasan libubsan` |

Rust 1.92 or newer is needed.

```sh
cargo build --release --locked
packaging/install-local.sh        # into ~/.local; uninstall-local.sh removes it
```

`--no-default-features` leaves out the window and with it GTK.

## Tests

```sh
cargo test             # Darling and the browser are stand-ins here
tests/launcher.py      # the launcher, with the address and undefined behaviour sanitizers
CANVA_DMG=Canva-….dmg cargo test -- --ignored   # with a real image that you downloaded from Canva
```

What needs the real application is in [COMPATIBILITY](COMPATIBILITY.md), with the steps.

## Packages

- **Arch:** `makepkg` in `packaging/arch`. It builds the tag of the version.
- **Ubuntu:** `packaging/ubuntu/build-deb.sh darling-canva-….tar.zst`, on Ubuntu 26.04 with `git dpkg-dev zstd` as well. The same
  commit, runtime and tools give the same file; CI builds it twice and compares.
- **Runtime:** the steps are in the [fork](https://github.com/Canva-for-Linux/darling-canva/blob/canva/fork/README.md).
  `packaging/patch-runtime.sh` makes archive `-2` from `-1`.

The version is the one in `Cargo.toml`; `packaging/arch/PKGBUILD` repeats it.
