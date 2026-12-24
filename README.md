# Canva for Linux

Runs the official macOS version of Canva on Linux, through [our fork](https://github.com/Canva-for-Linux/darling-canva) of
[Darling](https://github.com/darlinghq/darling). This is the manager: it downloads Canva from Canva's own server, verifies
it, installs it into a prefix of its own, keeps it up to date and starts it.

**Unofficial.** Not made, endorsed or supported by Canva or Apple. It contains no Canva software.

**Early.** Signing in, staying signed in after a restart and opening designs work. Canva draws with the graphics card where
that works (tested with one NVIDIA card), and in software otherwise; `canva-linux diagnose` says which of the two it is.
Web pages are confined by the Linux kernel. See [what was tested](docs/COMPATIBILITY.md) and [what to know before you sign in](SECURITY.md).

## Install

**Ubuntu 26.04:** download the `.deb` from [Releases](https://github.com/Canva-for-Linux/canva-linux/releases) and install it:

```sh
sudo apt install ./canva-linux_0.1.4_amd64.deb
```

**Arch, CachyOS, Fedora, Debian:** see [Installation](docs/INSTALLATION.md).

## Use

Open **Canva for Linux** and press **Install Canva**. After that **Canva** is in your applications menu. Use a Wayland
session: X11 has known problems.

Everything also works in a terminal: `canva-linux --help`.

| | |
|---|---|
| `canva-linux install` / `update` | Download and install the current version of Canva |
| `canva-linux run` | Start Canva |
| `canva-linux rollback` | Go back to the version of Canva before |
| `canva-linux program update` | Update this program itself; also `check`, `rollback`, `history` |
| `canva-linux prefix backup` | Back up your data, with the signed-in session |
| `canva-linux diagnose` | See what is missing |
| `canva-linux uninstall` | Remove Canva; `--user-data` also removes the prefix |

[Installation](docs/INSTALLATION.md) · [Compatibility](docs/COMPATIBILITY.md) · [Troubleshooting](docs/TROUBLESHOOTING.md) ·
[Security](SECURITY.md) · [Legal](LEGAL.md) · [Building](docs/BUILDING.md) · [Architecture](docs/ARCHITECTURE.md) ·
[Contributing](CONTRIBUTING.md)

## License

GPL-3.0-or-later. Canva is a trademark of its owner, macOS one of Apple Inc. More in [LEGAL](LEGAL.md).
