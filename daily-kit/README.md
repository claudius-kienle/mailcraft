# Daily kit: MailCraft with CalDAV/CardDAV writing (personal build)

This branch (`daily`) of this fork is upstream `main` with these merged in (see `branches.txt`):

| Part | Source |
|---|---|
| CalDAV writes: create, edit, delete events on a calendar server | upstream PR #1955 (inside #2442) |
| Recurring series on calendar servers | upstream PR #2442 |
| One day / "this and following" of a CalDAV series | branch `feat/dav-series-one-day` (upstream PR #2713) |
| Spelling with the installed Hunspell dictionaries (`hunspell-de-de`…) | branch `daily-spelling` (upstream PR #2524) |
| This kit | branch `daily-kit` |

Linux only (it installs a menu entry and a launcher under `~/.local`).

## Install on another PC (humans and agents)

Needs `git` and [pixi](https://pixi.sh) (pixi brings Rust and the libraries).

```sh
git clone -b daily https://github.com/claudius-kienle/mailcraft.git ~/src/mailcraft-daily
~/src/mailcraft-daily/daily-kit/install.sh
```

`install.sh` builds the checked-out `daily` branch in release mode, copies the program to
`~/.local/opt/mailcraft-daily`, writes the launcher `~/.local/bin/mailcraft-daily` (which sets
`MAILCRAFT_DAV=1`, needed for calendar and address-book servers) and the menu entry
"MailCraft (daily)". Start it from the menu; close a running copy first.

To get a newer `daily` later: `git -C ~/src/mailcraft-daily pull --ff-only` (the branch is
rebuilt from scratch, so if that refuses: `git fetch && git reset --hard origin/daily`), then
run `install.sh` again.

## Rebuild `daily` from current upstream main (maintainer of this fork)

`daily-kit/update.sh` makes `daily` again: upstream `main`, then each line of `branches.txt`
merged in order (`pr:<n>` is an upstream pull request, anything else a branch of this fork).
It stops without installing on a conflict or a failing test, then builds and installs. Push the
result with `git push -f fork daily`. Drop a line from `branches.txt` once that part is in main.

Notes:
- Settings and mail live in `~/.config/mailcraft/`, shared with any other MailCraft build.
- A new calendar made on the server shows up in MailCraft within about an hour.
