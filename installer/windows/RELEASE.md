# Windows release procedure (current, October 2026)

Build on the Mac, sign on the Mac; a clean Windows machine (`$WIN`, its
ssh address) only builds the Windows binaries and tests the install. This replaced the
May 2026 YubiKey/SSL.com playbook; Trusted Signing is the signer now.

From the Mac that signs, for release `vX.Y.Z` at commit `C`:

```bash
# 1. A fresh export to a versioned folder on that machine (never a checkout there).
git archive --format=tar C | ssh $WIN "mkdir C:\build\geniuz-X.Y.Z && tar -xf - -C C:\build\geniuz-X.Y.Z && cd /d C:\build\geniuz-X.Y.Z && cargo build --release --target x86_64-pc-windows-msvc --bin geniuz --bin geniuz-embed && cd desktop\dashboard && cargo tauri build --no-bundle"

# 2. Bring the three binaries to the Mac and sign them (Azure Trusted Signing; needs az login).
ST=release-artifacts/vX.Y.Z/windows-staging; mkdir -p $ST
scp $WIN:C:/build/geniuz-X.Y.Z/target/x86_64-pc-windows-msvc/release/{geniuz,geniuz-embed}.exe \
    $WIN:C:/build/geniuz-X.Y.Z/desktop/dashboard/target/release/geniuz-dashboard.exe $ST/
(cd installer/windows && ./sign-binaries.sh ../../$ST)

# 3. Send the signed binaries back and compile the installer there (Inno Setup), twice:
#    the uninstaller is a program of its own, and /DRelease has it signed too.
scp $ST/*.exe $WIN:C:/build/geniuz-X.Y.Z/installer/windows/
ssh $WIN "cd /d C:\build\geniuz-X.Y.Z\installer\windows && ISCC.exe /DRelease Geniuz.iss"
#    This stops with exit code 2, says "Signed uninstaller mode is enabled", and leaves
#    output\uninst-<Inno version>-<ten characters>.e32. Without that file it is a mistake
#    in the script. Sign the file on the Mac and put it back under the same name:
scp "$WIN:C:/build/geniuz-X.Y.Z/installer/windows/output/uninst-*.e32" release-artifacts/vX.Y.Z/
(cd installer/windows && ./sign-installer-trustedsigning.sh ../../release-artifacts/vX.Y.Z/uninst-*.e32)
scp release-artifacts/vX.Y.Z/uninst-*.e32 $WIN:C:/build/geniuz-X.Y.Z/installer/windows/output/
ssh $WIN "cd /d C:\build\geniuz-X.Y.Z\installer\windows && ISCC.exe /DRelease Geniuz.iss"
#    Now it ends with 0. Exit code 2 again means the file came back unsigned.

# 4. Bring the installer back and sign it on the Mac; verify on that machine.
scp $WIN:C:/build/geniuz-X.Y.Z/installer/windows/output/Geniuz-Setup.exe release-artifacts/vX.Y.Z/
(cd installer/windows && ./sign-installer-trustedsigning.sh ../../release-artifacts/vX.Y.Z/Geniuz-Setup.exe)
# Get-AuthenticodeSignature there should say Valid, Managed Ventures LLC; and, once it is
# installed, the same of unins000.exe in the program's folder.

# 5. Upload with the release (gh release upload vX.Y.Z release-artifacts/vX.Y.Z/Geniuz-Setup.exe).
```

A compile without /DRelease needs no signing and is for trying things out: its uninstaller
is unsigned, and nothing in the compile says so. Never publish one.

Running a build straight from its folder as another Windows user (built as
`orbit`, run as `jackc`): `DirectML.dll` there is a link into the builder's own
profile, which the other user can't read, so the app quits without a word. Copy
the real file over the link first. The installer doesn't ship the file and doesn't
need to: with none beside the exe, Windows uses its own copy in System32. A link
it can't read is what stops the app, not a missing file.

Testing a download the way a user would: `Invoke-WebRequest` sets no
Mark-of-the-Web, so SmartScreen is not exercised. Set `ZoneId=3` on the file
first, then run it.

The certificate's subject reads `S=California`; Scottsdale is in Arizona. The
correction is made in the Azure Trusted Signing identity, not here.
