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
tests/sandbox/run.sh   # tries to get out of the sandbox; with a directory of a Darling build also from inside Darling (needs clang, lld)
CANVA_DMG=Canva-….dmg cargo test -- --ignored   # with a real image that you downloaded from Canva, and the real releases on GitHub
CI=1 tests/package-update.sh FILE               # the root part of an update, with a real package. Only in a container
```

What needs the real application is in [COMPATIBILITY](COMPATIBILITY.md), with the steps.

## Packages

- **Arch:** `makepkg` in `packaging/arch`. It builds the tag of the version.
- **Ubuntu:** `packaging/ubuntu/build-deb.sh darling-canva-….tar.zst`, on Ubuntu 26.04 with `git dpkg-dev zstd` as well. The same
  commit, runtime and tools give the same file; CI builds it twice and compares.
- **Runtime:** `packaging/runtime/build.sh EARLIER.tar.zst NEW.tar.zst`, on Ubuntu 24.04. It takes the build of 0.1.2, compiles darlingserver and the
  shader compilers from their sources with our `patches/`, and adds the wrapper and LLVM 18. Building all of Darling is described in the
  [fork](https://github.com/Canva-for-Linux/darling-canva/blob/canva/fork/README.md). `packaging/patch-runtime.sh` made archive `20261223-2` from `-1`.

## Releases

The updater needs these names: `canva-linux_VERSION_amd64.deb`, `canva-linux-VERSION-1-x86_64.pkg.tar.zst`, `darling-canva-DATE-N-x86_64.tar.zst` and
`SHA256SUMS`, which lists all of them, in a release with the tag `vVERSION` that is neither a draft nor a pre-release. Upload everything before publishing.
To sign releases, see `packaging/sign-release.sh`.

The version is the one in `Cargo.toml`; `packaging/arch/PKGBUILD` repeats it.
