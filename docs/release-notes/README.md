# Release notes

One file per release, named after its tag, for example `v0.2.0-early.md`.
The first line is the release's title (`# Lantern Link 0.2.0 (early test)`);
the rest is the description shown on the Releases page.

When a tag `v...` is pushed, `.github/workflows/release.yml` builds the
downloads and makes a draft release with these notes. The project owner
publishes the draft. See the top of that file for the steps.
