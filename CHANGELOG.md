# Changelog

## 0.1.4

Fixed
- Canva's menu is there from the start. "Electron" stood in its place, without the other menus, until the window was closed and opened again
- No menu bar lies over the top of the desktop any more after Canva's window was closed, or before it opens
- Stopping Canva with "Stop Darling" or `canva-linux stop` is no longer reported as an error

Changed
- New Darling build `darling-canva-20261224-2`, which the menus need. It is in the Ubuntu package; elsewhere it comes with the update of this
  program or with `canva-linux runtime update`

## 0.1.3

Security
- Web pages are confined, which Darling does not do: no access to your files, the network, other processes or the session's services. Enforced
  by the kernel (Landlock, seccomp) and by Darling's server, checked before every start. If it cannot be enforced, Canva does not start
- Canva no longer gets the environment variables of other programs, such as tokens

Graphics
- Canva draws with the graphics card. Tested with an NVIDIA RTX 5060; the crash there came from Darling's shader compilers, which are fixed
- If the graphics process fails, Canva goes on in software, and later starts stay with it until something is updated
- `diagnose` and the window show what Canva really draws with

Updates of this program
- Looks for new versions, downloads and checks them, installs them with your package manager after asking, and returns to the earlier version if the new one does not start
- `canva-linux program check`, `update`, `rollback`, `history`; settings for automatic installation and the interval
- `canva-linux runtime update` gets the Darling build that belongs to this version

Changed
- A new Darling build is needed: `darling-canva-20261224-1`. It is in the Ubuntu package; elsewhere run `canva-linux runtime update`
- The graphics setting is now "auto". An installation from before keeps the "software" that earlier versions wrote. To change it: `canva-linux config --gpu auto`

Fixed
- Canva's process no longer stays behind when a message cannot be shown because the session has no notification service

## 0.1.2

Security
- Proves that Canva signed the application, up to Apple's root certificate, and refuses it otherwise
- Notices every damaged backup or runtime archive. Before, damage in the last bytes went unnoticed
- Very long log lines are cut without leaving part of a credential

Fixed
- **Install Canva** always failed in the Ubuntu package 0.1.1, because newer versions of 7-Zip refuse an option
- The menu entry of the Ubuntu package started Canva without the launcher
- The Ubuntu package brings a desktop portal, without which the browser does not open for signing in
- A download no longer hangs when the network stalls; it resumes
- `stop` waits for a Darling that lost its process file. Before, Canva then did not start, without a word
- Two restores within a second; an interrupted reinstallation; removal with `--user-data` when Darling is missing
- When Canva cannot be started from the menu, a notification says why

Packages
- The launcher is in every package, and the Ubuntu package is built from source, byte for byte the same each time
- The notices of all libraries in the manager
- `uninstall-local.sh`

## 0.1.1 (Ubuntu package)

- A package for Ubuntu 26.04 with the Darling runtime in it
- Canva no longer hangs now and then when a design is opened
- Sign-in links open, and window manager shortcuts work while Canva is full screen
- Starts on Hyprland, where the window closed at once

## 0.1.0

First version. Downloads, verifies, installs and updates Canva; manages Darling builds and the prefix; hands sign-in links
between the browser and the application. Tested with Canva 1.130.1.
