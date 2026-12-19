# Code Signing Policy

> Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).

This document describes how official Windows releases of **echo** are built, verified, and signed.

## Scope

Only official Windows release artifacts built from tagged commits (`v*`) in the public [nhh/echo](https://github.com/nhh/echo) repository are signed with the production certificate:

- `echo-<version>-windows-x64.msi` (Windows Installer, including the bundled `echo-client.exe`)
- `echo-<version>-windows-x64.exe` (standalone Windows client binary)

Development builds, pull request artifacts, and local developer builds are never signed with the production certificate.

## Build and Signing Process

1. **Public CI build:** Official releases are built exclusively by the public GitHub Actions workflow [`.github/workflows/release.yml`](.github/workflows/release.yml) on `windows-latest` runners directly from tagged source commits.
2. **Origin verification:** SignPath verifies that the submitted artifact originates from an authorized workflow run of `nhh/echo`.
3. **Deep signing:** SignPath signs both the standalone `echo-client` executable and the `echo-client.exe` embedded inside the `.msi` installer, as well as the `.msi` package itself, using a Hardware Security Module (HSM). Project maintainers never have direct access to the private key.
4. **Manual approval:** Production signing requests require manual approval by an authorized project approver in SignPath before the signature is applied.
5. **Checksums:** SHA-256 checksum files (`.sha256`) are generated from the final signed binaries and attached alongside them on the GitHub Release.

## Team Roles

All maintainers with repository or signing permissions enforce multi-factor authentication (MFA) on both GitHub and SignPath.

- **Authors / Committers:** Niklas Hanft (`@nhh`)
- **Reviewers:** Niklas Hanft (`@nhh`)
- **Approvers:** Niklas Hanft (`@nhh`)

## Privacy Policy

This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it.

Specifically:

- **No telemetry, analytics, ads, or background update checks:** `echo-client` never contacts third-party services or project infrastructure on its own.
- **User-initiated connections only:** Network traffic is only sent to the self-hosted `echo-server` address explicitly configured and connected to by the user.
- **Optional external links:** Clicking a URL shared in chat or the timeline opens that URL in the user's system browser.

## Verifying a Signed Release

### Windows Explorer

1. Right-click the downloaded `.msi` or `.exe` and open **Properties**.
2. Open the **Digital Signatures** tab and inspect the signature details.
3. Verify that the signature is valid and issued to **SignPath Foundation**.

### PowerShell

```powershell
Get-AuthenticodeSignature .\echo-0.4.1-windows-x64.msi | Format-List Status, SignerCertificate
```

`Status` must be `Valid` and the certificate subject must identify **SignPath Foundation**.

## Reporting Security Issues

If you suspect a compromised release or unauthorized signed binary, please report it privately following [SECURITY.md](SECURITY.md).
