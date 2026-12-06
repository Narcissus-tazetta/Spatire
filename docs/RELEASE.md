# Release procedure

Releases are built by the `release` GitHub Actions workflow and distributed as an app signed with the self-signed "Spatire Release" certificate, without notarization. Updates are delivered with [Sparkle](https://sparkle-project.org); Homebrew users get the same zip through the `narcissus-tazetta/tap` cask.

## What a release produces

| Output | Purpose |
| --- | --- |
| `Spatire-macos-vX.Y.Z.zip` | Sparkle update archive and Homebrew cask download |
| `Spatire-macos-vX.Y.Z.dmg` | Manual download |
| `docs/appcast.xml` | Sparkle feed, committed to `main` and read from `raw.githubusercontent.com` |
| `Casks/spatire.rb` in `Narcissus-tazetta/homebrew-tap` | Homebrew cask |

The app reads its feed from `SUFeedURL` and verifies updates against `SUPublicEDKey` (`Support/sparkle-public-key.txt`). Both are written into `Info.plist` only by `scripts/build-app.sh X.Y.Z`; apps from `make-app.sh` have no update source and show updates as turned off. The repository and its releases must be public for clients to fetch the feed and archives.

## Why the signing certificate matters

macOS ties the Accessibility permission to the app's designated requirement. An ad-hoc signature changes with every build, so each update would silently drop the permission and Spatire would stop working until the user grants it again. Signing every release with the same certificate keeps the permission across updates. The release workflow therefore refuses to run without the certificate, and `scripts/check-release-signature.sh` stops it before anything is published when the zip's app is not signed by the certificate whose SHA-1 is in `Support/release-certificate-sha1.txt`. A certificate created again under the same name has a different SHA-1 and is refused; update that file only when replacing the certificate on purpose, knowing users must grant Accessibility again.

## One-time setup

1. **Signing certificate.** The identity "Spatire Release" (self-signed, Code Signing) lives in the login keychain. Export it from Keychain Access (login → My Certificates → Spatire Release → Export, format .p12, with a password) and keep the file and password out of the repository. Losing it means the next release is signed differently and users must grant Accessibility again.

2. **Sparkle key.** The private key lives in the login keychain under the account `spatire`. Back it up; losing it means existing installs can no longer receive updates.

    ```bash
    .build/artifacts/sparkle/Sparkle/bin/generate_keys --account spatire -x ~/spatire-sparkle-private.key
    ```

3. **Repository secrets** (Settings → Secrets and variables → Actions):

    | Secret | Value |
    | --- | --- |
    | `SPATIRE_SIGNING_CERT_P12` | The exported .p12, base64-encoded |
    | `SPATIRE_SIGNING_CERT_PASSWORD` | Its export password |
    | `SPARKLE_PRIVATE_ED_KEY` | Contents of the exported Sparkle private key file |
    | `HOMEBREW_TAP_TOKEN` | Token with write access to `Narcissus-tazetta/homebrew-tap`. Optional: without it the workflow skips the cask and shows a warning |

    ```bash
    base64 -i ~/spatire-release.p12 | gh secret set SPATIRE_SIGNING_CERT_P12
    gh secret set SPATIRE_SIGNING_CERT_PASSWORD
    gh secret set SPARKLE_PRIVATE_ED_KEY < ~/spatire-sparkle-private.key
    ```

## Releasing

1. Write `release-notes/vX.Y.Z.md`. It becomes the GitHub release body and the text in Sparkle's update dialog, so describe only what users notice, one line per item.
2. Run the **release** workflow (Actions → release → Run workflow) with the version. Leave **universal** off unless Intel has been tested.
3. The workflow tests, builds, signs the appcast, creates the GitHub release, commits `docs/appcast.xml`, and then updates the cask. The appcast is pushed only after the archives exist, so no client is pointed at a missing archive.

The build number Sparkle compares is derived from the version (`major * 10000 + minor * 100 + patch`, see `scripts/derive_build_number.sh`); minor and patch must be 99 or less.

## Building locally

```bash
./make-app.sh                      # builds and installs ~/Applications/Spatire.app (updates off)
./scripts/package.sh X.Y.Z         # dist/Spatire-macos-vX.Y.Z.{zip,dmg}
./scripts/update-appcast.sh X.Y.Z  # signs with the keychain key and updates docs/appcast.xml
```

`SCRATCH_PATH` moves the SwiftPM build directory, `ARCH_MODE` selects `native`, `arm64` (the packaging default) or `universal`, and `CODESIGN_IDENTITY` overrides the signing identity (`-` for ad-hoc).
