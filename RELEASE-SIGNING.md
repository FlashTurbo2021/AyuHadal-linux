# Hadal independent release signing and installed-app lifecycle

No production private key or signature is stored here. The pin is the public RSA-3072 modulus in assets/release-public-modulus.txt, independently recovered against fingerprint 5f8e584914be38b45a57b51389b168b0f2edc9b56946190fd797d56fb3392a1e. Client and installer verify RSA-PSS/SHA-256 with 32-byte salt and exponent 65537 over exact canonical ASCII manifest. Manifest binds version, Git commit, Windows x64 target, package size+hash, separate HadalInstaller.exe size+hash, and each of the eight runtime members' size+hash. GitHub digest is transport integrity, not publisher trust. Unsigned/wrong-signature/incorrect package install is rejected before runtime changes.

## Owner-PC signing workflow

Production key is already created on owner's Windows PC, user-scoped CNG RSA-3072 signing-only, named Hadal.Release.Signing.RSA3072.v1. ExportPolicy AllowExport (encrypted only, no plaintext or archival export). Do not generate a replacement or export private data to the cloud. Use the existing key:

    $modulus = & .\tools\owner-release-sign.ps1 -Mode Public
    $modulus | Set-Content -Encoding ascii .\hadal-public-modulus.txt

Build from a clean exact commit with the pinned public modulus; optional public build variable HADAL_RELEASE_PUBLIC_MODULUS must equal the pin. Prepare a new empty candidate:

    python tools/package-release.py --binary-dir target/x86_64-pc-windows-gnu/release --output ../release-candidate --prepare --public-modulus hadal-public-modulus.txt

**Do not publish unsigned candidate.** Owner receives exact manifest and expected SHA, sees its fields and chooses SIGN:

    & .\tools\owner-release-sign.ps1 -Mode Sign -Manifest .\Hadal-update-Windows-x64.manifest -Signature .\Hadal-update-Windows-x64.sig -ExpectedManifestSha256 '<SHA from prepare>' -ExpectedPublicModulus (Get-Content .\hadal-public-modulus.txt -Raw).Trim()

Only the .sig is returned. Attach without changing the ZIP/source/build:

    python tools/package-release.py --binary-dir target/x86_64-pc-windows-gnu/release --output ../release-candidate --public-modulus hadal-public-modulus.txt --signature returned.sig

Attach reconstructs public PEM, verifies PSS, exact committed source, exact candidate bytes, and both binaries' pinned key; only after valid signature emits full archive/SHA256SUMS. Private key never needed in cloud. Owner-only single step --signing-key remains supported for a separate owner-secured key matching the pinned modulus. Public fixture's throwaway private key is destroyed; test fixture cannot be used for production. Secure backup of Windows key storage/profile belongs only to owner; key rotation requires a separately trusted new installer if old pinned clients missed transition. Legacy build18 can only bootstrap the first independent trust via old transport; new binary verifies new release before profile access, not retroactive protection of old code.

## Installer and update

- Windows x64 VC++ runtime and Media Foundation imports probed in System32. On consent VC++ official fixed Microsoft HTTPS hosts, Authenticode WinVerifyTrust plus Microsoft Corporation signer org, elevation and actual recheck. Windows N/KN feature pack route opens native Windows Optional Features and rechecks; no app runtime changes on absence. Portable EXE statically imports MF, so use installer where missing.
- System automatic WinHTTP proxy with TLS/pinned redirect hosts/no credentials. Offline setup chooses Offline folder with ZIP+manifest+sig, plus verified installer in parent full bundle. Exact manifest signature and package bytes required. If previous portable release lacks receipt, historical ownership verification may need Internet.
- Before replacing members verify runtime ownership, complete before/after journal and verified backup. Refuse foreign replacements, including on rollback. Local authenticated --runtime-probe before publishing, new UI-created process acknowledges local TDLib pin before profile access. Wait durable done before profile startup, never roll back merely because a credential dialog waited. Interrupted started-but-not-done journal finalizes verified after-state; unknown changes preserved.
- Stage maintenance validates recognized names/markers and locks; uncommitted and completed stages can be cleaned, unfinished commit remains recoverable. Legacy incomplete stage without journal retained safely for manual repair rather than trusting unverified backup.
- Uninstall preflights read-only members; if later deletion fails, exact partial list and receipt permit resumed deletion without Hadal.exe. Only explicit two-confirmed profile purge removes owned profile/target/orphan DPAPI stores, draft blobs, and profile-specific autoload blocks; global limits, settings, foreign files and unknown names remain.
- E03: installation only, after signed runtime+receipt published, authenticates HadalInstaller.exe from signed manifest (current executable, offline sibling, or fixed release asset). Registers per-user HKCU Installed Apps record using stable canonical-root hash, DisplayVersion/InstallLocation/Publisher/EstimatedSize, quoted local native launcher command, no admin. Launcher in LocalAppData\Programs\HadalMaintenance\<root hash> may delete verified runtime and own shortcuts offline after explicit confirmation; no profile purge. Existing foreign registry entries are refused; portable updater never creates entry. On uninstall, remove owned registry entry; try verified handle-based POSIX file disposition, then legacy disposition, to unlink cached launcher. If Windows refuses deletion of the running image, it is reported and remains outside runtime as an offline repair cache (no active ARP entry); installer can use it again. Reinstall keeps existing verified maintenance EXE, updater updates only DisplayVersion for registered installs. Registry/launcher update or removal failures are reported, not hidden.
- E04: repair only an existing managed Start Menu link to this exact root, never create from update. Installer explicitly records Start Menu opt-in/out, removing own links on uncheck and keeping unrelated links. Portable mode does not gain new links.
- O14: dispatcher gate is outside mutable State; nested modal/control messages cannot form another mutable alias; timer/commands ignored during reentrant call; layout notifications coalesced.

## Verification boundaries

Portable installer suite: 19 passed, strict manifest/journal/ownership/shortcut/ZIP. Synthetic complete prepare/sign/attach flow rejected modified manifest/signature and verified unchanged ZIP; OpenSSL accepted the independent fixture. Windows target native regression fixtures exercise CNG signature, corrupted backup, unknown member, stage cleanup, readonly/partial removal, DPAPI purge, isolated Windows registry register/refresh/opt-out/unregister lifecycle and existing-only shortcut mode. Runtime Windows testing still required: WinTrust/VC++/N/KN, proxy-only network, offline installer, actual Settings Installed Apps removal/repair and rollback, native dialog DPI/reentry and fault injections. No production release or private key action requested/performed.
