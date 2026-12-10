# Licensing and credits tooling

How XynOS credits Nix, NixOS and every open-source project it ships. The human-readable summary is
[`CREDITS.md`](../CREDITS.md); the policy is [docs/09](../docs/09-security-licensing.md).

## What ships in every image

The `xyn.credits` module (`modules/base/credits.nix`) installs these read-only files:

| Path | Format | Contents |
|---|---|---|
| `/etc/xynos/credits/CREDITS.md` | Markdown | `CREDITS.md` from this repo |
| `/etc/xynos/credits/LICENSE` | text | XynOS's own licence (AGPL-3.0-or-later) |
| `/etc/xynos/credits/THIRD-PARTY-RUST.md` | Markdown | every third-party Rust crate in the XynOS binaries, grouped by licence, with licence texts |
| `/etc/xynos/credits/system-packages.json` | JSON | every package in `environment.systemPackages` plus the kernel |

`system-packages.json` is an array sorted by `name`, one object per package:

```json
{ "name": "pipewire", "version": "1.6.11", "licenses": ["MIT"], "homepage": "https://pipewire.org/" }
```

`licenses` holds SPDX ids where nixpkgs has one, otherwise nixpkgs' short name; a compound
licence is one SPDX expression string such as `"ISC AND BSD-2-Clause"`. It may be empty when
nixpkgs records no licence. `homepage` may be `null`. An About XynOS view should read these files
rather than hard-code a list; the interface work owns how they are shown.

## Rust crate notices

`nix build .#third-party-notices` runs [cargo-about](https://github.com/EmbarkStudios/cargo-about)
offline on `Cargo.lock` with `about.toml` and the `about.hbs` template. Only x86_64 Linux,
non-dev dependencies count, since those are what ship. Crates published without their licence file
get only the generic licence text from cargo-about, so `rust.nix` appends their upstream copyright
notices (`extraNotices`, fetched from a pinned commit by hash).

The same derivation is the `rust-notices` check in `scripts/check` and CI. It fails when a crate
uses a licence that `about.toml` doesn't accept. When that happens, review the licence against
docs/09 (compatibility with AGPL-3.0-or-later distribution) before adding it to `accepted`;
never accept a licence just to turn CI green.

## Full image SBOM

`scripts/sbom [host]` builds a host's system closure and runs
[sbomnix](https://github.com/tiiuae/sbomnix) on it, writing SPDX and CycloneDX JSON, a CSV and a
licence tally to `result-sbom/` (git-ignored). It covers every runtime store path, libraries
included, with licences from nixpkgs `meta.license`. It downloads several GB the first time, so it
is not in CI; run it before a release and publish the output with the release. It refuses the
live ISO host (`xyn-iso`): the ISO builder copies boot binaries such as rEFInd and Memtest86+
outside the system closure, and an ISO SBOM must list them too before an ISO is published.
