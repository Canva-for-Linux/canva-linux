# Installation

You need an x86_64 computer, Linux 6.2 or later with Landlock (all the systems below have it), a Wayland session, and about 3 GB
of free space. The packages do not contain Canva; the manager
downloads it from Canva's server when you press **Install Canva**.

## Ubuntu 26.04

Download the `.deb` from [Releases](https://github.com/Canva-for-Linux/canva-linux/releases), then:

```sh
sudo apt install ./canva-linux_0.1.3_amd64.deb
```

The Darling runtime is in it. If an earlier version is installed, the same command updates it. Your session is kept.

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

```sh
canva-linux runtime update
```

or in the manager: *Manage → Matching Darling build*. This downloads the build that belongs to the installed version of the program, and checks it. No
root is needed, but user namespaces are. Builds from releases before 0.1.3 cannot confine web pages, so Canva does not start with them, and other builds of
Darling crash.

## Updates

| | |
|---|---|
| Canva | By itself once a day, as before: *Settings → Update Canva automatically* |
| This program | Installed as a package: looked for once a day and downloaded, then the window offers to install it |

`canva-linux config --program-updates automatic` installs new versions of the program when Canva is closed; the system still asks for your password. `off` stops looking for
them, and `--program-update-hours 6` changes the interval. The same is in the window under *Settings*. By hand:

```sh
canva-linux program check
canva-linux program update
canva-linux program rollback   # the version before
canva-linux program history
```

Versions before 0.1.3 have no updater: install 0.1.3 as described above. A program that you built from source tells you about a new version, and you update it the way
you built it.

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
