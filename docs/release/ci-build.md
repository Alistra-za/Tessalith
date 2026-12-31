# Release build on CI

`.github/workflows/release.yml` builds the Windows release zip on a GitHub-hosted runner by calling `tools/package-release.ps1`.

Run it from the Actions tab (Release build, Run workflow), or push a tag matching `v*`. It uploads one artifact, `tessalith-win-x64`, holding `Tessalith-<version>-win-x64.zip` (version from the workspace `Cargo.toml`) and `SHA256SUMS.txt`. The script reads the finished zip and fails, naming the entry, when a required one is missing (both executables, the documents the script copies and the three `LICENSES/` texts of the encoder forks), before it writes the checksums.

The workflow does not create or edit a GitHub Release; attach the files to a release by hand. The workflow signs both executables with Azure Artifact Signing and verifies both timestamped signatures before packaging the zip.
