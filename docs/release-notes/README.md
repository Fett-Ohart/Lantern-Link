# Release notes

One file per release, named after its tag, for example `v0.2.0-early.md`
for version 0.2.0 in app/Cargo.toml. The first line is the release's title
(`# Lantern Link 0.2.0 (early test)`); the rest is the description shown
on the Releases page.

When a commit is pushed to the branch `release`,
`.github/workflows/release.yml` builds the downloads and makes a draft
release with these notes. The project owner publishes the draft. See the
top of that file for the steps.

The Windows app has its own: a file named after its tag, for example
`windows-v0.2.0-early.md` for version 0.2.0 in
crates/lantern-link-windows/Cargo.toml, the branch `windows-release` and
`.github/workflows/release-windows.yml`. The .exe's SHA-256 is added to the
end of the notes by itself.
