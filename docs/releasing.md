# Making a release

1. Set the version in `Cargo.toml` (the Python package takes it from there) and for the engine in `cli/Cargo.toml`, run `cargo check`, add a part to `CHANGELOG.md`, merge.
2. Publish a GitHub Release with the tag `v` and the version, for example `v1.1.0`. `release.yml` builds the programs and the wheels and attaches them.

## PyPI, once

Nothing is sent to PyPI until this is done. No password or token is kept in the repository.

1. Sign in at <https://pypi.org>, open **Publishing** under your account, and add a pending GitHub publisher:
   project `deflickerfy`, owner `magna-nz`, repository `Deflickerfy`, workflow `release.yml`, environment `pypi`.
2. In the repository settings, add the environment `pypi`, limited to tags `v*`. Under **Secrets and variables → Actions → Variables**, add `PYPI` with the value `true`.
3. Publish the next release, or run the release workflow of the last one again.

After that, every release goes to PyPI by itself. A version that is on PyPI can not be replaced, only followed by a new one.
