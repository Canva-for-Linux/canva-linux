# Contributing

1. Open an issue before large changes.
2. [Build and test](docs/BUILDING.md). These have to pass:

   ```sh
   cargo fmt --check
   cargo clippy --all-targets -- -D warnings
   cargo clippy --no-default-features -- -D warnings
   cargo test
   tests/launcher.py
   ```
3. A fixed bug gets a test that fails without the fix.

## Rules

- Nothing of Canva's or Apple's goes into the repository, issues or logs: no images, bundles, icons, fonts or decompiled code.
- Nothing that works around sign-in, subscriptions, licensing, DRM or CAPTCHA.
- Canva is not modified, and TLS and signature checks are not weakened.
- In Darling, a missing function is either implemented or reported as missing. It must not claim a success that did not happen.
- "Works" in [COMPATIBILITY](docs/COMPATIBILITY.md) needs a test that was run: say with what version, on what system, how often.
- A performance change comes with a measurement before and after.
- New dependencies need a reason and a license that [deny.toml](deny.toml) allows.

Remove links, names and designs that are yours before attaching a log. `canva-linux diagnose --json` is made for issues.
Security problems: see [SECURITY](SECURITY.md). Contributions are under GPL-3.0-or-later.
