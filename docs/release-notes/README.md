# Release notes

One file per release, named after its tag, for example
`windows-v0.2.0-early.md` for version 0.2.0 in
crates/lantern-link-windows/Cargo.toml. The first line is the release's
title (`# Lantern Link for Windows 0.2.0 (early test)`); the rest is the
description shown on the Releases page. The .exe's SHA-256 is added to the
end by itself.

When a commit is pushed to the branch `windows-release`,
`.github/workflows/release-windows.yml` builds the .exe and makes a draft
release with these notes. The project owner publishes the draft. See the
top of that file for the steps.
