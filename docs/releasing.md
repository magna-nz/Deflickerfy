# Making a release

1. Set the version in `Cargo.toml` (the Python package takes it from there), run `cargo check`, add a part to `CHANGELOG.md`, merge.
2. Publish a GitHub Release with the tag `v` and the version, for example `v0.2.0`. `release.yml` builds the programs and the wheels and attaches them.

## PyPI, once

Nothing is sent to PyPI until this is done. No password or token is kept in the repository.

1. Sign in at <https://pypi.org>, open **Publishing** under your account, and add a pending GitHub publisher:
   project `deflickerfy`, owner `magna-nz`, repository `Deflickerfy`, workflow `release.yml`, environment `pypi`.
2. In the repository settings, under **Secrets and variables → Actions → Variables**, add `PYPI` with the value `true`.
3. Publish the next release.

After that, `pip install deflickerfy` works, and the install section of the docs can say so.
