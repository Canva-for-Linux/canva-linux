# Installation

You need an x86_64 computer, a Wayland session, and about 3 GB of free space. The packages do not contain Canva; the manager
downloads it from Canva's server when you press **Install Canva**.

## Ubuntu 26.04

Download the `.deb` from [Releases](https://github.com/Canva-for-Linux/canva-linux/releases), then:

```sh
sudo apt install ./canva-linux_0.1.2_amd64.deb
```

The Darling runtime is in it. If 0.1.1 is installed, the same command updates it. Your session is kept.

## Arch Linux, CachyOS

```sh
sudo pacman -S --needed base-devel git
git clone https://github.com/Canva-for-Linux/canva-linux && cd canva-linux/packaging/arch
makepkg -si
```

Then [add the runtime](#the-runtime).

## Fedora, Debian and others

There is no package. [Build it](BUILDING.md), run `packaging/install-local.sh`, which installs for your user only, and
[add the runtime](#the-runtime). Debian 13 needs `cargo` from trixie-backports.

The manager was built and tested on Debian 13 and Fedora 44. Canva itself was not started there.

## The runtime

Download `darling-canva-20261223-2-x86_64.tar.zst` from Releases. Archive `-1` lacks a fix, and Canva now and then hangs with it.
Other builds of Darling crash.

```sh
canva-linux runtime add darling-canva-20261223-2-x86_64.tar.zst --name canva
```

or in the manager: *Manage → Add a Darling build*. No root is needed, but user namespaces are.

## Check

`canva-linux diagnose` names what is missing. See also [Troubleshooting](TROUBLESHOOTING.md).

## Remove

```sh
canva-linux uninstall              # Canva; your session stays
canva-linux uninstall --user-data  # also the session and local files
```

Then remove the program: `sudo apt purge canva-linux`, `sudo pacman -R canva-linux` or `packaging/uninstall-local.sh`. What is
left is yours to delete: `~/.config/canva-linux`, `~/.local/share/canva-linux` (runtimes, backups) and `~/.local/state/canva-linux`.
Backups contain the signed-in session.
