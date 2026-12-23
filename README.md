# Canva for Linux

Runs the official macOS version of Canva on Linux, through [our fork](https://github.com/Canva-for-Linux/darling-canva) of
[Darling](https://github.com/darlinghq/darling). This is the manager: it downloads Canva from Canva's own server, verifies
it, installs it into a prefix of its own, keeps it up to date and starts it.

**Unofficial.** Not made, endorsed or supported by Canva or Apple. It contains no Canva software.

**Early.** Signing in, staying signed in after a restart and opening designs work. Canva draws without the graphics card,
so large designs can be slow. See [what was tested](docs/COMPATIBILITY.md) and [what to know before you sign in](SECURITY.md).

## Install

On Ubuntu 26.04, download the `.deb` from [Releases](https://github.com/Canva-for-Linux/canva-linux/releases). It brings
the Darling runtime with it:

```sh
sudo apt install ./canva-linux_0.1.1_amd64.deb
```

On Arch Linux and CachyOS:

```sh
sudo pacman -S --needed base-devel git
git clone https://github.com/Canva-for-Linux/canva-linux && cd canva-linux/packaging/arch
makepkg -si
```

Elsewhere: `cargo build --release` needs Rust 1.92, GTK 4.12 and libadwaita 1.5; at run time also 7-Zip, xdg-utils and
desktop-file-utils. Then `packaging/install-local.sh` installs it for your user.

You also need the runtime, a build of our Darling fork. Other Darling builds crash. Add the archive in the manager under
*Manage → Add a Darling build*, or with `canva-linux runtime add darling-canva-….tar.zst --name canva`. It needs no root.

The Ubuntu package is built by `packaging/ubuntu/build-deb.sh` from the manager's Arch package and the runtime archive, both
on the Releases page. It adds a [launcher](launcher/canva-launcher.c), a small Wayland and D-Bus proxy that lets sign-in links
open and window manager shortcuts work, and a [fix](patches) for Canva hanging when a design was opened.

## Use

Open **Canva for Linux** and press **Install Canva**. After that **Canva** is in your applications menu. Use a Wayland
session: X11 has known problems.

Everything also works in a terminal: `canva-linux --help`.

| | |
|---|---|
| `canva-linux install` / `update` | Download and install the current version |
| `canva-linux run` | Start Canva |
| `canva-linux rollback` | Go back to the version before |
| `canva-linux prefix backup` | Back up your data, with the signed-in session |
| `canva-linux diagnose` | See what is missing |
| `canva-linux uninstall` | Remove Canva; `--user-data` also removes the prefix |

[Troubleshooting](docs/TROUBLESHOOTING.md) · [Architecture](docs/ARCHITECTURE.md)

## License

GPL-3.0-or-later. Canva is a trademark of its owner, macOS one of Apple Inc.
