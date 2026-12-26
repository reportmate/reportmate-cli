# Installation

The CLI is one binary, `reportmateutil` (`reportmateutil.exe` on Windows), with
no runtime dependencies. The tool is named `reportmateutil` so that
`reportmate` stays the name of the ReportMate app.

## Bundled with the ReportMate apps

The ReportMate apps for Mac and Windows bundle the binary from these releases,
so a machine that runs the app already has it: on a Mac it sits inside the app
with a `/usr/local/bin/reportmateutil` link, and on Windows beside the app in
`C:\Program Files\ReportMate`. On such a machine the CLI also picks up the app's
saved connection (`connection.json` on a Mac, the shared registry settings on
Windows), so there is nothing to configure (see [[Configuration]]).

## Release assets

Every push to `main` and every pull request to it builds the full set as
workflow artifacts, as does a manual run. A
`v<calendar-version>` tag (for example `v2026.09.11.1807`) publishes the same
set as a GitHub release in one step, after every platform has built.

| Asset | Contents |
|---|---|
| `reportmateutil-aarch64-apple-darwin.tar.gz` | Apple silicon Mac |
| `reportmateutil-x86_64-apple-darwin.tar.gz` | Intel Mac |
| `reportmateutil-universal-apple-darwin.tar.gz` | Both Mac architectures, merged with `lipo` |
| `ReportMateUtil-<version>.pkg` | Installer of the universal binary to `/usr/local/bin/reportmateutil` (identifier `io.reportmate.util`) |
| `reportmateutil-x86_64-unknown-linux-gnu.tar.gz` | Linux x86-64 |
| `reportmateutil-x86_64-pc-windows-msvc.tar.gz` | Windows x64 |
| `reportmateutil-aarch64-pc-windows-msvc.tar.gz` | Windows on Arm |

Each tarball holds the single binary. Everything is unsigned and unnotarized:
the public build produces unsigned artifacts, and an organisation that deploys
the tool signs and notarizes it with its own identity. There is no checksum
file and no package-manager distribution.

## macOS

Install the package, replacing `<version>` with the version you downloaded:

```
sudo installer -pkg ReportMateUtil-<version>.pkg -target /
```

Or extract a tarball and move the binary onto your `PATH`:

```
tar -xzf reportmateutil-universal-apple-darwin.tar.gz
```

```
sudo mv reportmateutil /usr/local/bin/reportmateutil
```

A downloaded unsigned binary may be blocked on first run. Clear the quarantine
attribute:

```
xattr -d com.apple.quarantine /usr/local/bin/reportmateutil
```

## Linux

```
tar -xzf reportmateutil-x86_64-unknown-linux-gnu.tar.gz
```

```
sudo mv reportmateutil /usr/local/bin/reportmateutil
```

## Windows

Windows 10 and 11 ship `tar`. Extract `reportmateutil.exe` and place it in a
directory on your `PATH`; pick the `aarch64-pc-windows-msvc` archive on Arm.

```
tar -xzf reportmateutil-x86_64-pc-windows-msvc.tar.gz
```

## Build from source

A stable Rust toolchain is all you need. TLS is rustls, so there is no OpenSSL
dependency.

```
git clone https://github.com/reportmate/reportmate-cli
```

```
cargo build --release
```

The binary is `target/release/reportmateutil`. The release profile strips
symbols and enables LTO. A local build reports the Cargo package version; set
`RM_VERSION` at build time to stamp a calendar version.

```
RM_VERSION=2026.09.11.1807 cargo build --release
```

## Check it

```
reportmateutil --version
```

```
reportmateutil config
```

## Upgrading

Replace the binary, or install the newer package. There is no self-update and
nothing on disk to migrate.
