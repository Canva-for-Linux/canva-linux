# Security

Report a vulnerability through "Report a vulnerability" on the repository's Security tab, not in a public issue.

## What you should know before you sign in

**Web pages are confined by Linux, not by Chromium.** Canva is an Electron application. On macOS, Chromium confines the
processes that handle web content (renderers) with a seatbelt profile. Darling accepts these profiles and does not enforce
them. So this program confines the renderers itself, before their first macOS instruction runs. [What that covers, and what it
does not](#the-sandbox) is below. If it cannot be enforced, Canva does not start.

**What is proven about the download.** Before installing, two things are checked:

- The image comes over HTTPS from `desktop-release.canva.com`, the server that the application's own updater uses, and matches
  the SHA-512 published there. That checksum has no signature of its own, so it protects against damage, not against a server
  that was taken over.
- The application's code signature is valid. Every file is compared with the hashes in it, for all nested frameworks and
  helpers, and it was made with a Developer ID certificate that Apple issued to Canva (team `5HD2ARTBFS`), proven up to Apple's
  root certificate, which is built into the manager.

Not checked: whether Apple has revoked the certificate since, notarisation, and the time of the signature. An application
that Canva did not sign is refused. `install --dmg FILE --allow-unverified-signer` accepts one, and then you vouch for it.

**The manager never sees your password.** You sign in on Canva's page, in Canva's window or in your browser. The manager
passes one thing on: the `canva://` link that the browser returns. It is

- checked to be a valid URL with that scheme, and passed on unchanged;
- given to Canva by bundle identifier, so no other program in the prefix can receive it;
- never written to a log or an error message.

While it is being handed over, the link is an argument of a short-lived process, as for every desktop link handler.
Other users of the same computer can read process arguments unless `/proc` is mounted with `hidepid`.

**The session is in the prefix.** Canva keeps it as it does on macOS, with a key from the keychain that Darling provides
inside the prefix. The prefix is readable by your user only. A backup contains the session, so its file is too.

## The sandbox

`launcher/canva-sandbox.c` takes the place of Darling's program loader. A renderer gives up these things for good; an exec does
not bring them back:

| | Enforced by |
|---|---|
| Reading files, except Canva.app, the macOS system files, the host's libraries and fonts and a few files about the processor and memory | Landlock |
| Writing, creating, renaming or deleting files | Landlock |
| Network connections and sockets of any kind but local datagrams | seccomp, Landlock |
| The session's services: compositor, D-Bus, sound, keyring, ssh agent | seccomp |
| Starting programs and processes; signals to, tracing of and memory of other processes | seccomp |
| Capabilities, setuid programs, user namespaces, mounts, io_uring, BPF, keyrings and every other call that is not on the list | seccomp, `no_new_privs` |
| Mach: task ports of other processes, launchd jobs, looking up system services | darlingserver, which emulates the Mach kernel (`patches/darlingserver-confined.patch`) |

The environment that Canva gets is an allow list too, so tokens of other programs are not in it.

**It is checked, not assumed.** Before every start the program has the loader confine itself and try ten ways out; `diagnose`
shows the result, and what the kernel reports about each running renderer. Kernels before 6.2 or without Landlock, and Darling builds without this
loader, are refused with an explanation. The only way around is `canva-linux config --sandbox off`, which `diagnose` and the
window then report as a failure. `tests/sandbox/run.sh` tries to break out, with a free run beside it to show that each attempt
would work otherwise.

**What it does not do:**

- The graphics process and the network process are not confined to a list of files or calls: they need the graphics driver
  and the network. They only lose capabilities and the way to regain them. Chromium treats both as less exposed than renderers, but a flaw in
  a renderer combined with one in either of them reaches your files. The same is true of the main process, as on macOS.
- A renderer can still learn that a file exists, its size and its times. Landlock does not cover that.
- On kernels whose Landlock is older than version 9, datagram sockets of host services that have a path can be reached; before version 6,
  abstract ones as well. `diagnose` shows the version.
- darlingserver is not a kernel. It was written for compatibility, and its policy for renderers is new and has had no outside review.
- The kernel itself, and flaws in the processor, are outside of this.

## Updates of this program

They come from the releases of this repository over HTTPS and are separate from Canva's.

- A package is installed only if the release's `SHA256SUMS` names it, GitHub's own record of the file agrees, and the package itself
  states the announced name, version and architecture.
- **Releases are not signed yet.** The checksums prove that a file arrived as it was published, not who published it: whoever controls the
  GitHub account could publish another one. The program can check Ed25519 signatures, and accepts nothing unsigned once
  a key is built in (`RELEASE_KEY` in `src/update.rs`, `packaging/sign-release.sh`).
- Only a higher version is installed. Going back is possible only to the version that the last update replaced, and only when you ask.
- Your distribution's package manager installs the package, after polkit has asked for your password. This is also so with
  automatic updates: a way around the password would be one for every other program too.
- The part that runs as root works on its own copy of the package, checks it again, refuses while anybody's Canva runs, and
  puts the earlier version back if the new one does not start. No downloaded script is run by this program; packages contain the
  distribution's usual installation scripts.
- Settings, prefix, session and Canva are not touched.

## What the program does and does not do

- Disk images are read with 7-Zip. They are not mounted, and nothing in them is run during inspection.
- Paths and links that leave the application are refused, as are special files. Setuid bits are dropped.
- Installing and updating are transactions: after an interruption the version before is restored.
- Damaged backups and runtime archives are refused, and nothing is replaced. An archive that you add by hand is not compared with
  anything: compare the SHA-256 that GitHub shows on the Releases page, or use `canva-linux runtime update`, which does.
- Logs are redacted before they are written: cookies, authorization headers, tokens, URL queries and e-mail addresses.
- It uses its own Darling prefix. `~/.darling` is not touched.
- Only installing a package needs root, also when this program updates itself. They change nothing in the kernel, boot loader or Secure Boot.
- It does not change the application, disable TLS checks, or work around CAPTCHA, multi-factor sign-in or licensing.
