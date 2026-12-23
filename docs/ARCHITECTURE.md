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
| `feed` | Reads Canva's release list, downloads the image with resume, checks its SHA-512, decides on updates |
| `dmg` | Checks the UDIF trailer and checksum, unpacks the one application, refuses unsafe paths and links |
| `codesign` | Compares every sealed file, page and nested bundle with the code signature |
| `bundle` | Reads Info.plist, architectures, linked system libraries, Electron version |
| `installer` | Install, update, roll back, repair, uninstall, as transactions with a journal |
| `runtime` | Finds, adds, switches and rolls back Darling builds; `darling status --json` |
| `prefix` | Backup and restore |
| `launcher` | Starts Canva with a redacted log; hands links and files to it |
| `desktop` | Menu entry, icon from the user's own copy, `canva://` handler, file types |
| `deeplink`, `redact` | Link validation; removal of credentials from text |
| `diagnostics`, `host` | Checks, hardware, classification of the first failure in a log |

## Decisions

**Updates need no background service.** The manager looks for one at most once a day, when its window opens or after Canva
was closed. Only a higher version is installed, and the replaced one stays available for `rollback`.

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

From the application's own code, version 1.130.1:

1. Signing in with e-mail and similar flows happen in the application's window, which shows canva.com.
2. For flows that need the system browser the page calls the application's `ExternalBrowserAuthService`. The application
   opens a canva.com address in the default browser and waits up to ten minutes.
3. The browser ends at `canva://sso-request…` or `canva://oauth-request…`. macOS delivers this as an `open-url` event.

Step 2 leaves Darling through the desktop portal of the host, which Darling implements for http, https and mailto links.
Step 3 comes back through the menu entry's `x-scheme-handler/canva`. Which providers use the browser is decided by
Canva's servers, so it cannot be read from the application.
