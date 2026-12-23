# Microsoft sign-in setup

Signing in to Minecraft needs an Azure app registration that Mojang has approved.
Cinder's own is built in (`DEFAULT_CLIENT_ID` in `crates/launcher-auth/src/lib.rs`), so
players and contributors have nothing to set up. The steps below are for forks, which
should register their own app and change that constant, or set the
`LAUNCHER_MSA_CLIENT_ID` environment variable (used by both the app and the CLI).

## 1. Register the app (≈5 minutes)

1. Go to <https://portal.azure.com> → **Microsoft Entra ID** → **App registrations** → **New registration**.
2. Name: the launcher's name.
3. Supported account types: **Personal Microsoft accounts only**.
4. Redirect URI: leave empty (the launcher uses the device-code flow).
5. After creating it, open **Authentication** → **Advanced settings** →
   set **Allow public client flows** to **Yes** → Save.
6. Copy the **Application (client) ID** from the Overview page.

The client ID is not a secret (desktop apps are public clients), so it can be
committed to the config or embedded in builds. There is no client secret.

## 2. Ask Mojang for Minecraft API access

Fill in the form at <https://aka.ms/mce-reviewappid> with the client ID.
Until it is approved, sign-in gets through Microsoft and Xbox but Minecraft
services answer HTTP 403; the launcher reports this as "refused this launcher's
Azure app". Approval can take days to weeks.

## 3. Use it

```powershell
$env:LAUNCHER_MSA_CLIENT_ID = "<client id>"
cargo run --release -p launcher-cli -- --data .launcher-data account login
cargo run --release -p launcher-cli -- --data .launcher-data account list
cargo run --release -p launcher-cli -- --data .launcher-data launch latest-release
```

## How it works

| Step | Endpoint | Result |
|---|---|---|
| Device code | `login.microsoftonline.com/consumers/oauth2/v2.0/devicecode` (scope `XboxLive.signin offline_access`) | code the user enters at microsoft.com/link |
| Poll | `…/oauth2/v2.0/token` | Microsoft access + refresh token |
| Xbox Live | `user.auth.xboxlive.com/user/authenticate` | XBL token + user hash |
| XSTS | `xsts.auth.xboxlive.com/xsts/authorize` (RP `rp://api.minecraftservices.com/`) | XSTS token; `XErr` codes mapped to readable errors (no Xbox profile, child account, region, adult verification) |
| Minecraft | `api.minecraftservices.com/authentication/login_with_xbox` | Minecraft token (24 h) |
| Ownership | `/minecraft/profile` (404 = not owned / no name), `/entitlements/mcstore` informational (Game Pass has a profile but no store entitlement) | profile UUID + name |

Storage: `accounts.json` holds only names, UUIDs, client ID and expiry times.
The Microsoft refresh token and Minecraft token are kept in the OS keyring
(service `launcher`), split into chunks because Windows Credential Manager
caps a credential at 2,560 bytes. Before each launch the Minecraft token is
reused if it has more than 5 minutes left, otherwise it is renewed through the
refresh token (which Microsoft rotates; the new one is stored).
