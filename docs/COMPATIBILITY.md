# Compatibility

What was run, with what result. Canva 1.130.1 (Electron 45.1.0), December 2026.

PASS: run with the real application. AUTOMATED: run in the test suite, where stand-ins take the place of Darling, the browser
or a server. NOT TESTED: nobody ran it, so nothing is claimed. The steps to run it are [below](#tests-that-need-an-account).

## Version 0.1.2

Run in a clean Ubuntu 26.04 in a container, with sway without a screen and a virtual mouse and keyboard, on an Intel Core
Ultra 5 225F. Not signed in.

| | Result | |
|---|---|---|
| Install the `.deb`; update from 0.1.1; remove | PASS | |
| **Install Canva** in the window: download, both proofs, menu entry | PASS | 18 s |
| Start up to the sign-in page | PASS | 6 of 6 |
| Start again directly after `stop` | PASS | |
| Start again after Canva was killed, and after the proxy was killed | PASS | |
| Mouse, typing, web fonts | PASS | |
| Copy and paste text, both directions, with Ctrl and with Super | PASS | Including accented letters |
| No network | PASS | Canva shows its offline page; `update` says that the server cannot be reached |
| `uninstall`, `uninstall --user-data` | PASS | |
| Interrupted installation, damaged download, resume, rollback, backup and restore | AUTOMATED | |
| Manager and launcher: build, all tests, `install-local.sh` and `uninstall-local.sh` on Debian 13 and Fedora 44 | AUTOMATED | Canva was not started there |
| Arch package | AUTOMATED | Built, tests run |

## With an account

Run with 0.1.1 on CachyOS, Hyprland, NVIDIA RTX 5060. 0.1.2 has the same launcher logic and runtime, but was not run again.

| | Result | |
|---|---|---|
| Sign-in through the browser | PASS | |
| Still signed in after closing Canva, and after stopping Darling | PASS | |
| Opening designs | PASS | 21 of 21; without the runtime fix, Canva hung in 5 of 57 |
| Sign-out, editing and saving, upload, export, images on the clipboard, drag and drop, large designs, several windows | NOT TESTED | |

## Desktops and systems

| | |
|---|---|
| Hyprland, sway | PASS |
| KDE Plasma, GNOME | NOT TESTED |
| X11 | **FAIL** in 0.1.0: blank window in 2 of 6 starts, clicks 24 pixels too low with a window manager. Not run again |
| Ubuntu 26.04 as an installed system with AppArmor | NOT TESTED. The profile is in the package |
| Audio, camera, printing, several screens, HiDPI, notifications of Canva | NOT TESTED |

## Graphics card

**Canva draws with the processor.** This is the default (`gpu = software`), and nothing here claims acceleration.

| | |
|---|---|
| NVIDIA RTX 5060 | FAIL. Canva's graphics process crashes, and Canva goes on without it |
| AMD, Intel | NOT TESTED |

Chromium's newer renderer needs Metal shaders that Darling's compiler cannot translate. The older one crashed,
and the reason was not found. In addition, compositors refuse the GPU buffers that Darling makes. This has to be solved in Darling. Installing LLVM 18, which Darling's Metal asks for, did
not help. To try it on your card: `canva-linux config --gpu auto`, `canva-linux stop`, start, and look at `chrome://gpu` or the log.

## What is missing in Darling

| | Effect |
|---|---|
| Seatbelt profiles are accepted, not enforced | Chromium's sandbox does not protect; see [SECURITY](../SECURITY.md) |
| Metal compiler, sharing of GPU buffers | No acceleration |
| `kern.memorystatus_vm_pressure_level` always says normal | Canva does not free memory when the computer runs short |
| `AXPrefersNonBlinkingTextInsertionIndicator` always says no | None |
| Some passkey classes | Passkeys inside Canva's window; signing in happens in the browser and is not affected |

What the fork added so that Canva runs is listed in its [README](https://github.com/Canva-for-Linux/darling-canva/blob/canva/fork/README.md).

## Performance

Same container, sign-in page, drawn by the processor.

| | |
|---|---|
| Start to the window | 0.9 to 1.5 s, 6 starts |
| Start to the loaded page | 1.7 to 2.0 s, 3 starts |
| Memory of all processes together (PSS) | about 1.2 GB |
| Processor when idle | at most 1% of one core |
| Installing from a downloaded image, with all checks | 2.9 s |
| The proxy | 2.4 MB; its first version, in Python, took 22 MB |

There is no measurement of 0.1.0 in the same place, so no gain is claimed. To repeat them: `time canva-linux install --dmg FILE`; for the
start, compare the time of `canva-linux run` with the line "Application home tab loaded" in the log; for memory, add up `Pss` in
`/proc/*/smaps_rollup` of Canva's and Darling's processes.

## Tests that need an account

Use a design made for this, not one that matters. Before each: `canva-linux stop`, then start Canva. Report the version, the
desktop, the result and how often it was run.

| | Steps | Expected |
|---|---|---|
| Sign in | "Log in through browser", finish in the browser, accept opening the link | Canva shows your home page |
| Session | Close Canva, `canva-linux stop`, start | Still signed in |
| Sign out | Account menu, sign out; stop and start | The sign-in page |
| Edit and save | New design, add text, wait for "saved", close, open it on canva.com | The text is there |
| Upload | Uploads, choose a PNG of 5 MB | It appears and can be placed |
| Export | Share, Download, PDF and PNG | The files open outside Canva |
| Clipboard | Copy an image in a Linux program, paste into the design, and the other way | The image arrives |
| Drag and drop | Drag a PNG from the file manager onto the design | It is uploaded |
| Shortcuts | Ctrl or Super with Z, C, V, D and +; the window manager's own | Each does its task |
| Several windows | Open two designs in tabs; move one to its own window | Both stay usable |
| Large design | 50 pages with images, scroll through for 5 minutes | No crash; note the memory |
| Network | Edit, switch the network off for a minute, on again | It says offline, then saves |
| Update | `canva-linux update` when a new version exists, then `rollback` | Both start, still signed in |
| Crash | `pkill -9 -f MacOS/Canva` during editing, start | Starts; saved work is there |

# Earlier: version 0.1.0

A virtual machine with Ubuntu 24.04, 2 cores, no GPU, no account.

## Application (0.1.0)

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
| Editor, export, upload, drag and drop, clipboard | NOT TESTED | Needed an account |
| Audio, camera, printing, several screens, HiDPI | NOT TESTED | |
| Backup and integrity check of a real prefix | PASS | |
| Canva's own updater | NOT TESTED | It found no newer version; the manager does the updates |

## Sign-in (0.1.0)

All providers use the same path, so there is one result for the path. The providers' pages are in the user's browser and
do not depend on Darling.

| | Result | |
|---|---|---|
| "Log in through browser" opens canva.com in the host's browser | PASS | Wayland and X11; a stand-in for the portal received the link |
| `canva://` link reaches the application's event handler | PASS | Seen with a debugger |
| Links are passed unchanged and never logged | MOCKED, PASS | Automated test; the real log had no trace of them either |
| Complete sign-in: e-mail, sign-up, Google, Apple, Microsoft, single sign-on | NOT TESTED | Needs an account |
| Multi-factor, CAPTCHA, password recovery | NOT TESTED | On canva.com in the browser |
| Session after a restart, sign-out, account switch, expiry | NOT TESTED | Needs an account |
| Passkeys inside the application's window | NOT TESTED | Darling lacks some of the classes; the browser is not affected |
