# Changelog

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
