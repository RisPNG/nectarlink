# Develop this fork of NectarLink

Read this guide before working on the fork. It applies to everyone who creates, updates or merges branches. If your branch doesn't include this file, run `git show origin/canary:docs/development.md`.

## Set up the project

```sh
git clone --branch canary https://github.com/RisPNG/nectarlink.git
cd nectarlink
mise install
```

The [mise configuration](../mise.toml) covers Rust, Python, PowerShell, Java for Android and Node.js for the report worker. Follow [Building and testing](technical/building-and-testing.md) for the SDKs and tools specific to your platform. Keep the Rust version in sync with [rust-toolchain.toml](../rust-toolchain.toml).

With mise active, run commands directly. If your shell picks a system installation over the project version, prefix that command with `mise exec --`.

## Branches

| Ref | Role |
| --- | --- |
| `upstream/main` | The original NectarLink project's main branch and the base for new contributions. |
| `origin/main` | The fork's mirror of `upstream/main`. Update it only by fast-forwarding to upstream. |
| `origin/canary` | The fork's default branch. It contains upstream updates, all active contributions, and fork maintenance. |

When you clone the fork, `origin` is `RisPNG/nectarlink`. Add the original `offhive/nectarlink` repository as `upstream` if the remote is missing.

```sh
git remote add upstream https://github.com/offhive/nectarlink.git
```

## Prepare a contribution

1. Fetch `upstream` and start a separate branch from the current `upstream/main` for each feature or fix. Use a descriptive `feature/<topic>` or `fix/<topic>` name.
2. Make the branch a complete change that upstream can review and merge on its own. Follow NectarLink's architecture and conventions, and include the code, tests, and documentation needed for that change.
3. Keep integration merges and fork maintenance out of contribution branches. Review the branch against its upstream base, run the relevant checks, and record any verification that could not run.
4. Sign off contribution commits under the Developer Certificate of Origin. Follow the original project's requirements when preparing an upstream submission. [Upstream contribution guide](../.github/CONTRIBUTING.md)

## Integrate a contribution

1. Merge each validated contribution branch into `canary` with `git merge --no-ff`. Verify the combined changes before publishing.
2. Check that `canary` contains the exact tip of each contribution being published or updated. Push those branches and `canary` to `origin` in one atomic push so every ref update succeeds together.
3. Verify both remote tips after the push. If the push is rejected, fetch `origin`, reconcile the relevant branches, and repeat the checks before retrying the atomic push.

For one contribution, set `topic` to its branch name and run the check and push together.

```sh
topic=feature/your-change
git merge-base --is-ancestor "refs/heads/$topic" refs/heads/canary &&
  git push --atomic origin "refs/heads/$topic:refs/heads/$topic" refs/heads/canary:refs/heads/canary
```

## Update and maintain canary

- To bring in upstream changes, fetch `upstream` and merge `upstream/main` into `canary`. Resolve conflicts in `canary`, verify the result, and push it to `origin`.
- Keep fork maintenance, including this policy, in `canary`. Base any review branch for fork maintenance on `canary` and merge it back there.

## Check branches on GitHub

Lint and test with the [Checks workflow](../.github/workflows/checks.yml) instead of on the maintainer's PC. Push the branches first, then name them all in one run. It starts from `canary` only, so contribution branches carry no fork workflow.

```powershell
gh workflow run checks.yml -R RisPNG/nectarlink --ref canary -f refs="canary feature/your-change"
```

## Publish an update

The clients follow [the signed feed](https://github.com/RisPNG/nectarlink/blob/channels/stable.sig.json). The `channels` branch contains release metadata only. The first numbered build of 0.1.7 supersedes the original unnumbered Windows x64 package from `v0.1.7-canary.3e45e272`.

1. Increase `build` in [distribution.properties](../distribution.properties) for each new release after build 1, even when the base version changes. Commit it in `canary` before building. Build every new package from the same commit. See [Signed distribution updates](technical/building-and-testing.md#7-signed-distribution-updates).
   Build the packages with the [Distribution workflow](../.github/workflows/distribution.yml), which runs only on `canary` and builds every platform side by side. Start it after pushing the build number, then download its packages into `target/package` and its `feed-signer` artifact into `target/release`, so that signing the feed compiles nothing. It signs the APK with the `ANDROID_KEYSTORE` (base64 of `android-release.p12`) and `ANDROID_KEYSTORE_PASSWORD` repository secrets. The feed signing key stays off GitHub.

   ```powershell
   gh workflow run distribution.yml -R RisPNG/nectarlink --ref canary
   ```

2. Publish a full release on `RisPNG/nectarlink` tagged `v<version>-canary.<first eight commit digits>`. Use the base version in the package filenames. Include the checksums and installer script when publishing Linux packages. For Android, use the GitHub release variant with both supported architectures and the same release keystore every time. Never upload a debug-signed APK.
3. Sign the trusted local files after upload, from the tagged checkout. The example below uses the signing identity on the maintainer's Windows profile. Replace the example tag and file list with the actual release. Include only the newly built packages. The publisher checks the uploaded hashes and keeps earlier offers for all other platforms. Use the command without `--publish` to preview the signed file in `target/stable.sig.json`.

```powershell
$signing = Join-Path $env:LOCALAPPDATA 'RisPNG\NectarLink-signing'
$secret = Get-Content -LiteralPath "$signing\feed-key.dpapi" | ConvertTo-SecureString
try {
    $env:FEED_SIGNING_KEY = [Net.NetworkCredential]::new('', $secret).Password
    python -B .github/scripts/distribution_feed.py --publish v0.1.7-canary.0123abcd target/package/Nectarlink-0.1.7-x64-setup.exe
} finally {
    Remove-Item Env:FEED_SIGNING_KEY
    $secret.Dispose()
}
```

For Android, set `NECTARLINK_KEYSTORE` to `android-release.p12` in the same signing directory. Load `android-password.dpapi` into `NECTARLINK_KEYSTORE_PASSWORD` for the build as above and clear it afterwards. Put the Android SDK build tools on PATH and pass `--apk-certificate-sha256 20383F80E9F8BE1ED02BB8B24726C45ED2CBBC443B307AC7007794B775D27BB6` to the publisher along with the signed `Nectarlink-<version>-android.apk`.

Keep encrypted backups of the signing keys and credentials separately from Git. Windows protects the two DPAPI files for the current user on this computer. Copying them to a new computer alone will not restore access. Refresh the feed with `--refresh --publish` using the latest signed tag and unchanged packages before 180 days pass without a release.
