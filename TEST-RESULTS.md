# Codex Provider Switcher · Test results

13 December 2026 · Windows x64

## Project root build

**114 automated tests passed** for the renamed build. The suite covered 79 Rust tests on Windows, 23 TypeScript tests and 12 Chrome tests. Two new tests cover importing existing preferences and ignoring invalid or ambiguous settings. The seven opt-in live steps were skipped. This run made no paid provider requests.

The Windows product name, embedded frontend, tray label and application identifier were checked against the new project layout. The WebView2 loader matched the original Microsoft-signed file.

## Original acceptance run

**112 automated tests passed** in the original acceptance run. The count covers 79 Rust tests on Windows, 21 TypeScript tests and 12 Chrome tests. Seven opt-in live steps are excluded. Seven browser checks from the earlier audit also passed unchanged against the rebuilt HTML. Those cases are already counted in the UI suite.

These results predate the change to the unversioned application name and project layout.

## Four reported issues

| Previous failure | Evidence from the original acceptance run |
|---|---|
| Automatic link capture failed with duplicate chat titles | Reproduced on the first Rust desktop build. Windows did not expose the Chat actions control. After adding a guarded fallback to Codex's built-in Copy deeplink command, the dock correctly identified two different GPT chats with identical titles. It captured the source again at confirmation and opened exactly one additional OpenRouter branch. |
| Resume accepted the wrong chat ID | Simulated mismatched replies were rejected for both directions before navigation or summary cleanup. |
| A changed saved provider could be accepted | Both directions rejected a changed final provider after an apparently valid resume. The final read also checks the destination ID, parent, working directory and title. |
| Cancel retained an identified source | The delayed-response browser test reported no retained ID and no switch. The Windows dock showed a different correct ID when the other same-title chat was selected after cancellation. |

## Live engine check

The Rust test runner created a synthetic conversation in an empty temporary directory. The first audit stopped because the saved GPT chat had no title. The title was assigned through Codex before the first fork. No prompt or paid request was repeated.

1. GPT-6.2 Astra at Ultra generated a checkpoint and an array containing two case-sensitive strings, an empty string and a numeric string.
2. A fresh OpenRouter branch used Kimi K3.1 Pro at High. Both inherited messages matched. Kimi recalled the original example and added a second checkpoint.
3. The engine summarized a separate copy on OpenRouter and returned to GPT. The four inherited messages matched. The temporary summary was archived.
4. With no values supplied in the recall prompt, GPT returned both checkpoints and the original array exactly. A separate read-only audit verified six messages, stored model settings, parent IDs and the archived summary.
5. The final desktop build was exercised separately with duplicate titles. A provider click, cancellation, second identification and confirmed fork opened the expected Kimi branch. The dock highlighted OpenRouter. No inference was requested on this last branch.

The authorized OpenRouter usage was one Kimi reply and one summary. No cost estimate was inferred. All five disposable chats were confirmed archived. The live round trip exercised the engine directly. The desktop check exercised GPT → OpenRouter through the UI. No claim is made that every detail survives compaction in larger projects.

## Installation integrity during the original run

All 223 preexisting project files matched the original SHA-256 inventory at the end of testing. The existing switcher stayed running while the test application was closed. The tests left Codex configuration, existing preferences and system shortcuts unchanged.

The Windows GNU build used Microsoft's signed WebView2 loader beside the executable. It was cross-compiled in a disposable Podman container from the locked sources with Rust 1.100.1. The desktop build embedded the frontend and ran without Python or the development toolchain.
