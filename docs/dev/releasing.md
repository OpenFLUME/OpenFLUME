# Releasing

A release is a tag `vX.Y.Z` on `main`. Pushing it runs
[`release.yml`](../../.github/workflows/release.yml), which attaches the CLI
archives, the desktop packages and `SHA256SUMS` to the GitHub release, and
[`python-publish.yml`](../../.github/workflows/python-publish.yml), which
publishes the wheels to PyPI, and
[`site-release.yml`](../../.github/workflows/site-release.yml), which
rebuilds and deploys the documentation site.

## Cut a release

1. Set the version in `Cargo.toml` (`[workspace.package]` and the three
   `[workspace.dependencies]` paths), the date in `CHANGELOG.md`,
   `CITATION.cff` and `.zenodo.json`. Merge to `main`.
2. Dry run: **Actions → Release → Run workflow** on `main`. It builds,
   packages and smoke-tests everything without publishing. Check the job
   summary (signed or unsigned) and download the `desktop-*` artifacts.
3. Tag and push:

   ```bash
   git tag -a vX.Y.Z -m "OpenFLUME X.Y.Z"
   git push origin vX.Y.Z
   ```

4. On the release page, check the assets: four `openflume-X.Y.Z-<target>`
   archives, `OpenFLUME-X.Y.Z-aarch64.dmg`, `OpenFLUME-X.Y.Z-x86_64.dmg`,
   `OpenFLUME-X.Y.Z-x86_64.msi`, `openflume_X.Y.Z_amd64.deb`,
   `OpenFLUME-X.Y.Z-x86_64.AppImage`, the same five packages without the
   version in their names (`OpenFLUME-aarch64.dmg`, `openflume_amd64.deb`, …)
   and `SHA256SUMS`. The unversioned names make
   `releases/latest/download/<name>` a permanent link; the docs site's
   download button uses them once the GitHub API lists them.

5. Check that the **Build and deploy site** run of
   [OpenFLUME/openflume.github.io](https://github.com/OpenFLUME/openflume.github.io/actions/workflows/deploy.yml)
   that the tag started has passed, and that https://openflume.github.io/
   shows the release's documentation.

`retry-dropped.yml` reruns a job GitHub dropped for want of a macOS runner.

## Documentation site

The deploy workflow of the repository OpenFLUME/openflume.github.io builds
https://openflume.github.io/ from `site/` and `docs/` of `main` here with
VitePress and publishes it with GitHub Pages. It runs hourly and on demand.
A release tag starts it through `site-release.yml`, which needs one
repository secret, `SITE_DEPLOY_TOKEN`:

1. On GitHub, open **Settings → Developer settings → Personal access tokens
   → Fine-grained tokens → Generate new token**.
2. Set **Resource owner** to **OpenFLUME**, **Repository access** to **Only
   select repositories** with `OpenFLUME/openflume.github.io`, and under
   **Repository permissions** give **Actions** **Read and write**. An
   organization that reviews fine-grained tokens must approve it.
3. Add the token to this repository under **Settings → Secrets and variables
   → Actions → New repository secret** as `SITE_DEPLOY_TOKEN`.

Without the secret, `site-release.yml` fails with a message naming it, and
the hourly build publishes the release's documentation within the hour.
**Actions → Docs site on release → Run workflow** starts a deploy by hand.
The editor demo at https://openflume.github.io/OpenFLUME/ is `deploy.yml`
here, which deploys after CI passes on `main`.

## Desktop packages

[cargo-packager](https://github.com/crabnebula-dev/cargo-packager) builds
them from `[package.metadata.packager]` in `crates/app/Cargo.toml`. Its
version is `CARGO_PACKAGER_VERSION` in `release.yml`. Each package holds the
editor (`openflume-app`) and the CLI (`openflume`):

| Package | The CLI |
| --- | --- |
| `OpenFLUME.app` in a `.dmg`, one per architecture | `Contents/MacOS/openflume`; **Install command-line tool** links `/usr/local/bin/openflume` to it |
| `.msi` (WiX) | next to the editor in `Program Files\OpenFLUME`, which the installer adds to the user's PATH |
| `.deb` | `/usr/bin/openflume` |
| AppImage | inside the image only |

All three register `.fn` files. On macOS, `packaging/macos/Info.plist`
declares the type (UTI `io.github.openflume.model`, plain text), and the
Finder hands the files over as an Apple Event, which
`crates/macos-open` receives (AGENTS.md, "The one unsafe crate").

To build the macOS package locally:

```bash
cargo install cargo-packager --locked --version 0.11.8
cargo build --release --locked -p openflume-app -p openflume-cli --target aarch64-apple-darwin
cargo packager --release --target aarch64-apple-darwin --packages openflume-app \
  --formats dmg --out-dir "$PWD/target/packages"
```

The icons in `crates/app/packaging/icons` and `crates/app/assets/icon-256.png`
come from `uv run tools/render-app-icon.py`.

## Apple signing secrets

Without these six repository secrets, the macOS app is signed ad hoc, and
users must allow it once in **System Settings → Privacy & Security**. With
them, `release.yml` signs both binaries with the hardened runtime, notarizes
and staples the app and the disk image. The app needs no entitlements.

You need a paid Apple Developer Program membership, as Account Holder or as
an Admin allowed to create Developer ID certificates.

1. **The certificate.** In Xcode, open **Settings → Accounts**, select your
   team, click **Manage Certificates**, then **+ → Developer ID
   Application**. Xcode puts it in your login keychain.
2. **`APPLE_CERTIFICATE` and `APPLE_CERTIFICATE_PASSWORD`.** In Keychain
   Access, open **login → My Certificates**, right-click **Developer ID
   Application: <name> (<team>)** and choose **Export**. Save it as a `.p12`
   with a new password: that password is `APPLE_CERTIFICATE_PASSWORD`. Then
   `base64 -i Certificates.p12 | pbcopy` copies the value of
   `APPLE_CERTIFICATE`. Delete the `.p12` afterwards.
3. **`APPLE_API_KEY`, `APPLE_API_KEY_ID` and `APPLE_API_ISSUER`.** In
   [App Store Connect](https://appstoreconnect.apple.com), open **Users and
   Access → Integrations → App Store Connect API → Team Keys** and generate a
   key with the **Developer** role. Download `AuthKey_<id>.p8`; Apple offers
   it only once. `pbcopy < AuthKey_<id>.p8` copies the value of
   `APPLE_API_KEY`. The key's **Key ID** is `APPLE_API_KEY_ID`, and the
   **Issuer ID** above the table is `APPLE_API_ISSUER`.
4. **`APPLE_TEAM_ID`.** The 10-character **Team ID** under **Membership
   details** at [developer.apple.com/account](https://developer.apple.com/account).
   The workflow refuses a certificate of another team.

Add each one on GitHub under **Settings → Secrets and variables → Actions →
New repository secret**, with the name exactly as above. The next run of the
Release workflow signs; its job summary says "signed" or "unsigned" for each
disk image.

The workflow imports the certificate into a temporary keychain, which it
deletes at the end of the job. It writes the certificate's SHA-1 into
`signing-identity` of `[package.metadata.packager.macos]` (`"-"`, ad hoc, in
the repository), and passes the API key to cargo-packager, which names the
key ID `APPLE_API_KEY` and the key file `APPLE_API_KEY_PATH`.

## Windows signing

The Windows packages are unsigned, so SmartScreen warns on the first start.
`release.yml` and `[package.metadata.packager.windows]` mark where Azure
Trusted Signing goes: a login step, and a `sign-command` with which
cargo-packager signs both executables and the installer.
