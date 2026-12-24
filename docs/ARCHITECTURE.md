# Architecture

The manager is a native Linux program (Rust, GTK 4, libadwaita). Canva itself stays a macOS program: Darling loads its
Mach-O executable and provides the macOS libraries it uses. Nothing is converted.

```
desktop-release.canva.com ──► feed ──► dmg ──► codesign, bundle ──► installer ──► prefix/Applications/Canva.app
                                                              │
menu entry, canva:// link ──► canva-linux run ──► darling shell ──► Darling ──► Canva (Electron)
```

| Module | Task |
|---|---|
| `feed` | Reads Canva's release list, decides on updates of Canva |
| `update` | Updates of this program: GitHub releases, package checks, history, rollback, and the part that runs as root |
| `download` | HTTPS downloads with resume and checksum, for both |
| `dmg` | Checks the UDIF trailer and checksum, unpacks the one application, refuses unsafe paths and links |
| `codesign` | Compares every sealed file, page and nested bundle with the code signature |
| `origin` | Checks the certificate chain of the signature up to Apple's root |
| `bundle` | Reads Info.plist, architectures, linked system libraries, Electron version |
| `installer` | Install, update, roll back, repair, uninstall, as transactions with a journal |
| `runtime` | Finds, adds, switches and rolls back Darling builds; `darling status --json` |
| `prefix` | Backup and restore |
| `launcher` | Starts Canva with a redacted log; hands links and files to it |
| `desktop` | Menu entry, icon from the user's own copy, `canva://` handler, file types |
| `deeplink`, `redact` | Link validation; removal of credentials from text |
| `sandbox` | Checks before a start that web pages can be confined, and on the running processes that they are |
| `graphics` | Chooses between graphics card and software, remembers failures, measures what is in use |
| `diagnostics`, `host` | Checks, hardware, classification of the first failure in a log |

The program `canva-linux` in `PATH` is the [launcher](../launcher/canva-launcher.c), written in C. It starts one small proxy for each
session and then the manager. The proxy hides two Wayland interfaces from Darling (GPU buffers that compositors refuse, and
the one that takes shortcuts from the window manager) and signs in to the D-Bus session bus with the real user number.

## Confining web pages

```
darlingserver ◄── Mach calls, refused for confined processes ──┐
Darling's exec ──► mldr (launcher/canva-sandbox.c) ──► mldr.real ──► Canva Helper (Renderer)
                   no_new_privs, Landlock, seccomp
```

Darling starts every macOS program through the Linux program `mldr`. Our wrapper has its name, looks at the program and its
arguments, and restricts a renderer before the real loader runs, so nothing of Chromium has to cooperate. Mach messages do not pass the kernel's filters one by one,
since all of them go to darlingserver. Therefore darlingserver knows confined processes by their extra system call filter, which it reads from
`/proc`, and has a short list of calls for them.

## Drawing

```
Chromium ──► Skia Graphite, ANGLE ──► Metal of Darling ──► mslc, iridium: shaders to SPIR-V ──► Vulkan driver of the host
```

`graphics` starts Canva with the graphics card if the Darling build can use one and there is one. Chromium replaces a graphics process that
crashes, and draws in software after the third crash. The manager then notes the card, driver, Darling and Canva versions, and starts in software
until one of them changes. A window that would stay white, because part of the card's driver is missing, is noticed by a message of Darling; Canva is then restarted at once. What `diagnose` reports as the graphics in use comes from the kernel: the device files that the process has open and the
driver that it has loaded.

## The menu

`launcher/menus.c` is a small macOS library in the runtime that the manager has loaded into Canva's main process. It replaces three methods of Darling's
AppKit in memory: the menu in the window is drawn again when Canva replaces it, has the application's name, and moves to the top of the screen only
while there is a window. Canva's files are not changed, and the processes for web pages do not load it.

Closing Canva's window does not end Canva, as on macOS. "Show Canva" or the menu entry opens a new window, and "Stop Darling" ends it.

## Decisions

**Updates need no background service.** The manager looks for a new Canva at most once a day, when its window opens or after Canva
was closed. Only a higher version is installed, and the replaced one stays available for `rollback`.

**This program is updated by the package manager.** It was installed as a package, and files that the package manager does not know of would
break the next one. While Canva or the window is open, a thread looks for a release at the chosen interval, downloads it and says so. It is installed when Canva is
closed. The package in use is fetched before, for the way back, and a journal tells after an interruption how it ended. The Darling build that belongs to
the release comes along where it is not in the package.

**A prefix of its own**, `~/.local/share/canva-linux/prefix`. It is an overlay over Darling's system image, and Darling's
documentation says that host-side changes to it are unreliable while a container runs. So every operation that changes it
first requires the container to be stopped.

**The application is moved into place, not unpacked there.** It is unpacked and verified next to the prefix, then the old
version is renamed away and the new one renamed in. A journal is written first. If the program dies in between, the next
install, repair or rollback restores the old version.

**It must be in /Applications.** From any other place Canva asks to move itself there.

**Links go through the guest's `open -b com.canva.CanvaDesktop`.** This gives the application the same Apple event as on
macOS. `darling shell` is used and not `darling open`, whose current versions take a link for a missing file; the fork
fixes that.

**No secret storage in the manager**, because it holds no secrets.

## How Canva signs in

Observed with version 1.130.1:

1. The window shows "Log in through browser". There is no form in the application: e-mail, Google, Apple, Microsoft,
   sign-up, password recovery and multi-factor checks all happen on canva.com in the user's own browser.
2. The application opens `https://www.canva.com/…/login/transfer` with a PKCE challenge. The link leaves Darling through
   the host's desktop portal (`org.freedesktop.portal.OpenURI`).
3. The browser ends at a `canva://` link. The menu entry handles this scheme, and the manager hands the link to the
   application with the guest's `open`, which macOS programs receive as a `GetURL` Apple event.
4. The application exchanges the code, using the PKCE secret that never left it.

Step 2 needs our Darling fork: other versions say that no application opens web links, and Electron then does not try.
