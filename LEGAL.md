# Legal notes

Written by the project's maintainer, not by a lawyer. This is not legal advice and certifies nothing. The section
"Open questions" lists what a professional would have to answer.

## Independence and trademarks

Canva for Linux is an independent, unofficial project. It is not made, endorsed, sponsored or supported by Canva Pty Ltd or
Apple Inc. "Canva" is a trademark of its owner; "macOS", "Mac" and "Apple" are trademarks of Apple Inc. The names are used
only to say which application the program runs. The project has an icon of its own; Canva's icon is taken from the user's own
copy of the application, on the user's computer.

## What is distributed, and what is not

| | Distributed by this project |
|---|---|
| The manager and the launcher (this repository) | Yes, source and packages |
| A build of our Darling fork | Yes, inside the Ubuntu package and as an archive |
| Canva: application, installer image, icon, fonts, templates, any other asset | **No** |
| macOS or any file taken from it | **No** |

A check in CI refuses disk images, application bundles and icons of either kind in the repository. The disk images in
`tests/fixtures` are made by the project and contain only stand-ins.

## Download and update policy

- Canva is downloaded by the user's computer, when the user asks for it, from `desktop-release.canva.com`. This is the server
  that the application's own updater uses. There is no mirror.
- The application is not changed. Updates come from the same server; the replaced version stays on the computer for a rollback.
- The program does not work around sign-in, subscriptions, licensing, DRM, CAPTCHA or any other protection, and changes that
  would do so are not accepted. What needs a paid plan on a Mac needs one here.
- Use of Canva is subject to the agreement between the user and Canva. This project cannot grant any right to it.

## Licenses

| Component | License | Notes |
|---|---|---|
| Manager, launcher, scripts | GPL-3.0-or-later | [LICENSE](LICENSE) |
| Rust libraries linked into the manager | Permissive: MIT, Apache-2.0, BSD, ISC, Zlib, Unicode and others in [deny.toml](deny.toml) | The packages contain all notices (`third-party-licenses`), made by `packaging/third-party-licenses.py`. CI refuses other licenses |
| GTK 4, libadwaita, GLib, Pango | LGPL-2.1-or-later | Linked dynamically, from the distribution |
| 7-Zip, xdg-utils | LGPL and others; MIT | Separate programs from the distribution |
| Darling | GPL-3.0 | [Source of the fork](https://github.com/Canva-for-Linux/darling-canva), branch `canva` |
| Parts of Darling that come from Apple's open source releases | APSL-2.0 and others | Notices are in the source files and submodules |
| Shader compiler (mslc) and Metal layer (indium) in the runtime, with our patches | MIT; ISC | `share/doc/canva-linux-runtime` in the runtime |
| LLVM 18 in the runtime | Apache-2.0 with LLVM exceptions | Unchanged binary of Ubuntu 24.04, except for its search path; notices as above |
| libedit, libbsd, libmd, libffi in the runtime | BSD, ISC, MIT | The same |
| Interface sounds, symbols, substitute for Helvetica Neue in the runtime | Each with its license next to it | `usr/share/licenses` and `AppKit.framework` in the runtime |

### GPL obligations of a release

Whoever passes on a package has to offer the matching source.

- The manager: the tag of the release in this repository.
- The runtime `darling-canva-20261224-2`: commit `be6d4b19a` of the fork with its submodules and the changes in `fork/patches`,
  and what `packaging/runtime/build.sh` replaces in it: its commits are named there, and its changes are in [patches](patches).
- Keep these repositories, tags and submodule commits available for as long as the packages are offered.

## Open questions

1. **Canva's terms.** Canva's site refused the automated request with which its Terms of Use were to be read for this document,
   so they were **not reviewed**. To be checked: whether they allow the desktop application on a system it was not made for,
   whether they restrict other ways of installing it, and what they say about its name. Users should read them too.
2. **Name.** "Canva for Linux" contains a trademark. Describing what a program is for is often allowed, but the
   name of a project can be judged differently from a sentence. A name such as "… for Canva" may carry less risk.
3. **APSL-2.0 and GPL-3.0 in one build.** The Free Software Foundation regards the APSL as incompatible with the GPL. Darling has
   distributed the combination for years; we distribute a build of it and depend on the same reasoning.
4. **Interfaces.** Darling implements Apple's interfaces independently. How far interfaces are protected differs between countries.
5. **Compatibility work.** The European Software Directive (2009/24/EC, articles 5 and 6) allows some study of a program for
   interoperability, under conditions. Other countries have other rules.
6. **Apple's license terms** cover macOS and Apple's SDKs. None of them is included or needed to run the program.

## Something is wrong?

If you hold rights in something you find here, open an issue in this repository. It will be looked at first.
