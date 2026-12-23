# Releases and updates

How a version of Coroq is numbered, made and published, and what the launcher checks before it installs one. A player
needs none of this: updates are in the launcher, under **Settings › Updates**.

**On this page:** [Versions and channels](#versions-and-channels) · [Making a release](#making-a-release) ·
[The downloads branch](#the-downloads-branch) · [How the launcher updates](#how-the-launcher-updates) ·
[Small updates](#small-updates) · [Repair](#repair)

## Versions and channels

Coroq follows [Semantic Versioning](https://semver.org/). The version lives in `[workspace.package]` of
[`engine/Cargo.toml`](../engine/Cargo.toml) and in [`launcher/Cargo.toml`](../launcher/Cargo.toml); both always carry the
same number. Releases without a suffix go to the stable channel. Pre-releases use `-beta.N` (the beta channel) and
`-test.N` (the testers' channel).

Each published version is a `vX.Y.Z` tag on `main`, with its notes on the
[Releases page](https://git.gtahub.st/InternalEXE/coroq/releases).

## Making a release

1. **Freeze.** Take in what the release holds; from then on, only fixes for it.
2. **Version.** Bump both `Cargo.toml` files and their `Cargo.lock`, move the **Unreleased** entries of
   [CHANGELOG.md](../CHANGELOG.md) under the new version, and write
   [`launcher/RELEASE_NOTES.md`](../launcher/RELEASE_NOTES.md).
3. **Profile.** Record the PGO profile again on the final code and version (crate versions are part of every symbol),
   then commit `engine/pgo/coroq.profdata`: see [`engine/pgo/README.md`](../engine/pgo/README.md).
4. **Build and check.** `bash pgo/build.sh` in `engine\` (its freshness and size gates must pass), the launcher release
   build, every [check](../CONTRIBUTING.md#checks) and every self-test suite.
5. **Package.** Build the portable package with
   [`launcher/scripts/package_windows.py`](../launcher/scripts/package_windows.py), then Coroq Setup and the installer
   with [`launcher/scripts/build_setup.py`](../launcher/scripts/build_setup.py) and
   [`launcher/installer/build_installer.py`](../launcher/installer/build_installer.py). Once a tree is complete,
   `python launcher/scripts/release_tree.py list --tree DIR` writes its `coroq-files.json`: every file, and the SHA-256
   of each but the list itself.
6. **Update files.** Make the files of the [`downloads` branch](#the-downloads-branch) from the tree Coroq Setup was
   built from, the one that holds `CoroqSetup.exe`: an update from a tree without it removes the uninstaller of an
   installed Coroq.
7. **Tag and publish.** Tag the release commit on `main` as `vX.Y.Z`, then publish the forge release with its notes.
   Only the owner's account can create `v*` tags.
8. **Downloads.** Add the files to the `downloads` branch, then link the installer and the portable build from the forge
   release. Until the files are there, launchers that find the release wait quietly and take it at a later check.

## The `downloads` branch

This branch holds the files of the releases and no source code. The launcher reads it to update itself, so it is never
edited by hand: no commit, no pull request. It keeps the files of recent versions only; the notes of every version stay
on the Releases page.

```text
downloads branch
  vX.Y.Z/
    SHA256SUMS.txt
    Coroq-X.Y.Z-update.zip
    CoroqSetup.exe
    Coroq-X.Y.Z-windows-x64.zip
    Coroq-windows-x64.zip
    Coroq-X.Y.Z-from-A.B.C.zip    one for each of the last versions
    coroq-files.json              with at least one of those
```

- **`Coroq-X.Y.Z-update.zip`** holds every file of the release at its path and nothing else: exactly the list of its
  `coroq-files.json`. The two `windows-x64` zips are the same file under other names: the portable build of the release,
  and the portable build under a name that never changes. Git keeps a single copy of the three.
- **`SHA256SUMS.txt`** gives one `<sha256>  <file>` line for each of the other files.
- **`Coroq-X.Y.Z-from-A.B.C.zip`** is a small update: the files of X.Y.Z that A.B.C does not have, or has otherwise, and
  always `coroq-files.json`. Before it is published, it is put back over A.B.C, and the result must be exactly X.Y.Z.
  One that saves less than a tenth of the download is left out.

The small updates and `coroq-files.json` stay on the branch alone: on the release's page, a player could take a small
update for a build. The links that always give the latest release are
`https://git.gtahub.st/InternalEXE/coroq/releases/download/latest/CoroqSetup.exe` and
`https://git.gtahub.st/InternalEXE/coroq/releases/download/latest/Coroq-windows-x64.zip`: every release must have both.

## The copy on GitHub

[github.com/EternalEXE/coroq](https://github.com/EternalEXE/coroq) is a copy of this repository, brought up to date with each publication: `main`,
the version tags, the release notes and the files of the latest releases. Issues and pull requests are welcome in both
places. It differs on three points:

- GitHub refuses files over 100 MB in a repository: `nvngx_dlssnr.dll` is attached to the release instead, and the files
  of the releases are not on a branch.
- The issue forms are in `.github/`, and the links of the README lead to GitHub.
- The commits have other identifiers, for these two reasons.

The forge stays the reference: the versions and the SHA-256 the launcher trusts come from it alone.

## How the launcher updates

Updates are trusted through the forge's own permissions: only the owner's account can push the `downloads` branch and
create `v*` tags. Collaborators with write access can create and edit releases and their assets, so the launcher takes
nothing from a release on trust but its tag: it never follows asset links or release text, and the SHA-256 of an
update comes from the branch alone.

The launcher reads the releases of `InternalEXE/coroq` on `git.gtahub.st` at start, every 10 minutes and when its
window comes back (at most once a minute). What it takes depends on its channel:

- **Stable** asks for `releases/latest` and takes a release tagged `vX.Y.Z` that is not marked as a pre-release.
- **Beta**, or a stable build whose player chose the preview channel, asks for `releases?limit=20` and also takes the
  pre-releases tagged `vX.Y.Z`.
- **Testers** ask for `releases?limit=20` and also take the pre-releases tagged with a suffix, such as `vX.Y.Z-test.N`.

The highest release above the running version wins; a tag that is not exactly `vX.Y.Z` or `vX.Y.Z-word.N` is
ignored. From its version alone the launcher builds the addresses it reads, over HTTPS and with redirects kept on the
forge: `raw/branch/downloads/vX.Y.Z/SHA256SUMS.txt`, which must give exactly one SHA-256 for `Coroq-X.Y.Z-update.zip`,
then the zip itself, beside it or, when the branch does not hold it, at
`releases/download/vX.Y.Z/Coroq-X.Y.Z-update.zip`. The zip is resumed if it was cut and refused over 4 GiB. It must
match that SHA-256, its entries must be exactly the files its `coroq-files.json` lists, each a safe relative path, and
installed programs keep their Authenticode publisher. Anything else is refused and nothing is staged. The launcher
keeps the file list it built from the zip beside the staged files; the version kept for **Go back** is checked against
it.

The second address lets the zip be an attachment of the release instead of a file in git. `SHA256SUMS.txt`,
`coroq-files.json` and `changelog.json` stay on the branch. Launchers up to 1.2.9 read the branch only.

## Small updates

Most files of a release are already installed, and the small update spares their download. The launcher looks for one
when `SHA256SUMS.txt` names both `Coroq-X.Y.Z-from-A.B.C.zip`, A.B.C being the version that runs, and
`coroq-files.json`:

1. It reads `coroq-files.json` from the branch, checks it against `SHA256SUMS.txt`, and has from it the SHA-256 of
   every file of X.Y.Z.
2. Before it downloads anything else, it reads each installed file that has the same SHA-256 in the installed list and
   in the new one. One that is missing or changed ends the matter: the small update would not bring it.
3. It takes the small update from the same two addresses and under the same limits. Each entry must be a file of the
   list and have its SHA-256, and each file of the list that the zip leaves out must be installed with that SHA-256.

What is staged, the file list and the journal are then the same as from the whole update, and the rest of the update does
not know which one was used. A small update that was cut goes on where it stopped. When the server is busy or does not
answer, the check ends there and the launcher says so, as for the whole update; the next one asks for the small update
again, and a second miss leaves it aside. In every other case the launcher takes the whole update, in the same check and
without a word to the player; its log says why, and a small update that was refused is not downloaded again.
`COROQ_SMALL_UPDATES=0` always takes the whole update, as launchers up to 1.3.0 do.

## Repair

**Repair** reads the same addresses, for the version that runs. It compares the installed files with the SHA-256 in
their `coroq-files.json`, or with those the last update recorded, and downloads nothing when they all match. Otherwise
it takes the whole update, never a small one, under the checks above and replaces only the files that differ, among those
the installed list names. A list without SHA-256 shows only missing and empty files, so the zip is then downloaded to
compare the rest.
