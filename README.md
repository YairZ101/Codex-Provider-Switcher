# Codex Provider Switcher

A Windows Edge Dock for switching a saved conversation between OpenAI with ChatGPT sign-in and OpenRouter. The Tauri application includes the Rust engine and React interface. The live path uses the installed Codex app server, Windows UI Automation and a read-only local chat index. It has no Python dependency.

## Getting started

**From source**, follow [Building and testing](#building-and-testing). The repository excludes compiled binaries, the Windows ZIP and the generated HTML preview.

**With a Windows package**, extract **Codex Provider Switcher - Windows x64.zip** and run **Codex Provider Switcher.exe**. Keep **WebView2Loader.dll** beside the executable. Microsoft signs the loader. The application is a local, unsigned build.

**For live switching**, sign in to Codex Desktop with ChatGPT. The main Windows profile at `%USERPROFILE%\.codex\config.toml` must use native OpenAI as its default and have a working `[model_providers.openrouter]` configuration pointing to `https://openrouter.ai/api/v1`. The app uses that profile for both providers. Keep your local configuration and API keys out of Git.

When Windows does not expose the Chat actions button, the dock can invoke Codex's existing **Copy deeplink** command with **Ctrl+Alt+L**. You do not need to press it. The dock does not register any keys. This fallback requires the verified Codex window in front, an idle chat and released modifier keys. It skips the factory binding if a custom keybindings file is present. If copying is unavailable, choose **Use a copied chat link**. A local chat link may appear in Windows clipboard history according to your clipboard settings.

[Read the test results](TEST-RESULTS.md)

## Using the dock

1. Open a saved conversation in the main Codex profile and wait for any active response to finish. The dock hides in other apps and excludes the second Codex profile.
2. Click the other provider, review the destination, and choose **Create branch**. The original conversation remains in the sidebar. One-click approval is optional for each direction. **Settings → Dock → Ask before every switch** restores confirmations.
3. Use **Settings → Models** to select a model and reasoning effort, save defaults, or make a one-time switch. **Summary** controls the model that summarizes the temporary copy on a return to GPT.
4. Use the tray icon to pause, resume, reset placement or exit the dock.

The first launch imports existing model defaults and favorites when available. Preferences, approvals and dock position stay in per-user Windows storage under the application ID `com.codexproviderswitcher.dock`. The app does not register itself at startup or change Codex configuration.

## What is verified

- A provider highlight is advisory. Before switching, the dock checks the active main-profile window, idle composer, exact local chat link and saved source. It can obtain the ID directly from the selected document when available. Otherwise it briefly hides for the Codex Copy menu. Keep the pointer still during capture. Unsupported clipboard formats trigger manual review.
- If the dock requests a link, use **… → Copy → Copy deeplink** on the intended chat. Paste the entire local link and verify the source ID before confirming. With identical titles and no accessible document ID, a title cannot distinguish the two chats. Use the link from the right chat.
- The engine validates account, endpoint, model, effort, parent, folder, and ordered user and assistant messages. It reopens the branch through a new app-server process and checks both the returned ID and the final saved provider before reporting success.
- Returning to GPT summarizes a temporary copy through OpenRouter. This can spend credits and transfer context to the chosen provider. The temporary copy is archived after successful verification. Visible messages are compared separately from model context. Compaction may omit information, and the message check excludes tool events and internal reasoning.
- A failed or interrupted switch may leave a branch in the sidebar. Check it before retrying. The switcher never automatically repeats a switch or compaction.

## Building and testing

Use a Windows Rust toolchain, Node 24, WebView2, Chrome for UI tests, and a Windows SDK for MSVC. From this directory run the following in PowerShell.

```powershell
npm.cmd ci
npm.cmd test
npm.cmd run build
npm.cmd run test:preview
cargo test --locked --manifest-path src-tauri/Cargo.toml
npm.cmd run desktop:build
```

The default desktop build produces `src-tauri/target/release/codex-provider-switcher-native.exe`. Packaging and shortcut creation are separate steps. To try the interface offline, open `Edge Dock Preview.html` after `npm.cmd run build`.

Normal tests use synthetic examples. The package-registration check expects Codex Desktop on Windows. The separate live suite in `src-tauri/src/live_qa.rs` is ignored by default and requires an explicit disposable run ID and individual step selection. Never run live checks automatically in CI. The Kimi reply and return summary can incur charges.

## Code map

| Area | Source |
|---|---|
| Rust app-server transport and profile check | `src-tauri/src/rpc.rs` |
| Provider selection, forks, summary, read-back and history checks | `src-tauri/src/engine.rs`, `engine/` |
| Window and chat identification, menus and clipboard | `src-tauri/src/target.rs`, `target/` |
| Advisory index and first-run defaults | `src-tauri/src/metadata.rs` |
| Native commands, focus and verification lifecycle | `src-tauri/src/bridge.rs`, `foreground.rs`, `main.rs` |
| UI state, cancellation and window synchronization | `src/live.ts`, `src/main.tsx` |
