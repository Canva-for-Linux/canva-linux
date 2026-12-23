# Security

Report a vulnerability through "Report a vulnerability" on the repository's Security tab, not in a public issue.

## What you should know before you sign in

**Chromium's own sandbox does not protect you here.** Canva is an Electron application. On macOS, Chromium confines the
processes that handle web content with a seatbelt profile. Darling accepts these profiles and does not enforce them
(`sandbox_init` in `src/sandbox/sandbox.c` of Darling says so). A flaw in Chromium that is contained on macOS would run
with your user's permissions here. Your home directory is also visible inside Darling, under `/Volumes/SystemRoot`.

**The signature check has a limit.** Before installing, every file is compared with the hashes in the application's code
signature, for all nested frameworks and helpers. That proves that the bundle is intact. The certificate chain is not
checked, so it does not prove that Canva signed it; the team shown is what the signature claims. The proof of origin is another one:
the image is downloaded over HTTPS from `desktop-release.canva.com`, the server that the application's own updater uses,
and must match the SHA-512 published there. With `install --dmg` you vouch for the file yourself.

**The manager never sees your password.** You sign in on Canva's page, in Canva's window or in your browser. The manager
passes one thing on: the `canva://` link that the browser returns. It is

- checked to be a valid URL with that scheme, and passed on unchanged;
- given to Canva by bundle identifier, so no other program in the prefix can receive it;
- never written to a log or an error message.

While it is being handed over, the link is an argument of a short-lived process, as for every desktop link handler.
Other users of the same computer can read process arguments unless `/proc` is mounted with `hidepid`.

**The session is in the prefix.** Canva keeps it as it does on macOS, with a key from the keychain that Darling provides
inside the prefix. The prefix is readable by your user only. A backup contains the session, so its file is too.

## What the program does and does not do

- Disk images are read with 7-Zip. They are not mounted, and nothing in them is run during inspection.
- Paths and links that leave the application are refused, as are special files. Setuid bits are dropped.
- Logs are redacted before they are written: cookies, authorization headers, tokens, URL queries and e-mail addresses.
- It uses its own Darling prefix. `~/.darling` is not touched.
- It never asks for root, and changes nothing in the kernel, boot loader or Secure Boot.
- It does not change the application, disable TLS checks, or work around CAPTCHA, multi-factor sign-in or licensing.
