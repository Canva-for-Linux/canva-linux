# Troubleshooting

`canva-linux diagnose` lists what is missing. `canva-linux diagnose --json` gives a report without credentials that can be
attached to an issue. The log of each start is in `~/.local/state/canva-linux/logs`.

**"Darling is not installed"** Install Darling, or add a build: `canva-linux runtime add darling.tar.xz --name nightly`.

**"this Darling is too old"** `darling status --json` is needed, which exists since late 2026.

**"Darling cannot start a container"** Darling needs its setuid launcher (its packages install it) or user namespaces.
Check `sysctl kernel.unprivileged_userns_clone`, and `kernel.apparmor_restrict_unprivileged_userns` where AppArmor is used.

**"Canva's Darling container is running"** Quit Canva, then `canva-linux stop`.

**The window stays empty** Try `canva-linux config --gpu software`, stop Darling and start again. If it helps, the
graphics path is at fault; put the log and your driver version in the report.

**Another display backend** `canva-linux config --display x11`, then `canva-linux stop`. The container keeps the
environment it was started with, so the change needs a restart of it.

**The browser signs in but Canva does not notice** Run `xdg-mime query default x-scheme-handler/canva`. It should name
`io.github.canva_for_linux.Canva.desktop`. If not:
`xdg-mime default io.github.canva_for_linux.Canva.desktop x-scheme-handler/canva`.

**A missing macOS function** `canva-linux config --collect-missing-symbols true` has Darling list all of them in
`/private/tmp/canva-missing-symbols.tsv` inside the prefix during the next start. Turn it off afterwards.

**An update made it worse** `canva-linux rollback` for Canva, `canva-linux runtime rollback` for Darling.
