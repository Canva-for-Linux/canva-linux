# Troubleshooting

`canva-linux diagnose` lists what is missing. `canva-linux diagnose --json` gives a report without credentials that can be
attached to an issue. The log of each start is in `~/.local/state/canva-linux/logs`.

**"Darling is not installed"** Get the build that belongs to this program: `canva-linux runtime update`.

**"Canva was not started, because its web pages could not be confined"** The reason is in the message:

- *this Darling build cannot confine web pages*: it is older than this program. `canva-linux runtime update` gets the right one.
- *Landlock (Linux 6.2 or later, enabled at boot)*: update the kernel, or add `landlock` to its `lsm=` parameter; `cat /sys/kernel/security/lsm` shows what is on.

`canva-linux config --sandbox off` starts Canva without. Then a flaw in Chromium is enough for a web page to reach your files.

**"this Darling is too old"** `darling status --json` is needed, which exists since late 2026.

**"Something went wrong" after "Log in through browser"** Darling is not our fork, or no desktop portal runs
(`xdg-desktop-portal` with a backend for your desktop).

**A page "couldn't be loaded" with ERR_CERT_AUTHORITY_INVALID** Something between you and Canva replaces certificates, such
as a company proxy or a virus scanner. If you trust it, add its certificate in the prefix:
`DPREFIX=~/.local/share/canva-linux/prefix DARLING_ROOTLESS=1 ~/.local/share/canva-linux/runtimes/current/bin/darling shell security add-trusted-cert -d -r trustRoot -k /Library/Keychains/System.keychain /Volumes/SystemRoot/path/to/ca.pem`

**"Darling cannot start a container"** Darling needs its setuid launcher (its packages install it) or user namespaces.
Check `sysctl kernel.unprivileged_userns_clone`, and `kernel.apparmor_restrict_unprivileged_userns` where AppArmor is used.

**"darlingserver … is still running"** `canva-linux stop`. If that names a process that does not end, end it with `kill` and the
number shown.

**"it is not proven to come from Canva"** Do not install the file. Download it again with **Install Canva**.

**"Canva's Darling container is running"** Quit Canva, then `canva-linux stop`.

**The window stays empty** On X11 this happens now and then; close Canva and start it again, or use a Wayland session.
Else try `canva-linux config --gpu software`, stop Darling and start again. If it helps, the
graphics path is at fault; put the log and your driver version in the report.

**Canva draws in software although there is a graphics card** `canva-linux diagnose` gives the reason. After three crashes of the graphics process the
program stays with software until the driver, Canva or the program itself is updated. To try again now: `canva-linux config --gpu auto`, then restart Canva.
If software is the choice "in the settings" and you did not make it: versions before 0.1.3 made it for everyone. The same command changes it.

**Another display backend** `canva-linux config --display x11`, then `canva-linux stop`. The container keeps the
environment it was started with, so the change needs a restart of it.

**The browser signs in but Canva does not notice** Run `xdg-mime query default x-scheme-handler/canva`. It should name
`io.github.canva_for_linux.Canva.desktop`. If not:
`xdg-mime default io.github.canva_for_linux.Canva.desktop x-scheme-handler/canva`.

**A missing macOS function** `canva-linux config --collect-missing-symbols true` has Darling list all of them in
`/private/tmp/canva-missing-symbols.tsv` inside the prefix during the next start. Turn it off afterwards.

**An update made it worse** `canva-linux rollback` for Canva, `canva-linux program rollback` for this program, `canva-linux runtime rollback` for
Darling.

**This program does not update itself** `canva-linux program check` says why, and `canva-linux program history` shows what happened before. If the system cannot ask
for your password, because no polkit agent runs in your desktop, use a terminal: `canva-linux program update`.
A version that failed, or that you went back from, is not installed by itself again.
