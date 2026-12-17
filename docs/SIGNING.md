# Signing and notarizing releases

Unsigned downloads make macOS and Windows warn people before Pawket opens. A tagged release (`v*`) signs everything it ships for each platform whose secrets are set. Builds of ordinary branches stay unsigned.

Once a platform's account is set up, set the repository variable `PAWKET_REQUIRE_MAC_SIGNING` or `PAWKET_REQUIRE_WINDOWS_SIGNING` to `1`. A tag build then fails rather than publish that platform unsigned. Until then, its releases go out unsigned, and the README's [If your computer warns you](../README.md#if-your-computer-warns-you) section explains how to open them.

| Platform | What is signed | Service |
| --- | --- | --- |
| macOS (Apple silicon app) | Every executable in `Pawket.app`, then the app. The ZIP is notarized and the ticket is stapled to the app | Apple Developer ID + notary service |
| macOS (engine ZIPs) | `pawket`. The ZIP is notarized | Apple Developer ID + notary service |
| Windows | `pawket.exe`, the bundled FFmpeg, yt-dlp and Deno, the uninstaller and `Pawket-Setup.exe` | Azure Artifact Signing |

The scripts are [`scripts/release/mac_sign.py`](../scripts/release/mac_sign.py) and [`scripts/release/windows/sign.py`](../scripts/release/windows/sign.py). Each reads its credentials only from environment variables. Without them, the scripts leave builds as they were and say so.

## Where the secrets go

Create a GitHub environment named **`release`** in this repository's settings. Under **Deployment branches and tags**, allow only tags matching `v*`. Add these as environment secrets, never repository secrets, so that only tagged builds can read them.

| Secret | Where it comes from |
| --- | --- |
| `PAWKET_MAC_SIGN_IDENTITY` | The certificate's full name, `Developer ID Application: Name (TEAMID)` |
| `PAWKET_MAC_CERT_P12` | The Developer ID Application certificate and its private key, exported from Keychain Access as `.p12`, then base64-encoded |
| `PAWKET_MAC_CERT_PASSWORD` | The password chosen when exporting the `.p12` |
| `PAWKET_NOTARY_KEY` | An App Store Connect API key (Users and Access → Integrations → Team Keys, Developer access): the `.p8` file, base64-encoded |
| `PAWKET_NOTARY_KEY_ID` | That key's ID |
| `PAWKET_NOTARY_ISSUER` | The issuer ID shown above the key list |
| `AZURE_TENANT_ID`, `AZURE_CLIENT_ID`, `AZURE_CLIENT_SECRET` | An app registration (service principal) given the **Artifact Signing Certificate Profile Signer** role on the certificate profile |
| `PAWKET_SIGNING_ENDPOINT` | The Artifact Signing account's regional endpoint, such as `https://eus.codesigning.azure.net` |
| `PAWKET_SIGNING_ACCOUNT` | The Artifact Signing account name |
| `PAWKET_SIGNING_PROFILE` | The public-trust certificate profile name |

Base64-encode a file without line breaks with `base64 -i file | tr -d '\n'` (macOS) or `base64 -w0 file` (Linux), and paste the output straight into GitHub. Delete the exported `.p12` and the `.p8` from your disk afterwards. Never put them in the repository, an issue or a chat.

## Check before tagging

Run **Pawket builds** by hand (`workflow_dispatch`) on the branch you mean to tag. A run on a branch has no access to the `release` environment, so it checks the build and leaves it unsigned. The first signed build happens on the tag itself. If signing or notarization fails, the release job does not run and nothing is published.

`Start Pawket.command` in the Intel Mac ZIP is a shell script, and notarization does not cover scripts. macOS still blocks it on first open after a signed release, so Intel Mac users see a warning either way.

After the release, download the files in a browser on a Mac and a Windows PC that have never run Pawket. Pawket should open without a warning about an unidentified developer or an unrecognized app. On Windows, SmartScreen can still warn about a new publisher until enough people have downloaded its files.

## Tests

```sh
python3 -m unittest discover -s scripts/release -p 'test_*.py'
```
