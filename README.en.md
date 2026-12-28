# IntentShift — English Overview

[Русская версия (основная)](README.md) · [Documentation index](docs/README.md)

**Offline RU/EN keyboard layout switcher in Rust. Detects the intended language as you type and adapts locally to your writing.**

- **Status:** In active development at milestone **M0 (`0.1.0`)**. No public releases, tags, or prebuilt binaries exist.
- **Language & toolchain:** Rust `1.101.0` (pinned in `rust-toolchain.toml`), Cargo workspace. Core crates forbid OS/FFI dependencies and never touch the network.
- **License:** Not yet chosen by the owner. No `LICENSE` file is present yet; redistribution of external builds is restricted until a decision is made ([issue #2](https://github.com/StanleyLl0yd/IntentShift/issues/2)).

## Goal

When you type Russian text while the US QWERTY layout is active (`ghbdtn`) — or English while Russian ЙЦУКЕН is active (`руддщ`) — IntentShift recognizes the intended language from the typed sequence and context, fixes only the erroneous span, and switches the keyboard layout so you can continue typing naturally. Known technical terms (`GitHub`, `VPN`, `firewall`), commands (`Get-ADUser -Filter ...`), URLs, paths and code are left alone.

**Guiding rule:** it is better to miss ten errors than to corrupt one correctly typed fragment. Priorities, in strict order: **text safety and privacy, precision, convenience, speed, compactness**.

## Platform status

| Platform | Native app | Core CI | Native adapter verification |
|---|---|---|---|
| Windows 11 / 10 22H2 x64 (first) | In progress (M1) | `windows-2022` runner passing | Verified on owned Win32 `Edit` fixtures in Windows CI; physical Windows 11 client acceptance still open |
| macOS ARM64 / x86-64 (second, M10) | Not started | `macos-15` runner passing | None |
| Linux X11 / Wayland (third, M11) | Not started | `ubuntu-24.04` runner passing | None |

Green core tests on macOS/Linux do **not** mean native macOS/Linux apps exist. Version `1.0.0` refers to Windows only.

## Quick start (M0 CLI bench)

```sh
git clone https://github.com/StanleyLl0yd/IntentShift.git
cd IntentShift
cargo build --release --locked -p intentshift-bench
./target/release/intentshift-bench
```

Standard checks:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --workspace --release --locked
```

Measured results, sample sizes and open failure cases are recorded in [BENCHMARKS.md](BENCHMARKS.md) and [TESTING.md](TESTING.md) — never inferred from targets.

## Modes and keys

1. **Manual (startup default until safety is proven):** explicit smart fix of last word / phrase / sentence / selection, forced key-map conversion of selection without linguistic arbitration, case change, safe undo of IntentShift's own last unchanged edit.
2. **Cautious:** automatic fixes only for obvious layout mistakes in verified field types; planned default after trials (M4).
3. **Automatic:** mixed-text context handling, separate opt-in typo correction, non-intrusive suggestions (M4/M6).
4. **Advanced:** controlled local personalization, app profiles, optional focus-based layout preference, custom thresholds — protective limits always apply (M5).

Proposed remappable bindings: double `Shift` (smart fix, repeat for undo of own unchanged edit; ordinary `Shift` never blocked), `Pause` (forced key-map conversion), `Ctrl+Pause` (case), `Alt+Pause` (pause automation for 10 minutes), plus non-`Pause` alternatives. IntentShift never sends blind `Ctrl+Z`, never uses blind `Backspace` runs, and never touches the clipboard as a standard transport.

## Privacy

No telemetry, no network calls from the core, no keylog history, no clipboard history, no logging of typed text. Password fields, password managers, protected forms, secure desktop/UAC, locked sessions, unknown field types and active IME composition are blocked **before** reading text. RDP, VMs and games are excluded by default. Terminals, consoles and IDEs allow only explicit manual actions in verified-safe contexts. Protected technical spans (URLs, paths, emails, commands, flags, code blocks, identifiers, hashes, SQL/JSON/XML/YAML) are shielded before language analysis. Full details: [PRIVACY.md](PRIVACY.md), [SECURITY.md](SECURITY.md), [THREAT_MODEL.md](THREAT_MODEL.md).

## Roadmap and contribution

See [ROADMAP.md](ROADMAP.md) for milestones `0.1.0` through `1.0.0` and M10/M11 platform ports, and [CONTRIBUTING.md](CONTRIBUTING.md) and [AGENTS.md](AGENTS.md) for engineering rules. Report bugs using GitHub issue templates with synthetic examples only — never paste secrets or real private text. The name `IntentShift` is shared with an unrelated game mod; no legal uniqueness of the name is claimed.
