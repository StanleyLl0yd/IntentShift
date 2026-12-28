# AUDIT.md — статус аудита безопасности IntentShift M0

> Документ ведётся честно, без фиктивных галочек. «Пройдено» означает, что проверка выполнена и зафиксирована (коммит/SHA/логи CI). «В процессе» — начата, но не завершена. «Не проведено» — не начато.

## Область аудита

Ядро `crates/core` (RU↔EN раскладка, защита текста, статистическая модель), платформа `crates/platform` (мок-адаптер, горячие клавиши, профили, статистика), Windows-адаптер `platforms/windows` (Win32 `Edit`/`RichEdit`, FFI), CLI-бенчмарк `benchmarks/cli`.

## Уровни проверки (по проекту)

- **L1** — компиляция / кросс-clippy (`--all-targets --locked -- -D warnings`, `--target x86_64-pc-windows-msvc`).
- **L2** — unit-тесты и мок-платформа (race/undo, hotkeys/profiles, stats).
- **L3** — CI `windows-2022` на реальном `Edit` (6 интерактивных Win32-тестов).
- **L4** — физический Windows 11 / Windows 10 22H2 (не проведён, не выдаётся за пройденный).

## Статус по уровням (M0, ветка `main` после слияния M0)

| Компонент | L1 | L2 | L3 | L4 | Комментарий |
|---|---|---|---|---|---|
| `crates/core` (layout/protect/smart/dict/ngrams/morph) | частично* | не пройдено | не применимо | не проведено | worker ядра+CLI не завершён из-за лимита opencode-go; коммит WIP в ветке `feat/worker-core-cli`, не слит |
| `crates/platform` (mock/hotkeys/profiles/stats) | пройдено | 54 теста pass | не применимо | не проведено | ветка `feat/worker-mock-platform`, не слита |
| `platforms/windows` (Win32 TextAdapter) | пройдено (cross) | 2 теста pass | не проведено | не проведено | ветка `feat/worker-windows-adapter`, не слита; L3 требует реального runner `windows-2022` |
| `benchmarks/cli` (intentshift-bench) | не пройдено | не пройдено | не применимо | не проведено | не собран, нет реальных цифр в BENCHMARKS.md |
| CI `.github/workflows/ci.yml` | пройдено (bootstrap run 52363733928) | — | — | — | bootstrap main, 4 jobs зелёны |

\* `crates/core` компилировалась на.bootstrap, но изменения воркера (dict/ngrams/morph, layout/protect/smart) не пройдены clippy/test в изоляции.

## FFI / unsafe

- `crates/core`: **100% безопасный Rust**, `unsafe` запрещён.
- `crates/platform`: **100% безопасный Rust**, `unsafe` не используется, без `.unwrap()`/`.expect()`.
- `platforms/windows`: `unsafe` только с `// SAFETY` инвариантами, `unsafe_op_in_unsafe_fn = "deny"`, без паники через FFI. Win32 вызовы через `winapi`/`windows` crate (FFI) — обзор при слиянии ветки Windows.

## Приватность текста

- Чтение блокируется **до** чтения для паролей/защищённых/неизвестных полей, secure desktop, блокировки, IME, RDP/VM/игр, менеджеров паролей/банков/безопасности.
- Терминалы/консоли/IDE — только ручные команды в безопасном поле, никакого авто-Enter.
- Фрагмент ≤ 32 KiB (`MAX_FRAGMENT_BYTES`).
- Профили и персонализация только ограничивают; защищённые фрагменты не трогаются в умном/авто режимах.
- В логи/`PlatformError::Os` текст ввода не пишется.
- Сети в коде нет; всё офлайн.

## Что не проведено (открытые ограничения)

- Полный security-аудит FFI/приватности (`agent security`, модель `opencode-go/deepseek-v4.1-flash`, read-only) — **не запущен** из-за исчерпания лимита opencode-go (сброс ~23 дня).
- L3 для Windows-адаптера — не пройден до пуша и зелёного CI на точном head SHA.
- Реальные цифры `BENCHMARKS.md` — не заполнены (требует прогона `intentshift-bench`, не выдуманы).
- Подписи коммитов веток — GitHub Verified status ещё не проверялся после пуша.

## Следующие шаги

1. Закоммитить WIP ядро+CLI, открыть PR,達成 зелёного CI на точном SHA.
2. Интегрировать PR в `main` squash только после зелёного CI.
3. Запустить security-аудит FFI/приватности при восстановлении квоты.
4. Прогнать `intentshift-bench` на seed 42, заполнить `BENCHMARKS.md` реальными цифрами.
5. Проверить GitHub Verified статус подписей коммитов.
6. L3 на `windows-2022` (реальный runner, `Edit`, 6 тестов).
