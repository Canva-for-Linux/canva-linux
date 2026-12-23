# Compatibility

What was run, with what result. Canva 1.130.1 (Electron 45.1.0, universal), Darling fork branch `canva`, 23 December 2026.

Machine: a virtual machine with Ubuntu 24.04, Linux 6.18, 2 cores, **no GPU** (Mesa's software Vulkan), x86_64. CachyOS,
Hyprland, KDE and real GPUs have **not** been tested.

PASS: run with the real application. MOCKED: run, but a stand-in took the place of Darling, the browser or a server.
BLOCKED: cannot be tested here. NOT TESTED: could be, and was not.

## Version 0.1.1, with an account

Tested later the same day, with the launcher and the runtime fix of the Ubuntu package. The tables further down are from before.

| | Result | |
|---|---|---|
| Sign-in through the browser | PASS | CachyOS, Hyprland |
| Still signed in after closing Canva, and after stopping the container | PASS | CachyOS, Hyprland |
| Opening designs | PASS | 21 of 21; without the fix, Canva hung in 5 of 57 |
| Installing, starting up to the sign-in page, and purging the `.deb` | PASS | Ubuntu 26.04 in a container |
| The `.deb` on a full Ubuntu 26.04 desktop, with AppArmor on | NOT TESTED | |
| **Install Canva** in the Ubuntu package | NOT TESTED | |
| Export, upload, drag and drop, clipboard | NOT TESTED | |

## Application

| | Result | |
|---|---|---|
| Download from Canva's release server, checksum | PASS | |
| Installation, signature check of 279 files | PASS | |
| Start on Wayland (sway, no Xwayland) | PASS | 6 of 6 starts |
| Start on X11 | **FAIL** | Window blank in 2 of 6 starts without a window manager, incomplete in 3 of 6 with xfwm4 |
| Darling as setuid root / in a user namespace | PASS / PASS | |
| Page rendering, web fonts, images | PASS | Start page and sign-in page |
| Mouse on Wayland | PASS | |
| Mouse on X11 with a window manager | **FAIL** | Clicks land 24 pixels below the pointer (height of the title bar) |
| GPU process | PASS | With Chromium's older renderer, which the manager selects; the newer one needs Metal shaders Darling cannot compile |
| Application uses the GPU | NOT TESTED | It reported "GPU access is disabled" on this machine without one |
| Editor, export, upload, drag and drop, clipboard | BLOCKED | Need an account |
| Audio, camera, printing, several screens, HiDPI | NOT TESTED | |
| Backup and integrity check of a real prefix | PASS | |
| Canva's own updater | NOT TESTED | It found no newer version; the manager does the updates |

## Sign-in

All providers use the same path, so there is one result for the path. The providers' pages are in the user's browser and
do not depend on Darling.

| | Result | |
|---|---|---|
| "Log in through browser" opens canva.com in the host's browser | PASS | Wayland and X11; a stand-in for the portal received the link |
| `canva://` link reaches the application's event handler | PASS | Seen with a debugger |
| Links are passed unchanged and never logged | MOCKED, PASS | Automated test; the real log had no trace of them either |
| Complete sign-in: e-mail, sign-up, Google, Apple, Microsoft, single sign-on | BLOCKED | Needs an account |
| Multi-factor, CAPTCHA, password recovery | BLOCKED | On canva.com in the browser |
| Session after a restart, sign-out, account switch, expiry | BLOCKED | Needs an account |
| Passkeys inside the application's window | NOT TESTED | Darling lacks some of the classes; the browser is not affected |

## Darling

The fork adds what stopped Canva. Each change is a branch of its own that applies to upstream.

| Problem | Effect |
|---|---|
| `AXPrefersNonBlinkingTextInsertionIndicator…` missing | Crash at start, for every current Electron application |
| `CTFontCopyVariationAxesInternal` aborted | Page process crashed on web fonts |
| `kern.memorystatus_vm_pressure_level` missing | Crash once Canva had loaded its settings |
| No application named for web links | "Log in through browser" failed |
| `darling open` refused links | Links could not be passed from the host |

## Performance

Not measured: numbers from a machine without a GPU would say nothing about yours.
