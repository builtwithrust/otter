# Otter: instructions for coding agents

Finds what holds a file, folder or USB drive on Windows 10 and 11, and lets it go. It has a tray icon and an entry in Explorer's right-click menu. One portable exe: settings and data stay next to it.

**This repo stands alone.** This file holds all the rules for it. Rules, boards, scripts and names of any other project
on the same computer don't apply here, and nothing here applies to them.

## This repo is public

Everything pushed is readable by everybody, for good. Before every push:

- **Never in the repo, an issue, a commit message or a release:** real logs, scans or captures of a real network, a client's
  name, passwords, keys, tokens, names of computers, paths of somebody's own folders, or a mention of any other project or
  company of the author.
- **Author and committer** are `builtwithrust <builtwithrust@gmail.com>`, set in this repo's own git config. Check it with
  `git config user.email` before the first commit in a new clone.
- Samples and screenshots use made-up data only.
- A `pre-push` hook in the author's clone refuses other authors and a private list of words. Never go around it
  (`--no-verify`). A refusal is a leak that was stopped: remove it from the commits, not only from the last one.

## Work, issues and releases

- **GitHub is the only place for them:** <https://github.com/builtwithrust/otter>. Issues, planning and releases use what
  GitHub offers. No other board or tracker.
- Every piece of work has an issue. Look for an existing one first. The pull request says `Closes #<n>`.
- **Never commit or push to `main`.** One branch per issue, from the newest `main`: `feature/<n>-<slug>`, or
  `bugfix/<n>-<slug>` for a fix. Push it, open a pull request, squash-merge it on GitHub, delete the branch.
- Never force-push, and never move a tag.
- Commit messages and pull requests have no `Co-Authored-By` or "generated with" lines.
- Every change adds or updates unit tests, and they pass before it reaches `main`. A bug fix starts with a failing test.
- **A release makes itself:** `.github/workflows/build.yml` tests every push and pull request. When `version` in the
  root `Cargo.toml` on `main` has no release yet, it builds `otter-<version>-win-x64.zip`, signs it and publishes
  `v<version>` with the signature and `latest.json`. So raise the version only when a release is wanted (in `Cargo.toml`), and give it a dated section in `CHANGELOG.md`
  in the same commit: that becomes the release text, and without it the build fails. Small features and fixes raise the
  last number.
- Installed copies update themselves from the release (`update/`), and install only a zip signed for this program and
  that exact version. The signing key is the repo secret `UPDATE_SIGNING_KEY`: never in the repo, a log or an artifact.
- Never make a release or a tag by hand.
- Never replace the files of a release that is out: raise the version.

## Rules for the program

- Portable: it writes only next to its exe. No installer, no account, nothing sent anywhere except the update check,
  which asks GitHub for the newest version number.
- About (the button in the top row, and the tray menu) shows the version, the author and this repo. Both come from
  `Cargo.toml`; only those two links open from there.
- Only claim what the code does today, in the README and in the program.
- Say what was tried on a real window and what was not. Passing tests don't show that the window looks right.

## Layout

| Path | What |
| --- | --- |
| `core/` | Models and path rules |
| `engine/` | Finding locks, releasing them, the Explorer menu and startup entries |
| `app/` | The program: Slint window (`ui/app.slint`), tray, About (`src/about.rs`) |
| `update/` | Self-update: finds the newest release, checks its signature, swaps the exe, restarts. No UI in it |
| `scripts/publish-win-x64.ps1` | Builds the release exe into `dist/` |
| `scripts/package.py` | Makes the zip, `latest.json` and the release text in `dist/`; the workflow runs it. Its tests: `scripts/test_package.py` |
| `scripts/signer/` | Only the tool that signs a release zip, with its lockfile; the workflow installs it from there |
| `CHANGELOG.md` | What changed per version; a version's section is the text of its release |

## Build and test

```powershell
cargo test --workspace
python -m unittest discover -s scripts -p "test_*.py"   # the packaging script
cargo run -p otter-app                 # run it. A copy that is installed keeps its tray and menu: set OTTER_TEST_PORT=<port> to run beside it
pwsh ./scripts/publish-win-x64.ps1     # dist/otter.exe
```
